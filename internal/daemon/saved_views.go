package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/atomicfile"
	"github.com/zm2231/agenthail/internal/daemonctl"
)

const savePresentWait = 2 * time.Second

var savedListsLife = time.Minute

// savedViews is what the apps read first, written when the daemon stops so
// the next start can answer from it, marked stale, while it builds its own.
type savedViews struct {
	Format   string          `json:"format"`
	HostID   string          `json:"hostId"`
	SavedAt  time.Time       `json:"savedAt"`
	Overview *dashboardState `json:"overview,omitempty"`
	// Presented is set when the overview's sessions were presented as saved.
	Presented bool        `json:"presented,omitempty"`
	Pages     []savedPage `json:"pages,omitempty"`
}

// firstPage is a session view request for the first page of a scope, the
// only page an app reads before it has a revision. A search is never saved:
// each one would take a place from a list the apps show.
type firstPage struct {
	Scope   string             `json:"scope"`
	Filters SessionViewFilters `json:"filters"`
	Limit   int                `json:"limit"`
	Members bool               `json:"members"`
}

type savedPage struct {
	Request  firstPage           `json:"request"`
	Snapshot SessionViewSnapshot `json:"snapshot"`
}

// savedPages holds the first pages served since the start, newest first, and
// the ones restored from the last run until a build of each replaces them.
type savedPages struct {
	sync.Mutex
	served   []savedPage
	restored map[firstPage]SessionViewSnapshot
	warming  map[firstPage]bool
	answered map[firstPage]int
}

func firstPageOf(request sessionViewRequest) (firstPage, bool) {
	page := firstPage{Scope: request.Scope, Filters: request.Filters, Limit: request.Limit, Members: request.Members}
	return page, request.After == nil && request.Revision == "" && len(request.IDs) == 0 && request.Filters.Query == ""
}

func (p firstPage) request() sessionViewRequest {
	return sessionViewRequest{Scope: p.Scope, Filters: p.Filters, Limit: p.Limit, Members: p.Members}
}

func savedViewsPath() string {
	return filepath.Join(filepath.Dir(daemonctl.PidFilePath()), "saved-views.json")
}

// restoreViews reads the views the last run saved and removes the file, so a
// run that stops without saving leaves none behind. A file that does not
// read, that another host or catalog wrote, or that a build with another view
// format wrote, is ignored.
func (d *Daemon) restoreViews(dashboard *dashboardServer) {
	path := savedViewsPath()
	data, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		d.log.Printf("saved views: the last run left none; the first views wait for their builds")
		return
	}
	if removeErr := os.Remove(path); removeErr != nil && !errors.Is(removeErr, fs.ErrNotExist) {
		d.log.Printf("saved views: %s", removeErr)
	}
	var saved savedViews
	if err == nil {
		err = json.Unmarshal(data, &saved)
	}
	if err != nil {
		d.log.Printf("saved views: %s; the first views wait for their builds", err)
		return
	}
	epoch, _, err := d.Registry.CatalogState()
	format, formatErr := savedViewsFormat()
	refused := ""
	switch {
	case err != nil:
		refused = err.Error()
	case formatErr != nil:
		refused = formatErr.Error()
	case saved.Format != format:
		refused = "written in another view format"
	case saved.HostID != d.localHost().ID:
		refused = "written by another host"
	}
	if refused != "" {
		d.log.Printf("saved views: %s; the first views wait for their builds", refused)
		return
	}
	otherCatalog := saved.Overview != nil && saved.Overview.HostEpoch != epoch
	for _, page := range saved.Pages {
		otherCatalog = otherCatalog || page.Snapshot.HostEpoch != epoch
	}
	if otherCatalog {
		d.log.Printf("saved views: some were written from another catalog; those wait for their builds")
	}
	overview := "no overview"
	if saved.Overview != nil && saved.Overview.HostEpoch == epoch {
		overview = "the overview"
		state := *saved.Overview
		state.Daemon = cloneDashboardDaemon(state.Daemon)
		state.Daemon["pid"] = os.Getpid()
		state.presented = saved.Presented
		dashboard.stateMu.Lock()
		if dashboard.stateAt.IsZero() {
			dashboard.state, dashboard.stateAt, dashboard.restored = state, time.Now(), true
		}
		dashboard.stateMu.Unlock()
	}
	presentationEpoch := d.presentation.bootEpoch()
	pages := &d.savedPages
	pages.Lock()
	defer pages.Unlock()
	for _, page := range saved.Pages {
		_, saves := firstPageOf(page.Request.request())
		if page.Snapshot.HostEpoch != epoch || page.Snapshot.View == nil || !saves {
			continue
		}
		snapshot := page.Snapshot
		snapshot.Stale = true
		snapshot.PresentationPosition = PresentationPosition{HostID: snapshot.PresentationPosition.HostID, Epoch: presentationEpoch}
		if pages.restored == nil {
			pages.restored = map[firstPage]SessionViewSnapshot{}
		}
		pages.restored[page.Request] = snapshot
	}
	d.log.Printf("saved views: %s and %d session list(s), saved %s ago, answer until their builds are ready", overview, len(pages.restored), time.Since(saved.SavedAt).Round(time.Millisecond))
	life := savedListsLife
	time.AfterFunc(life, func() {
		if dropped := pages.dropUnasked(); dropped > 0 {
			d.log.Printf("saved views: dropped %d session list(s) nobody asked for within %s", dropped, life)
		}
	})
}

func (p *savedPages) dropUnasked() int {
	p.Lock()
	defer p.Unlock()
	held := len(p.restored)
	maps.DeleteFunc(p.restored, func(page firstPage, _ SessionViewSnapshot) bool { return !p.warming[page] })
	return held - len(p.restored)
}

// saveViews writes the last built overview and first pages for the next
// start to read. The overview's sessions are presented as they would be
// served, unless that takes longer than savePresentWait.
func (d *Daemon) saveViews(dashboard *dashboardServer) {
	format, err := savedViewsFormat()
	if err != nil {
		d.log.Printf("save the views: %s", err)
		return
	}
	saved := savedViews{Format: format, HostID: d.localHost().ID, SavedAt: time.Now().UTC()}
	if dashboard != nil {
		dashboard.stateMu.Lock()
		state, built := dashboard.state, !dashboard.stateAt.IsZero() && !dashboard.restored
		dashboard.stateMu.Unlock()
		if built {
			presented := make(chan *dashboardState, 1)
			dashboard.goWork(func(ctx context.Context) {
				ctx, cancel := context.WithTimeout(ctx, savePresentWait)
				defer cancel()
				presenter, err := d.settledRowPresenter(ctx, time.Now())
				if err != nil {
					presented <- nil
					return
				}
				shown := presentDashboardSessions(presenter, state, false)
				presented <- &shown
			})
			select {
			case shown := <-presented:
				if shown != nil {
					state, saved.Presented = *shown, true
				}
			case <-time.After(savePresentWait):
			}
			saved.Overview = &state
		}
	}
	d.savedPages.Lock()
	saved.Pages = slices.Clone(d.savedPages.served)
	d.savedPages.Unlock()
	if saved.Overview == nil && len(saved.Pages) == 0 {
		return
	}
	data, err := json.Marshal(saved)
	if err == nil {
		err = atomicfile.Write(savedViewsPath(), data, 0o600)
	}
	if err != nil {
		d.log.Printf("save the views: %s", err)
	}
}

// servedPage keeps the newest first page served for each request, and drops
// the restored one it replaces.
func (d *Daemon) servedPage(request sessionViewRequest, snapshot SessionViewSnapshot) {
	page, first := firstPageOf(request)
	if !first {
		return
	}
	pages := &d.savedPages
	pages.Lock()
	defer pages.Unlock()
	delete(pages.restored, page)
	pages.served = slices.DeleteFunc(pages.served, func(old savedPage) bool { return old.Request == page })
	pages.served = append([]savedPage{{Request: page, Snapshot: snapshot}}, pages.served...)
	if len(pages.served) > sessionViewCacheSize {
		pages.served = pages.served[:sessionViewCacheSize]
	}
}

// restoredPage answers a first page from the last run's saved one until a
// build of it lands, and starts that build.
func (d *Daemon) restoredPage(request sessionViewRequest) (SessionViewSnapshot, bool) {
	page, first := firstPageOf(request)
	if !first {
		return SessionViewSnapshot{}, false
	}
	pages := &d.savedPages
	pages.Lock()
	snapshot, ok := pages.restored[page]
	if ok {
		if pages.answered == nil {
			pages.answered = map[firstPage]int{}
		}
		pages.answered[page]++
	}
	start := ok && !pages.warming[page]
	if start {
		if pages.warming == nil {
			pages.warming = map[firstPage]bool{}
		}
		pages.warming[page] = true
	}
	pages.Unlock()
	if dashboard := d.dashboard.Load(); start && dashboard != nil {
		dashboard.goWork(func(ctx context.Context) { d.warmPage(ctx, page) })
	}
	return snapshot, ok
}

// warmPage builds a restored first page; serving it drops the saved one, and
// a build that fails drops it too, so the next read builds again.
func (d *Daemon) warmPage(ctx context.Context, page firstPage) {
	started := time.Now()
	_, err := d.readSessionView(ctx, page.request())
	took := time.Since(started).Round(time.Millisecond)
	pages := &d.savedPages
	pages.Lock()
	delete(pages.restored, page)
	delete(pages.warming, page)
	reads := pages.answered[page]
	delete(pages.answered, page)
	pages.Unlock()
	outcome := "built"
	if err != nil {
		outcome = err.Error()
	}
	d.log.Printf("first %s list: %s after %s; the saved one answered %d read(s) until then", page.Scope, outcome, took, reads)
}
