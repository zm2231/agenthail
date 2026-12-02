package peerproc

import (
	"errors"
	"fmt"
	"runtime"
	"sync"
	"unsafe"

	"golang.org/x/sys/unix"
)

// Security.framework and CoreFoundation are reached through libSystem's
// dlopen and dlsym, called the way golang.org/x/sys/unix calls libSystem, so
// the daemon stays a pure Go binary.

var libc_getsockopt_trampoline_addr uintptr

//go:cgo_import_dynamic libc_getsockopt getsockopt "/usr/lib/libSystem.B.dylib"

var libc_dlopen_trampoline_addr uintptr

//go:cgo_import_dynamic libc_dlopen dlopen "/usr/lib/libSystem.B.dylib"

var libc_dlsym_trampoline_addr uintptr

//go:cgo_import_dynamic libc_dlsym dlsym "/usr/lib/libSystem.B.dylib"

var libc_memmove_trampoline_addr uintptr

//go:cgo_import_dynamic libc_memmove memmove "/usr/lib/libSystem.B.dylib"

const (
	rtldNow               = 0x2
	cfStringEncodingUTF8  = 0x08000100
	secCSStrictValidate   = 1 << 4
	errSecCSReqFailed     = -67050
	errSecCSGuestInvalid  = -67063
	errSecCSNoSuchCode    = -67065
	securityFrameworkPath = "/System/Library/Frameworks/Security.framework/Security"
	coreFoundationLibPath = "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation"
	auditTokenSize        = int(unsafe.Sizeof(AuditToken{}))
)

func peerToken(fd int) (AuditToken, error) {
	var token AuditToken
	size := uint32(auditTokenSize)
	_, _, errno := syscall_syscall6(libc_getsockopt_trampoline_addr, uintptr(fd), unix.SOL_LOCAL, unix.LOCAL_PEERTOKEN, uintptr(unsafe.Pointer(&token)), uintptr(unsafe.Pointer(&size)), 0)
	if errno != 0 {
		return AuditToken{}, errno
	}
	if int(size) != auditTokenSize {
		return AuditToken{}, fmt.Errorf("the peer's audit token is %d bytes, want %d", size, auditTokenSize)
	}
	return token, nil
}

type securityAPI struct {
	copyGuest, checkValidity, requirementCreate  uintptr
	dataCreate, dictionaryCreate, stringCreate   uintptr
	release                                      uintptr
	auditAttribute, keyCallbacks, valueCallbacks uintptr
}

var (
	securityOnce sync.Once
	security     securityAPI
	securityErr  error
)

func loadSecurity() (securityAPI, error) {
	securityOnce.Do(func() { security, securityErr = openSecurity() })
	return security, securityErr
}

func openSecurity() (securityAPI, error) {
	sec, err := dlopen(securityFrameworkPath)
	if err != nil {
		return securityAPI{}, err
	}
	cf, err := dlopen(coreFoundationLibPath)
	if err != nil {
		return securityAPI{}, err
	}
	var api securityAPI
	for _, symbol := range []struct {
		handle uintptr
		name   string
		into   *uintptr
	}{
		{sec, "SecCodeCopyGuestWithAttributes", &api.copyGuest},
		{sec, "SecCodeCheckValidity", &api.checkValidity},
		{sec, "SecRequirementCreateWithString", &api.requirementCreate},
		{cf, "CFDataCreate", &api.dataCreate},
		{cf, "CFDictionaryCreate", &api.dictionaryCreate},
		{cf, "CFStringCreateWithCString", &api.stringCreate},
		{cf, "CFRelease", &api.release},
		{cf, "kCFTypeDictionaryKeyCallBacks", &api.keyCallbacks},
		{cf, "kCFTypeDictionaryValueCallBacks", &api.valueCallbacks},
	} {
		if *symbol.into, err = dlsym(symbol.handle, symbol.name); err != nil {
			return securityAPI{}, err
		}
	}
	attribute, err := dlsym(sec, "kSecGuestAttributeAudit")
	if err != nil {
		return securityAPI{}, err
	}
	// The symbol is a CFStringRef variable; the dictionary needs its value.
	syscall_syscall6(libc_memmove_trampoline_addr, uintptr(unsafe.Pointer(&api.auditAttribute)), attribute, unsafe.Sizeof(api.auditAttribute), 0, 0, 0)
	if api.auditAttribute == 0 {
		return securityAPI{}, errors.New("kSecGuestAttributeAudit is empty")
	}
	return api, nil
}

func dlopen(path string) (uintptr, error) {
	name := append([]byte(path), 0)
	handle, _, _ := syscall_syscall6(libc_dlopen_trampoline_addr, uintptr(unsafe.Pointer(&name[0])), rtldNow, 0, 0, 0, 0)
	runtime.KeepAlive(name)
	if handle == 0 {
		return 0, fmt.Errorf("could not load %s", path)
	}
	return handle, nil
}

func dlsym(handle uintptr, symbol string) (uintptr, error) {
	name := append([]byte(symbol), 0)
	address, _, _ := syscall_syscall6(libc_dlsym_trampoline_addr, handle, uintptr(unsafe.Pointer(&name[0])), 0, 0, 0, 0)
	runtime.KeepAlive(name)
	if address == 0 {
		return 0, fmt.Errorf("%s is missing", symbol)
	}
	return address, nil
}

func (api securityAPI) call(fn uintptr, args ...uintptr) uintptr {
	var a [6]uintptr
	copy(a[:], args)
	r, _, _ := syscall_syscall6(fn, a[0], a[1], a[2], a[3], a[4], a[5])
	return r
}

func (api securityAPI) free(ref uintptr) {
	if ref != 0 {
		api.call(api.release, ref)
	}
}

// Signed reports whether the process the audit token names satisfies a code
// signing requirement, as macOS checks it: the token, not the pid, picks the
// process, so one that exits and whose pid is reused cannot take its place.
func Signed(token AuditToken, requirement string) (bool, error) {
	api, err := loadSecurity()
	if err != nil {
		return false, err
	}
	data := api.call(api.dataCreate, 0, uintptr(unsafe.Pointer(&token)), uintptr(auditTokenSize))
	runtime.KeepAlive(&token)
	if data == 0 {
		return false, errors.New("could not hold the audit token")
	}
	defer api.free(data)
	keys, values := []uintptr{api.auditAttribute}, []uintptr{data}
	attributes := api.call(api.dictionaryCreate, 0, uintptr(unsafe.Pointer(&keys[0])), uintptr(unsafe.Pointer(&values[0])), 1, api.keyCallbacks, api.valueCallbacks)
	runtime.KeepAlive(keys)
	runtime.KeepAlive(values)
	if attributes == 0 {
		return false, errors.New("could not build the guest attributes")
	}
	defer api.free(attributes)
	var code uintptr
	status := int32(api.call(api.copyGuest, 0, attributes, 0, uintptr(unsafe.Pointer(&code))))
	runtime.KeepAlive(&code)
	switch status {
	case 0:
	case errSecCSGuestInvalid, errSecCSNoSuchCode:
		return false, nil
	default:
		return false, fmt.Errorf("SecCodeCopyGuestWithAttributes: OSStatus %d", status)
	}
	defer api.free(code)
	text := append([]byte(requirement), 0)
	str := api.call(api.stringCreate, 0, uintptr(unsafe.Pointer(&text[0])), cfStringEncodingUTF8)
	runtime.KeepAlive(text)
	if str == 0 {
		return false, errors.New("could not hold the requirement")
	}
	defer api.free(str)
	var compiled uintptr
	if status := int32(api.call(api.requirementCreate, str, 0, uintptr(unsafe.Pointer(&compiled)))); status != 0 {
		return false, fmt.Errorf("the requirement %q does not compile: OSStatus %d", requirement, status)
	}
	runtime.KeepAlive(&compiled)
	defer api.free(compiled)
	switch status := int32(api.call(api.checkValidity, code, secCSStrictValidate, compiled)); status {
	case 0:
		return true, nil
	case errSecCSReqFailed:
		return false, nil
	default:
		return false, fmt.Errorf("SecCodeCheckValidity: OSStatus %d", status)
	}
}
