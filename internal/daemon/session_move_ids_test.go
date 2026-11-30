package daemon

import (
	"bufio"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"net/url"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestAMovedSessionKeepsTheIdsEachHostListsItBy(t *testing.T) {
	a, b, c := moveMesh(t, nil)
	if _, err := a.reg.AddProject(registry.ProjectRecord{ID: "project-widget", WorkspaceRoot: a.host.Cwd, Title: "widget", Added: true}, ""); err != nil {
		t.Fatal(err)
	}
	cloneCheckoutOn(t, a.host.Cwd, c)
	session := startMovable(t, a)
	id := session.ID
	aID, bID, cID := mustHostID(t, a.federationNode), mustHostID(t, b.federationNode), mustHostID(t, c.federationNode)
	nodes := map[string]*moveNode{aID: a, bID: b, cID: c}

	move := func(t *testing.T, from, to string, name string) {
		t.Helper()
		for hostID, node := range nodes {
			if hostID != from {
				listedFrom(t, node, nodes[from], from, id)
			}
		}
		marks := map[string]uint64{}
		for hostID, node := range nodes {
			marks[hostID] = latestCatalogSeq(t, node.reg)
		}
		if _, err := nodes[from].daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: id, Host: name}); err != nil {
			t.Fatal(err)
		}
		passes(nodes[to])
		for hostID, node := range nodes {
			old, want := hosts.Qualify(from, id), hosts.Qualify(to, id)
			switch hostID {
			case from:
				old = id
			case to:
				want = id
			}
			if got := streamedRekey(t, node, marks[hostID], old); got != want {
				t.Fatalf("host %s announced %s rekeyed to %q, want %q", hostID, old, got, want)
			}
		}
		idleOn(t, nodes[to], id)
	}
	returnedAs := func(t *testing.T, node *moveNode, query string) {
		t.Helper()
		response := node.request(t, http.MethodGet, "/api/v1/session?"+query, nil)
		var answer struct {
			Session struct {
				ID string `json:"id"`
			} `json:"session"`
		}
		if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &answer) != nil || answer.Session.ID != id {
			t.Fatalf("GET session?%s answered %d %s, want the session as %s", query, response.Code, response.Body.String(), id)
		}
	}

	t.Run("there", func(t *testing.T) {
		move(t, aID, bID, "b")
		returnedAs(t, b, "id="+url.QueryEscape(hosts.Qualify(aID, id)))
		returnedAs(t, b, "host=a&id="+url.QueryEscape(id))
		a.gate.proxyDown.Store(true)
		defer a.gate.proxyDown.Store(false)
		returnedAs(t, b, "id="+url.QueryEscape(hosts.Qualify(aID, id)))
		returnedAs(t, b, "host=a&id="+url.QueryEscape(id))
		if response := b.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "session-pin", "host": "a", "sessionId": id}); response.Code != http.StatusOK {
			t.Fatalf("pinning it here by the host it left answered %d %s", response.Code, response.Body.String())
		}
		if pinned, err := b.reg.SessionPinnedAt(id); err != nil || pinned.IsZero() {
			t.Fatalf("the pin did not land here: %v %v", pinned, err)
		}
		if err := b.reg.RecordObservedSession(surface.Session{ID: "listener", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}); err != nil {
			t.Fatal(err)
		}
		if response := b.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "relay-add", "host": "a", "fromId": id, "toId": "listener"}); response.Code != http.StatusOK {
			t.Fatalf("a relay from it named by the host it left answered %d %s", response.Code, response.Body.String())
		}
		routes, err := b.reg.ListRoutes()
		if err != nil || len(routes) != 1 || routes[0].FromSession != id {
			t.Fatalf("relays here=%+v err=%v, want the one from the session", routes, err)
		}
		if err := b.reg.RemoveRoute(routes[0].ID); err != nil {
			t.Fatal(err)
		}
		if routes, err := a.reg.ListRoutes(); err != nil || len(routes) != 0 {
			t.Fatalf("relays on the host it left=%+v err=%v", routes, err)
		}
	})
	t.Run("and back", func(t *testing.T) {
		move(t, bID, aID, "a")
		returnedAs(t, a, "id="+url.QueryEscape(hosts.Qualify(bID, id)))
		returnedAs(t, a, "host=b&id="+url.QueryEscape(id))
	})
	t.Run("on to a third host", func(t *testing.T) {
		move(t, aID, cID, "c")
		for _, qualified := range []string{hosts.Qualify(aID, id), hosts.Qualify(bID, id)} {
			returnedAs(t, c, "id="+url.QueryEscape(qualified))
		}
	})
}

func cloneCheckoutOn(t *testing.T, repo string, target *moveNode) {
	t.Helper()
	checkout := filepath.Join(target.host.Home, "checkouts", "widget")
	runGit(t, target.host.Home, "clone", "--quiet", repo, checkout)
	runGit(t, checkout, "remote", "set-url", "origin", moveRemote)
	if _, err := target.reg.AddProject(registry.ProjectRecord{ID: "project-widget", WorkspaceRoot: checkout, Title: "widget", Added: true}, ""); err != nil {
		t.Fatal(err)
	}
}

func listedFrom(t *testing.T, node, owner *moveNode, ownerID, id string) {
	t.Helper()
	testkit.Eventually(t, "the session to be listed as its host's", 15*time.Second, func() bool {
		owner.daemon.discoverCatalog(context.Background())
		host, err := node.reg.SessionHost(id)
		if err != nil || host != ownerID {
			return false
		}
		ids, err := node.reg.HostCatalogRowIDs(ownerID)
		return err == nil && slices.Contains(ids, id)
	})
}

func idleOn(t *testing.T, node *moveNode, id string) {
	t.Helper()
	client := claudehost.NewClient(node.host.Home)
	testkit.Eventually(t, "the moved session to be idle", 15*time.Second, func() bool {
		listing, err := client.List(context.Background())
		if err != nil {
			return false
		}
		i := slices.IndexFunc(listing.Sessions, func(s claudehost.Session) bool { return s.SessionID == id })
		return i >= 0 && listing.Sessions[i].State == "idle"
	})
}

func streamedRekey(t *testing.T, node *moveNode, after uint64, old string) string {
	t.Helper()
	server := httptest.NewServer(node.handler)
	defer server.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, server.URL+"/api/v1/catalog-events?after="+strconv.FormatUint(after, 10), nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer "+dashboardTestToken)
	request.AddCookie(browserCookie(t, node.reg))
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK {
		t.Fatalf("catalog stream answered %d", response.StatusCode)
	}
	reader := bufio.NewReader(response.Body)
	for {
		line, err := reader.ReadString('\n')
		if err != nil {
			t.Fatalf("the stream ended without removing %s: %v", old, err)
		}
		if !strings.HasPrefix(line, "data: ") {
			continue
		}
		var event catalogStreamEnvelope
		if json.Unmarshal([]byte(strings.TrimPrefix(line, "data: ")), &event) != nil || event.Type != "session.removed" {
			continue
		}
		var removal struct {
			SessionID string `json:"sessionId"`
			RekeyedTo string `json:"rekeyedTo"`
		}
		if json.Unmarshal(event.Data, &removal) == nil && removal.SessionID == old {
			return removal.RekeyedTo
		}
	}
}
