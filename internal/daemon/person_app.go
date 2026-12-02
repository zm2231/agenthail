package daemon

import (
	"context"
	"fmt"
	"net/http"
	"regexp"
	"sync"

	"github.com/zm2231/agenthail/internal/peerproc"
)

// The signed Agenthail app is the one caller on the local socket that speaks
// for the person: every process the person runs, agents included, can reach
// the socket, and only the app's code signature tells it apart. Release
// builds name the app's team and bundle identifier here.
var (
	personAppTeam       string
	personAppIdentifier = "com.agenthail.app"
)

// personAppActor names the app in what Agenthail records the person did there.
const personAppActor = "the Agenthail app"

var (
	appTeamPattern       = regexp.MustCompile(`^[A-Z0-9]{10}$`)
	appIdentifierPattern = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9.-]*$`)
)

// personAppRequirement is empty when the build names no team, and then no
// caller is the app.
func personAppRequirement() string {
	if !appTeamPattern.MatchString(personAppTeam) || !appIdentifierPattern.MatchString(personAppIdentifier) {
		return ""
	}
	return fmt.Sprintf(`anchor apple generic and identifier "%s" and certificate leaf[subject.OU] = "%s"`, personAppIdentifier, personAppTeam)
}

func signedPersonApp(peer peerproc.Peer) (bool, error) {
	requirement := personAppRequirement()
	if requirement == "" {
		return false, nil
	}
	return peerproc.Signed(peer.Token, requirement)
}

// localConn is one connection to the local socket. Its peer is checked once,
// against the audit token taken when it connected.
type localConn struct {
	peer peerproc.Peer
	once sync.Once
	app  bool
}

type localConnKey struct{}

func withLocalConn(ctx context.Context, peer peerproc.Peer) context.Context {
	return context.WithValue(ctx, localConnKey{}, &localConn{peer: peer})
}

func (d *Daemon) fromPersonApp(r *http.Request) bool {
	conn, ok := r.Context().Value(localConnKey{}).(*localConn)
	if !ok {
		return false
	}
	conn.once.Do(func() {
		check := d.signedApp
		if check == nil {
			check = signedPersonApp
		}
		app, err := check(conn.peer)
		if err != nil {
			d.log.Printf("local socket: check whether pid %d is the Agenthail app: %s", conn.peer.PID, err)
		}
		conn.app = app && err == nil
	})
	return conn.app
}
