package dashconfig

import (
	"fmt"
	"net"
	"os"
	"strconv"
)

// ListenerFDEnv names an inherited file descriptor holding a listener
// already bound to the dashboard's configured address. Only tests and the iOS
// live harness set it, so the port they chose is never free for another
// process to take before the daemon serves it; it is not a setting for people
// running Agenthail.
const ListenerFDEnv = "AGENTHAIL_DASHBOARD_LISTENER_FD"

// InheritedListener takes the listener ListenerFDEnv names,
// if it is set, and unsets it so no process this one starts sees it.
func InheritedListener() (net.Listener, error) {
	value, ok := os.LookupEnv(ListenerFDEnv)
	if !ok {
		return nil, nil
	}
	os.Unsetenv(ListenerFDEnv)
	fd, err := strconv.Atoi(value)
	if err != nil || fd < 3 {
		return nil, fmt.Errorf("%s=%q names no inherited file descriptor", ListenerFDEnv, value)
	}
	file := os.NewFile(uintptr(fd), "dashboard listener")
	defer file.Close()
	listener, err := net.FileListener(file)
	if err != nil {
		return nil, fmt.Errorf("%s=%d: %w", ListenerFDEnv, fd, err)
	}
	return listener, nil
}
