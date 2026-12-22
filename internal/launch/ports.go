package launch

import (
	"errors"
	"net"
	"slices"
	"strconv"

	"github.com/zm2231/agenthail/internal/listeners"
)

// Launch ports come from a range below the ephemeral ports Linux (32768 on)
// and macOS (49152 on) hand to outgoing connections, so a port given to one
// launch is not taken meanwhile by a client socket.
const (
	PortFirst = 24000
	PortLast  = 24999
)

var ErrNoFreePort = errors.New("no free port is left in the launch range")

// AllocatePorts picks n ports in the range that no live launch holds and that
// nothing on this host listens on now.
func AllocatePorts(held map[int]bool, n int) ([]int, error) {
	var out []int
	for port := PortFirst; port <= PortLast && len(out) < n; port++ {
		if held[port] || !bindable(port) {
			continue
		}
		out = append(out, port)
	}
	if len(out) < n {
		return nil, ErrNoFreePort
	}
	return out, nil
}

func bindable(port int) bool {
	listener, err := net.Listen("tcp", ":"+strconv.Itoa(port))
	if err != nil {
		return false
	}
	_ = listener.Close()
	return true
}

// ListeningPorts are the TCP ports the given processes, or processes carrying
// the launch's marker, listen on.
func ListeningPorts(marker string, pids map[int]bool) ([]int, error) {
	found, err := listeners.Scan([]string{MarkerVariable})
	if err != nil {
		return nil, err
	}
	var ports []int
	for _, listener := range found {
		if listener.PID == 0 || !pids[listener.PID] && (marker == "" || listener.Env[MarkerVariable] != marker) {
			continue
		}
		if !slices.Contains(ports, listener.Port) {
			ports = append(ports, listener.Port)
		}
	}
	slices.Sort(ports)
	return ports, nil
}
