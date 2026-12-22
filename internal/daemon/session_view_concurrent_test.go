package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type viewAnswer struct {
	state SessionViewSnapshot
	err   error
}

func startViewRead(ctx context.Context, d *Daemon, scope string) <-chan viewAnswer {
	answered := make(chan viewAnswer, 1)
	go func() {
		state, err := d.readSessionView(ctx, sessionViewRequest{Scope: scope, Limit: 200, Members: true})
		answered <- viewAnswer{state, err}
	}()
	return answered
}

func awaitView(t *testing.T, what string, answered <-chan viewAnswer) SessionViewSnapshot {
	t.Helper()
	select {
	case answer := <-answered:
		if answer.err != nil {
			t.Fatalf("%s: %s", what, answer.err)
		}
		return answer.state
	case <-time.After(15 * time.Second):
		t.Fatalf("%s did not answer", what)
		return SessionViewSnapshot{}
	}
}

func holdFirstBuild(t *testing.T, d *Daemon, scope string) (reached <-chan struct{}, release func()) {
	t.Helper()
	at, held := make(chan struct{}), make(chan struct{})
	var first atomic.Bool
	d.presentation.building = func(building string) {
		if building == scope && first.CompareAndSwap(false, true) {
			close(at)
			<-held
		}
	}
	release = sync.OnceFunc(func() { close(held) })
	t.Cleanup(release)
	return at, release
}

func viewBuilds(d *Daemon) uint64 {
	d.presentation.Lock()
	defer d.presentation.Unlock()
	return d.presentation.builds
}

func renameSession(t *testing.T, reg *registry.Registry, id, name string) {
	t.Helper()
	if err := reg.SetAlias(name, id); err != nil {
		t.Fatal(err)
	}
}

func TestTheCurrentListAnswersWhileAnotherScopeIsStillBuilding(t *testing.T) {
	d, reg, _, _, _, _ := baseFixture(t)
	awaitView(t, "the first current read", startViewRead(t.Context(), d, "current"))
	reached, release := holdFirstBuild(t, d, "all")
	all := startViewRead(t.Context(), d, "all")
	<-reached
	awaitView(t, "a current read from the cache", startViewRead(t.Context(), d, "current"))
	renameSession(t, reg, "from", "renamed")
	awaitView(t, "a current read that builds", startViewRead(t.Context(), d, "current"))
	release()
	awaitView(t, "the held read", all)
}

func TestReadersOfOneListShareOneBuild(t *testing.T) {
	d, _, _, _, _, _ := baseFixture(t)
	reached, release := holdFirstBuild(t, d, "all")
	builds := viewBuilds(d)
	answers := []<-chan viewAnswer{startViewRead(t.Context(), d, "all")}
	<-reached
	for range 8 {
		answers = append(answers, startViewRead(t.Context(), d, "all"))
	}
	release()
	revisions := map[string]bool{}
	for _, answer := range answers {
		revisions[awaitView(t, "a reader", answer).View.Revision] = true
	}
	if built := viewBuilds(d) - builds; built != 1 || len(revisions) != 1 {
		t.Fatalf("nine readers of one list made %d builds and got %d revisions, want one of each", built, len(revisions))
	}
}

func TestAReaderThatGivesUpWhileWaitingLeavesAtOnce(t *testing.T) {
	d, _, _, _, _, _ := baseFixture(t)
	reached, release := holdFirstBuild(t, d, "all")
	building := startViewRead(t.Context(), d, "all")
	<-reached
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	waiting := startViewRead(ctx, d, "all")
	select {
	case answer := <-waiting:
		t.Fatalf("a second reader answered while the first still built: %v", answer.err)
	case <-time.After(100 * time.Millisecond):
	}
	cancel()
	select {
	case answer := <-waiting:
		if !errors.Is(answer.err, context.Canceled) {
			t.Fatalf("the reader that gave up got %v", answer.err)
		}
	case <-time.After(15 * time.Second):
		t.Fatal("a reader that gave up kept waiting for another reader's build")
	}
	release()
	awaitView(t, "the reader that built", building)
	awaitView(t, "a reader after one gave up", startViewRead(t.Context(), d, "all"))
}

func TestReadersThatEachGiveUpMidwayStillLeaveTheListBuilt(t *testing.T) {
	d, _, _, _, _, _ := baseFixture(t)
	awaitView(t, "a first read", startViewRead(t.Context(), d, "current"))
	builds := viewBuilds(d)
	var giveUp context.CancelFunc
	d.presentation.building = func(string) { giveUp() }
	for range 5 {
		var ctx context.Context
		ctx, giveUp = context.WithCancel(t.Context())
		<-startViewRead(ctx, d, "all")
		giveUp()
	}
	if built := viewBuilds(d) - builds; built != 1 {
		t.Fatalf("five readers that gave up during the build left %d builds, want the first one kept", built)
	}
}

func TestABuildThatFinishesLateDoesNotReplaceANewerList(t *testing.T) {
	d, reg, _, _, _, _ := baseFixture(t)
	reached, release := holdFirstBuild(t, d, "all")
	late := startViewRead(t.Context(), d, "all")
	<-reached
	renameSession(t, reg, "from", "renamed")
	awaitView(t, "a newer read", startViewRead(t.Context(), d, "current"))
	release()
	awaitView(t, "the late read", late)
	builds := viewBuilds(d)
	awaitView(t, "the newer list again", startViewRead(t.Context(), d, "current"))
	if viewBuilds(d) != builds {
		t.Fatal("a build that finished late dropped the newer list from the cache")
	}
}

// The apps adopt a list and then apply only the events after its catalogSeq.
func TestAListAndTheEventsAfterItMatchAFreshList(t *testing.T) {
	for _, moment := range []string{"while the list builds", "while its reader waits for another build"} {
		t.Run(moment, func(t *testing.T) {
			d, reg, fake, _, _, cwd := baseFixture(t)
			here := registry.ProjectRecord{ID: "project-here", WorkspaceRoot: cwd, Title: "here", Added: true, CreatedAt: time.Now()}
			if _, err := reg.AddProject(here, ""); err != nil {
				t.Fatal(err)
			}
			old := surface.Session{ID: "old", Name: "old", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Cwd: cwd, LastActive: time.Now().Add(-72 * time.Hour).Truncate(time.Millisecond)}
			fake.sessions[old.ID] = old
			if err := reg.RecordObservedSession(old); err != nil {
				t.Fatal(err)
			}
			d.discoverCatalog(t.Context())
			_, before, err := reg.CatalogState()
			if err != nil {
				t.Fatal(err)
			}

			reached, release := holdFirstBuild(t, d, "all")
			read := startViewRead(t.Context(), d, "all")
			<-reached
			if moment == "while its reader waits for another build" {
				building := read
				read = startViewRead(t.Context(), d, "all")
				defer func() { awaitView(t, "the read that built first", building) }()
			}
			spec := registry.CoordinatorSpec{ProjectID: here.ID, ProjectRoot: cwd, Cwd: cwd, Name: "lead-old", Surface: string(surface.KindCodex), SessionID: old.ID, ChangedAt: time.Now()}
			if _, err := reg.SetCoordinator(spec, registry.CoordinatorChange{SessionID: old.ID}); err != nil {
				t.Fatal(err)
			}
			d.discoverCatalog(t.Context())
			if _, after, err := reg.CatalogState(); err != nil || after == before {
				t.Fatalf("making the session a lead published nothing: seq %d, %v", after, err)
			}
			release()
			adopted := awaitView(t, "the list", read)

			window, err := reg.CatalogEventsAfter(adopted.CatalogSeq, 1000)
			if err != nil || window.Gap {
				t.Fatalf("events after %d: gap=%v %v", adopted.CatalogSeq, window.Gap, err)
			}
			events, err := d.listedCatalogEvents(window.Events)
			if err != nil {
				t.Fatal(err)
			}
			held := map[string]dashboardSession{}
			for _, row := range adopted.Sessions {
				held[row.ID] = row
			}
			for _, event := range events {
				if event.Type != "session.upserted" {
					continue
				}
				var payload struct{ Session dashboardSession }
				if err := json.Unmarshal(event.Payload, &payload); err != nil {
					t.Fatal(err)
				}
				held[event.EntityID] = payload.Session
			}
			fresh := awaitView(t, "a fresh list", startViewRead(t.Context(), d, "all"))
			if len(fresh.Sessions) != len(held) {
				t.Fatalf("the list and its events hold %d sessions, a fresh list %d", len(held), len(fresh.Sessions))
			}
			for _, want := range fresh.Sessions {
				got := held[want.ID]
				if g, w := comparableRow(t, got), comparableRow(t, want); g != w {
					t.Errorf("%s from the list and its events:\n%s\na fresh list:\n%s", want.ID, g, w)
				}
			}
			if !held[old.ID].Current {
				t.Error("the new lead is not current in the adopted list")
			}
		})
	}
}

func comparableRow(t *testing.T, row dashboardSession) string {
	t.Helper()
	// Only a stream row carries listed, and only a list row a bare freshness.
	row.Freshness, row.ObservedAt, row.Listed = nil, time.Time{}, false
	row.LastActive = row.LastActive.UTC()
	encoded, err := json.Marshal(row)
	if err != nil {
		t.Fatal(err)
	}
	return string(encoded)
}
