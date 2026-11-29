package daemon

import (
	"context"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

const (
	forkProject     = "repo:github.com/example/fork"
	upstreamProject = "repo:github.com/example/upstream"
)

func cloneWithOrigin(t *testing.T, origin, path, url string) string {
	t.Helper()
	cloneAt(t, origin, path)
	testkit.Git(t, path, "remote", "set-url", "origin", url)
	return path
}

func snapshotProject(t *testing.T, node *federationNode, id string) *dashboardProject {
	t.Helper()
	for _, project := range node.snapshot(t).Projects {
		if project.ID == id {
			return &project
		}
	}
	return nil
}

func linkAction(t *testing.T, node *federationNode, body map[string]string) {
	t.Helper()
	if response := node.request(t, http.MethodPost, "/api/v1/actions", body); response.Code != http.StatusOK {
		t.Fatalf("%s: %d %s", body["action"], response.Code, response.Body)
	}
}

func linkedFederation(t *testing.T) (laptop, server *federationNode) {
	t.Helper()
	t.Setenv("HOME", t.TempDir())
	origin := testkit.GitRepo(t)
	server = newFederationNode(t, "server-a")
	moveSessions(t, server, cloneWithOrigin(t, origin, filepath.Join(t.TempDir(), "fork"), "https://github.com/example/fork.git"))
	server.serve(t, nil)
	laptop = newFederationNode(t, "laptop-a")
	moveSessions(t, laptop, cloneWithOrigin(t, origin, filepath.Join(t.TempDir(), "upstream"), "https://github.com/example/upstream.git"))
	laptop.serve(t, nil)
	laptop.start(t, testRoots(server.server))
	server.start(t, testRoots(laptop.server))
	laptop.pair(t, server, "server")
	server.pair(t, laptop, "laptop")
	return laptop, server
}

func TestALinkJoinsAForkIntoUpstreamOnEveryPairedHostAndAnUnlinkMadeOfflineWins(t *testing.T) {
	laptop, server := linkedFederation(t)
	testkit.Eventually(t, "the laptop suggests linking the fork it shares history with", 10*time.Second, func() bool {
		suggested := map[string]string{}
		for _, project := range laptop.snapshot(t).Projects {
			for _, same := range project.SameHistory {
				suggested[project.ID] = same.ID
			}
		}
		return len(suggested) == 1 && (suggested[forkProject] == upstreamProject || suggested[upstreamProject] == forkProject)
	})

	linkAction(t, laptop, map[string]string{"action": "project-link", "projectId": forkProject, "survivor": upstreamProject})
	for name, node := range map[string]*federationNode{"laptop": laptop, "server": server} {
		testkit.Eventually(t, name+" lists the fork's checkout under upstream", 10*time.Second, func() bool {
			node.daemon.discoverCatalog(context.Background())
			project := snapshotProject(t, node, upstreamProject)
			return project != nil && len(project.Checkouts) == 2 && len(project.Linked) == 1 && project.Linked[0].ID == forkProject && snapshotProject(t, node, forkProject) == nil
		})
	}
	found, err := server.daemon.sessionProject(server.fake.sessions["server-a"])
	if err != nil || found == nil || found.ID != upstreamProject || found.LinkedFrom == nil || found.LinkedFrom.ID != forkProject {
		t.Fatalf("the server's fork session records its ledger and lead under %+v err=%v", found, err)
	}

	for _, node := range []*federationNode{laptop, server} {
		node.gate.proxyDown.Store(true)
		node.server.CloseClientConnections()
	}
	linkAction(t, server, map[string]string{"action": "project-unlink", "projectId": forkProject})
	laptop.daemon.discoverCatalog(context.Background())
	if project := snapshotProject(t, laptop, upstreamProject); project == nil || len(project.Linked) != 1 {
		t.Fatalf("the laptop dropped the link while the server was out of reach: %+v", project)
	}
	laptop.gate.proxyDown.Store(false)
	server.gate.proxyDown.Store(false)
	for name, node := range map[string]*federationNode{"laptop": laptop, "server": server} {
		testkit.Eventually(t, name+" takes the later unlink", 15*time.Second, func() bool {
			node.daemon.discoverCatalog(context.Background())
			fork, upstream := snapshotProject(t, node, forkProject), snapshotProject(t, node, upstreamProject)
			return fork != nil && upstream != nil && len(upstream.Linked) == 0
		})
	}
}

func namedLead(t *testing.T, node *federationNode, project, name string) {
	t.Helper()
	setLead(t, node, project, t.TempDir(), name, "", registry.CoordinatorChange{})
}

func clearLead(t *testing.T, node *federationNode, project string) {
	t.Helper()
	if _, err := node.reg.ClearCoordinator(project, "test", time.Time{}); err != nil {
		t.Fatal(err)
	}
	node.daemon.flushCatalog("coordinator " + project)
}

func leadHistory(t *testing.T, node *federationNode, project string) []string {
	t.Helper()
	history, err := node.reg.CoordinatorHistory(project)
	if err != nil {
		t.Fatal(err)
	}
	var entries []string
	for _, entry := range history {
		entries = append(entries, entry.Action+":"+entry.Name)
	}
	return entries
}

// caughtUp reports whether follower has applied every catalog event leader,
// paired with follower as name, has written.
func caughtUp(t *testing.T, follower, leader *federationNode, name string) bool {
	t.Helper()
	written, err := leader.reg.CatalogEventsAfter(0, 1)
	if err != nil {
		t.Fatal(err)
	}
	host, err := follower.reg.Host(name)
	if err != nil {
		t.Fatal(err)
	}
	return host.CatalogSeq >= written.LatestSeq
}

func linkHonoured(t *testing.T, node *federationNode) bool {
	t.Helper()
	node.daemon.discoverCatalog(context.Background())
	upstream := snapshotProject(t, node, upstreamProject)
	return upstream != nil && len(upstream.Linked) == 1 && snapshotProject(t, node, forkProject) == nil
}

func TestAForkWithPastLeadsJoinsUpstreamAndItsLeadHistoryFollowsOnEveryHost(t *testing.T) {
	laptop, server := linkedFederation(t)
	namedLead(t, laptop, forkProject, "laptop-fork-lead")
	clearLead(t, laptop, forkProject)
	// Until the server has the laptop's clear, it still holds the laptop's lead
	// and refuses one of its own.
	testkit.Eventually(t, "the server has every change the laptop made", 10*time.Second, func() bool { return caughtUp(t, server, laptop, "laptop") })
	namedLead(t, server, forkProject, "server-fork-lead")
	clearLead(t, server, forkProject)
	namedLead(t, laptop, upstreamProject, "upstream-lead")
	if err := ledger.NewStore(laptop.reg.WriteDB(), laptop.reg.ReadDB()).Enable(upstreamProject, ledger.AttachEachPrompt); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the link is taken once the laptop no longer mirrors the server's cleared fork lead", 10*time.Second, func() bool {
		response := laptop.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "project-link", "projectId": forkProject, "survivor": upstreamProject})
		return response.Code == http.StatusOK
	})
	want := map[*federationNode][]string{
		laptop: {"set:laptop-fork-lead", "cleared:laptop-fork-lead", "set:upstream-lead"},
		server: {"set:server-fork-lead", "cleared:server-fork-lead"},
	}
	for node, entries := range want {
		testkit.Eventually(t, "the link is honoured and the fork's past leads are upstream's", 15*time.Second, func() bool {
			return linkHonoured(t, node) && len(leadHistory(t, node, forkProject)) == 0 && slices.Equal(leadHistory(t, node, upstreamProject), entries)
		})
	}

	linkAction(t, laptop, map[string]string{"action": "project-unlink", "projectId": forkProject})
	for node, entries := range want {
		testkit.Eventually(t, "the unlink reaches the host and the moved history stays upstream's", 15*time.Second, func() bool {
			node.daemon.discoverCatalog(context.Background())
			upstream := snapshotProject(t, node, upstreamProject)
			return upstream != nil && len(upstream.Linked) == 0 && snapshotProject(t, node, forkProject) != nil && len(leadHistory(t, node, forkProject)) == 0 && slices.Equal(leadHistory(t, node, upstreamProject), entries)
		})
	}
	linkAction(t, laptop, map[string]string{"action": "project-link", "projectId": forkProject, "survivor": upstreamProject})
	testkit.Eventually(t, "the fork links again", 15*time.Second, func() bool { return linkHonoured(t, laptop) && linkHonoured(t, server) })
}

func TestAHostHoldsALinkWhileTheForkHasALeadThereAndReleasesItWhenTheLeadIsCleared(t *testing.T) {
	laptop, server := linkedFederation(t)
	for _, node := range []*federationNode{laptop, server} {
		node.gate.proxyDown.Store(true)
		node.server.CloseClientConnections()
	}
	namedLead(t, server, forkProject, "server-fork-lead")
	linkAction(t, laptop, map[string]string{"action": "project-link", "projectId": forkProject, "survivor": upstreamProject})
	laptop.gate.proxyDown.Store(false)
	server.gate.proxyDown.Store(false)
	testkit.Eventually(t, "the server takes the link and holds it for its fork's lead", 15*time.Second, func() bool {
		links, err := server.reg.ProjectLinks()
		if err != nil || len(links) != 1 || !links[0].Linked {
			return false
		}
		server.daemon.discoverCatalog(context.Background())
		fork := snapshotProject(t, server, forkProject)
		return fork != nil && fork.LinkHeld != ""
	})
	if entries := leadHistory(t, server, forkProject); !slices.Equal(entries, []string{"set:server-fork-lead"}) {
		t.Fatalf("fork history while held = %v, want the current lead's record kept", entries)
	}
	clearLead(t, server, forkProject)
	testkit.Eventually(t, "clearing the lead releases the link and moves the fork's history", 15*time.Second, func() bool {
		return linkHonoured(t, server) && len(leadHistory(t, server, forkProject)) == 0 && slices.Equal(leadHistory(t, server, upstreamProject), []string{"set:server-fork-lead", "cleared:server-fork-lead"})
	})
}

func TestALinkRefusesToStrandAProjectsLeadAndNamesTheWayRound(t *testing.T) {
	cases := []struct {
		name   string
		leads  []string
		boards []string
		want   string
	}{
		{"only the joined project has a lead", []string{forkProject}, nil, "fork already has a lead of its own; link the other way round: agenthail project link " + upstreamProject + " " + forkProject},
		{"both projects have a lead", []string{forkProject, upstreamProject}, nil, "fork has a lead and upstream has a lead; merging two projects' leads and ledger boards isn't supported"},
		{"both projects have a ledger board", nil, []string{forkProject, upstreamProject}, "fork has a ledger board and upstream has a ledger board; merging two projects' leads and ledger boards isn't supported"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Setenv("HOME", t.TempDir())
			node := newFederationNode(t)
			root := t.TempDir()
			for index, project := range c.leads {
				spec := registry.CoordinatorSpec{ProjectID: project, ProjectRoot: root, Name: fmt.Sprintf("lead-%d", index), Surface: "codex", Cwd: root}
				if _, err := node.reg.SetCoordinator(spec, registry.CoordinatorChange{ChangedBy: "test"}); err != nil {
					t.Fatal(err)
				}
			}
			for _, project := range c.boards {
				if err := ledger.NewStore(node.reg.WriteDB(), node.reg.ReadDB()).Enable(project, ledger.AttachEachPrompt); err != nil {
					t.Fatal(err)
				}
			}
			response := node.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "project-link", "projectId": forkProject, "survivor": upstreamProject})
			if response.Code != http.StatusConflict || !strings.Contains(response.Body.String(), c.want) {
				t.Fatalf("link: %d %s; want %q", response.Code, response.Body, c.want)
			}
			if links, err := node.reg.ProjectLinks(); err != nil || len(links) != 0 {
				t.Fatalf("a refused link was recorded: %+v err=%v", links, err)
			}
		})
	}
}

func addProjectAt(t *testing.T, node *federationNode, folder string) {
	t.Helper()
	if response := node.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "project-add", "path": folder}); response.Code != http.StatusOK {
		t.Fatalf("add %s: %d %s", folder, response.Code, response.Body)
	}
	node.daemon.discoverCatalog(context.Background())
}

func suggestedPairs(t *testing.T, node *federationNode) map[string]bool {
	t.Helper()
	pairs := map[string]bool{}
	for _, project := range node.snapshot(t).Projects {
		for _, same := range project.SameHistory {
			pair := []string{project.ID, same.ID}
			slices.Sort(pair)
			pairs[strings.Join(pair, " ")] = true
		}
	}
	return pairs
}

func TestProjectsAddedOnTwoComputersAreSuggestedWhenTheyAreTheSameFolderOfOneHistory(t *testing.T) {
	cases := []struct {
		name                 string
		serverDir, laptopDir string
		addServer, addLaptop bool
		serverID, laptopID   string
		suggested            bool
		serverIdle           bool
	}{
		{"both added", "", "", true, true, forkProject, upstreamProject, true, false},
		{"added and not added", "", "", false, true, forkProject, upstreamProject, true, false},
		{"the same subfolder", "src", "src", true, true, forkProject + "::src", upstreamProject + "::src", true, false},
		{"different subfolders", "src", "docs", true, true, forkProject + "::src", upstreamProject + "::docs", false, false},
		{"added with no session on its computer", "", "", true, false, forkProject, upstreamProject, true, true},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Setenv("HOME", t.TempDir())
			origin := testkit.GitRepo(t)
			fork := cloneWithOrigin(t, origin, filepath.Join(t.TempDir(), "fork"), "https://github.com/example/fork.git")
			upstream := cloneWithOrigin(t, origin, filepath.Join(t.TempDir(), "upstream"), "https://github.com/example/upstream.git")
			for _, dir := range []string{filepath.Join(fork, c.serverDir), filepath.Join(upstream, c.laptopDir)} {
				if err := os.MkdirAll(dir, 0700); err != nil {
					t.Fatal(err)
				}
			}
			server := newFederationNode(t, "server-a")
			if !c.serverIdle {
				moveSessions(t, server, filepath.Join(fork, c.serverDir))
			}
			server.serve(t, nil)
			laptop := newFederationNode(t, "laptop-a")
			moveSessions(t, laptop, filepath.Join(upstream, c.laptopDir))
			laptop.serve(t, nil)
			if c.addServer {
				addProjectAt(t, server, filepath.Join(fork, c.serverDir))
			}
			if c.addLaptop {
				addProjectAt(t, laptop, filepath.Join(upstream, c.laptopDir))
			}
			laptop.start(t, testRoots(server.server))
			server.start(t, testRoots(laptop.server))
			laptop.pair(t, server, "server")
			server.pair(t, laptop, "laptop")

			observer := laptop
			if c.serverIdle {
				observer = server
			}
			pair := []string{c.serverID, c.laptopID}
			slices.Sort(pair)
			testkit.Eventually(t, "both projects are listed", 10*time.Second, func() bool {
				observer.daemon.discoverCatalog(context.Background())
				return snapshotProject(t, observer, c.serverID) != nil && snapshotProject(t, observer, c.laptopID) != nil && (!c.suggested || suggestedPairs(t, observer)[strings.Join(pair, " ")])
			})
			if pairs := suggestedPairs(t, observer); len(pairs) != map[bool]int{true: 1, false: 0}[c.suggested] {
				t.Fatalf("suggested %v, want %v for %s and %s", pairs, c.suggested, c.serverID, c.laptopID)
			}
		})
	}
}

func TestAWorktreeIsNotSuggestedWithItsOwnCheckoutButAnotherCloneIs(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	origin := testkit.GitRepo(t)
	upstream := cloneWithOrigin(t, origin, filepath.Join(t.TempDir(), "upstream"), "https://github.com/example/upstream.git")
	worktree := filepath.Join(t.TempDir(), "upstream-task")
	testkit.Git(t, upstream, "worktree", "add", "-b", "task", worktree)
	fork := cloneWithOrigin(t, origin, filepath.Join(t.TempDir(), "fork"), "https://github.com/example/fork.git")
	node := newFederationNode(t, "main-a", "worktree-a", "fork-a")
	for id, cwd := range map[string]string{"main-a": upstream, "worktree-a": worktree, "fork-a": fork} {
		session := node.fake.sessions[id]
		session.Cwd = cwd
		node.fake.sessions[id] = session
		if err := node.reg.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
	}
	addProjectAt(t, node, upstream)
	addProjectAt(t, node, worktree)

	ids := map[string]string{}
	for _, session := range node.snapshot(t).Sessions {
		if session.Project != nil {
			ids[session.ID] = session.Project.ID
		}
	}
	if ids["main-a"] == "" || ids["worktree-a"] == "" || ids["main-a"] == ids["worktree-a"] || ids["fork-a"] != forkProject {
		t.Fatalf("projects by session = %v, want the worktree as a project of its own and the fork as %s", ids, forkProject)
	}
	pairOf := func(a, b string) string {
		pair := []string{a, b}
		slices.Sort(pair)
		return strings.Join(pair, " ")
	}
	pairs := suggestedPairs(t, node)
	if pairs[pairOf(ids["main-a"], ids["worktree-a"])] || !pairs[pairOf(ids["main-a"], forkProject)] {
		t.Fatalf("suggested %v, want the fork with the checkout and never the worktree with its own checkout", pairs)
	}
}
