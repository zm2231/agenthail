package daemon

import (
	"bytes"
	"os"
	"syscall"
	"unsafe"

	"golang.org/x/sys/unix"
)

func openedPath(file *os.File) (string, error) {
	buf := make([]byte, unix.PathMax)
	if _, _, errno := syscall.Syscall(syscall.SYS_FCNTL, file.Fd(), uintptr(unix.F_GETPATH), uintptr(unsafe.Pointer(&buf[0]))); errno != 0 {
		return "", errno
	}
	return string(buf[:bytes.IndexByte(buf, 0)]), nil
}
