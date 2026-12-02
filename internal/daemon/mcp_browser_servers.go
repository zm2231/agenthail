package daemon

import (
	"cmp"
	"encoding/json"
	"fmt"
	"slices"
	"strconv"
	"strings"

	"github.com/zm2231/agenthail/internal/listeners"
	"github.com/zm2231/agenthail/internal/surface"
)

type browserServer struct {
	Port    int    `json:"port"`
	Address string `json:"address"`
	PID     int    `json:"pid,omitempty"`
	Command string `json:"command,omitempty"`
	Session string `json:"session,omitempty"`
	Mine    bool   `json:"mine,omitempty"`
}

const browserCommandRunes = 80

// Sessions run as this user, so a listener whose owner it cannot inspect (PID 0)
// is not one a session started.
func (d *Daemon) browserServers(caller *mcpCaller, limit int, cursor string) (any, error) {
	limit, err := pageLimit(limit, 20, 50)
	if err != nil {
		return nil, err
	}
	after, err := parseServerCursor(cursor)
	if err != nil {
		return nil, err
	}
	variables := make([]string, len(surface.CallerIdentity))
	for index, source := range surface.CallerIdentity {
		variables[index] = source.Variable
	}
	found, err := listeners.Scan(variables)
	if err != nil {
		return nil, refuse("unavailable", "Listing this host's servers failed: "+err.Error())
	}
	visible, err := d.mcpVisibleSessions(caller, mcpFilterAllVisible)
	if err != nil {
		return nil, err
	}
	readable := map[string]bool{caller.session.ID: true}
	for _, session := range visible {
		readable[session.ID] = true
	}
	var servers []browserServer
	for _, listener := range found {
		if listener.PID == 0 {
			continue
		}
		server := browserServer{Port: listener.Port, Address: listener.Address, PID: listener.PID, Command: clipRunes(listener.Command, browserCommandRunes)}
		if session := d.listenerSession(listener.Env); readable[session] {
			server.Session, server.Mine = session, session == caller.session.ID
		}
		if after == nil || compareServers(server.key(), *after) > 0 {
			servers = append(servers, server)
		}
	}
	slices.SortFunc(servers, func(a, b browserServer) int { return compareServers(a.key(), b.key()) })
	page := []browserServer{}
	used := 0
	for _, server := range servers {
		encoded, _ := json.Marshal(server)
		if len(page) == limit || used+len(encoded) > mcpPageBudget {
			break
		}
		used += len(encoded)
		page = append(page, server)
	}
	result := map[string]any{"servers": page, "truncated": len(page) < len(servers)}
	if len(page) < len(servers) {
		result["nextCursor"] = page[len(page)-1].key().String()
	}
	return result, nil
}

type serverKey struct {
	rank    int
	port    int
	address string
	pid     int
}

func (s browserServer) key() serverKey {
	rank := 2
	switch {
	case s.Mine:
		rank = 0
	case s.Session != "":
		rank = 1
	}
	return serverKey{rank: rank, port: s.Port, address: s.Address, pid: s.PID}
}

func compareServers(a, b serverKey) int {
	return cmp.Or(cmp.Compare(a.rank, b.rank), cmp.Compare(a.port, b.port), cmp.Compare(a.address, b.address), cmp.Compare(a.pid, b.pid))
}

func (k serverKey) String() string {
	return fmt.Sprintf("%d:%d:%d:%s", k.rank, k.port, k.pid, k.address)
}

func parseServerCursor(cursor string) (*serverKey, error) {
	if cursor == "" {
		return nil, nil
	}
	invalid := refuse("invalid", "cursor is not a nextCursor from servers.")
	parts := strings.SplitN(cursor, ":", 4)
	if len(parts) != 4 {
		return nil, invalid
	}
	var key serverKey
	var err error
	if key.rank, err = strconv.Atoi(parts[0]); err != nil {
		return nil, invalid
	}
	if key.port, err = strconv.Atoi(parts[1]); err != nil {
		return nil, invalid
	}
	if key.pid, err = strconv.Atoi(parts[2]); err != nil {
		return nil, invalid
	}
	key.address = parts[3]
	if key.rank < 0 || key.rank > 2 || key.port < 1 || key.port > 65535 || key.pid < 1 || key.address == "" {
		return nil, invalid
	}
	return &key, nil
}

func (d *Daemon) listenerSession(env map[string]string) string {
	for _, source := range surface.CallerIdentity {
		if value := env[source.Variable]; value != "" {
			id, err := d.Registry.ExactTarget(surface.SurfaceKind(source.Surface), value)
			if err != nil {
				return ""
			}
			return id
		}
	}
	return ""
}
