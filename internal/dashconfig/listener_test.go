package dashconfig

import (
	"net"
	"os"
	"strconv"
	"syscall"
	"testing"
)

func TestWithoutTheVariableNoListenerIsInherited(t *testing.T) {
	os.Unsetenv(ListenerFDEnv)
	if listener, err := InheritedListener(); listener != nil || err != nil {
		t.Fatalf("listener=%v err=%v, want none", listener, err)
	}
}

func TestAnInheritedListenerServesItsPortAndItsVariableIsCleared(t *testing.T) {
	bound, err := net.ListenTCP("tcp", &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	file, err := bound.File()
	bound.Close()
	if err != nil {
		t.Fatal(err)
	}
	fd, err := syscall.Dup(int(file.Fd()))
	file.Close()
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv(ListenerFDEnv, strconv.Itoa(fd))
	listener, err := InheritedListener()
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	if _, set := os.LookupEnv(ListenerFDEnv); set {
		t.Fatalf("%s is still set, so a process the daemon starts would see it", ListenerFDEnv)
	}
	if listener.Addr().String() != bound.Addr().String() {
		t.Fatalf("inherited %s, want %s", listener.Addr(), bound.Addr())
	}
	conn, err := net.Dial("tcp", listener.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	conn.Close()
	accepted, err := listener.Accept()
	if err != nil {
		t.Fatal(err)
	}
	accepted.Close()
}

func TestAVariableNamingNoInheritedDescriptorIsAnError(t *testing.T) {
	for _, value := range []string{"", "x", "2", "987654"} {
		t.Setenv(ListenerFDEnv, value)
		if listener, err := InheritedListener(); err == nil {
			listener.Close()
			t.Errorf("%s=%q was taken as a listener", ListenerFDEnv, value)
		}
	}
}
