package daemon

import (
	"context"
	"errors"
	"net"
	"net/http"
	"os"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/daemonctl"
	"github.com/zm2231/agenthail/internal/peerproc"
)

// localAncestors bounds the walk up a caller's process tree; a real tree is
// far shallower, and the bound only ends a walk that never reaches init.
const localAncestors = 256

type hostedProcesses interface {
	HostedProcessSession(ctx context.Context, pid int) string
}

// unnamedSession stands for a session process whose record cannot be read: an
// agent runs there, though Agenthail cannot say which.
const unnamedSession = "\x00unnamed"

// StartLocalSocket serves what only the person may do. A dashboard token is
// readable by every process the person runs, agents included, so a write
// here is the person's only from the signed Agenthail app; anyone else asks.
func (d *Daemon) StartLocalSocket() (func(), error) {
	path := daemonctl.LocalSocketPath()
	listener, err := listenUserSocket(path)
	if err != nil {
		return nil, err
	}
	mux := http.NewServeMux()
	mux.HandleFunc("/api/v1/agents", d.localAgentRolesHandler)
	mux.HandleFunc(daemonapi.IdentitySettingsPath, d.localIdentitySettingsHandler)
	mux.HandleFunc("/api/v1/actions", d.localAnswerHandler)
	mux.HandleFunc("/api/v1/asks", d.localAsksHandler)
	mux.HandleFunc("/api/v1/pairings", d.localPairingHandler)
	mux.HandleFunc("/api/v1/devices", d.localPairingHandler)
	mux.HandleFunc("/api/v1/hosts", d.localPairingHandler)
	mux.HandleFunc("/api/v1/host", d.localPairingHandler)
	mux.HandleFunc("/api/v1/host/signing-key", d.localPairingHandler)
	mux.HandleFunc("/api/v1/dashboard/login-links", d.localPairingHandler)
	mux.HandleFunc("/api/v1/approvals", d.localApprovalHandler)
	server := &http.Server{
		Handler:           mux,
		ReadHeaderTimeout: 5 * time.Second,
		ConnContext: func(ctx context.Context, conn net.Conn) context.Context {
			if peer, err := peerproc.Of(conn); err == nil {
				return withLocalConn(context.WithValue(ctx, mcpPeerKey{}, peer), peer)
			}
			return ctx
		},
	}
	go func() {
		if err := server.Serve(listener); err != nil && !errors.Is(err, http.ErrServerClosed) {
			d.log.Printf("local socket: %s", err)
		}
	}()
	return func() {
		ctx, cancel := context.WithTimeout(context.Background(), mcpSocketShutdown)
		defer cancel()
		if err := server.Shutdown(ctx); errors.Is(err, context.DeadlineExceeded) {
			_ = server.Close()
		}
		_ = os.Remove(path)
	}, nil
}

// agentProcessSession names the session pid runs inside: the process itself
// or any ancestor is a session's Claude process, a Codex process holding a
// thread, or a Claude process a Claude host started. A live Claude process
// whose session record cannot be read is a session too, named unnamedSession.
func (d *Daemon) agentProcessSession(ctx context.Context, pid int) string {
	owns := func(pid int) string {
		if id := d.claudeProcessSession(pid); id != "" {
			return id
		}
		if threads := d.processThreads(pid); len(threads) > 0 {
			return threads[0]
		}
		for _, adapter := range d.Surfaces {
			if hosted, ok := adapter.(hostedProcesses); ok {
				if id := hosted.HostedProcessSession(ctx, pid); id != "" {
					return id
				}
			}
		}
		if _, found := d.unreadableRecord(pid); found {
			return unnamedSession
		}
		return ""
	}
	if id := owns(pid); id != "" {
		return id
	}
	return ancestorSession(pid, localAncestors, owns)
}

type personOnlyWrite struct {
	title, tried, rule, event string
}

var (
	roleWrite     = personOnlyWrite{title: "Agent role change refused", tried: "tried to change agent roles", rule: "Change agent roles in the Agenthail app, on your phone, or in the dashboard.", event: "agent.role.refused"}
	settingsWrite = personOnlyWrite{title: "Identity settings change refused", tried: "tried to change an identity's settings", rule: "Change an identity's settings in the Agenthail app, on your phone, or in the dashboard.", event: "identity.settings.refused"}
	pairingWrite  = personOnlyWrite{title: "Pairing change refused", tried: "tried to pair or unpair a host or device", rule: "Pair hosts and devices in the Agenthail app, on your phone, or in the dashboard.", event: "pairing.refused"}
	answerWrite   = personOnlyWrite{title: "Answer for the person refused", tried: "tried to answer for the person", rule: "Answer this in the Agenthail app, on your phone, or in the dashboard.", event: "person.answer.refused"}
)

// fromThePerson passes a read from any named caller and a write only from the
// signed Agenthail app. Finding no agent above a process proves nothing: an
// agent can start one with no parent left.
func (d *Daemon) fromThePerson(w http.ResponseWriter, r *http.Request, write personOnlyWrite) bool {
	peer, ok := localPeer(w, r)
	if !ok {
		return false
	}
	if r.Method != http.MethodPost || d.fromPersonApp(r) {
		return true
	}
	switch session := d.agentProcessSession(r.Context(), peer.PID); session {
	case "":
	case unnamedSession:
		d.tellPerson(r.Context(), write.title, samePersonMessage("A command run inside an agent session Agenthail could not name "+write.tried+"."), "", write.event)
	default:
		d.tellPerson(r.Context(), write.title, personMessage{desktop: "A command run inside session " + d.resolveDisplay(session) + " " + write.tried + ".", push: "A command run inside session " + d.pushName(session) + " " + write.tried + "."}, session, write.event)
	}
	writeAPIError(w, http.StatusForbidden, "person_only", write.rule)
	return false
}

func (d *Daemon) refuseUnnamed(w http.ResponseWriter, r *http.Request, write personOnlyWrite) {
	d.tellPerson(r.Context(), write.title, samePersonMessage("A command run inside an agent session Agenthail could not name "+write.tried+"."), "", write.event)
	writeAPIError(w, http.StatusForbidden, "person_only", "This command runs inside an agent session Agenthail could not name: a Claude process among its parents has a session record that cannot be read. "+write.rule)
}

func (d *Daemon) localAgentRolesHandler(w http.ResponseWriter, r *http.Request) {
	if d.fromThePerson(w, r, roleWrite) {
		d.serveAgentRoles(w, r, personAppActor)
	}
}

func (d *Daemon) localIdentitySettingsHandler(w http.ResponseWriter, r *http.Request) {
	if d.fromThePerson(w, r, settingsWrite) {
		d.serveIdentitySettings(w, r, personAppActor)
	}
}
