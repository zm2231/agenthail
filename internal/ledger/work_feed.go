package ledger

import (
	"bytes"
	"crypto/rand"
	"maps"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"

	"github.com/zm2231/agenthail/internal/apitime"
)

var boardSerials atomic.Uint64

// workFeed remembers a project's work items as a read serves them, each with the revision it last changed at. A row
// also changes through other items, clauses and procedures, so what changed is found by encoding every row again and
// comparing, never by following what an event touched.
//
// The id is new each time a feed is made, so a version of another feed, ledger or process never matches this one.
type workFeed struct {
	mu       sync.Mutex
	id       string
	revision uint64
	summary  string
	built    bool
	// first is the revision the rows were built at. What an item read as before it is unknown.
	first   uint64
	serial  uint64
	applied int64
	rows    []workRow
	removed map[string]uint64
	labels  map[Phase]string
	steps   []Step
}

type workRow struct {
	ledgerEntry
	revision uint64
}

type workFeeds struct {
	mu    sync.Mutex
	byKey map[string]*workFeed
}

func (f *workFeeds) of(projectKey string) *workFeed {
	f.mu.Lock()
	defer f.mu.Unlock()
	feed := f.byKey[projectKey]
	if feed == nil {
		if f.byKey == nil {
			f.byKey = map[string]*workFeed{}
		}
		feed = &workFeed{id: rand.Text(), removed: map[string]uint64{}}
		f.byKey[projectKey] = feed
	}
	return feed
}

func (f *workFeeds) forget(projectKeys []string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	for _, key := range projectKeys {
		delete(f.byKey, key)
	}
}

type workState struct {
	serial  uint64
	applied int64
	items   []WorkItem
	labels  map[Phase]string
}

// workState is the work view's whole input at one moment. It holds no items when the board is still at the state the
// caller names.
func (b *Board) workState(serial uint64, applied int64) (workState, bool) {
	b.mu.RLock()
	defer b.mu.RUnlock()
	if b.serial == serial && b.applied == applied {
		return workState{}, false
	}
	state := workState{serial: b.serial, applied: b.applied, items: make([]WorkItem, 0, len(b.workItems)), labels: b.phaseLabelsNow()}
	for _, item := range b.workItems {
		state.items = append(state.items, b.view(item))
	}
	return state, true
}

// refresh brings the rows up to every committed event. The caller holds the feed's lock, so a board read later never
// loses to one read earlier.
func (f *workFeed) refresh(s *Store, projectKey string) error {
	board, err := s.Board(projectKey)
	if err != nil {
		return err
	}
	if steps := s.PluginSteps(projectKey); !slices.Equal(f.steps, steps) {
		f.steps = steps
		f.revision++
	}
	state, moved := board.workState(f.serial, f.applied)
	if !moved {
		return nil
	}
	before := make(map[string]workRow, len(f.rows))
	for _, row := range f.rows {
		before[row.id] = row
	}
	next := f.revision + 1
	changed := !f.built || !maps.Equal(f.labels, state.labels)
	rows := make([]workRow, 0, len(state.items))
	for _, item := range state.items {
		raw, err := apitime.Marshal(item)
		if err != nil {
			return err
		}
		row, held := before[item.ID]
		delete(before, item.ID)
		if !held || !bytes.Equal(row.raw, raw) {
			row = workRow{ledgerEntry: ledgerEntry{id: item.ID, raw: bytes.Clone(raw)}, revision: next}
			changed = true
		}
		rows = append(rows, row)
	}
	slices.SortFunc(rows, func(a, b workRow) int { return CompareIDs(a.id, b.id) })
	for _, row := range rows {
		delete(f.removed, row.id)
	}
	for id := range before {
		f.removed[id] = next
		changed = true
	}
	if changed {
		f.revision = next
	}
	if !f.built {
		f.built, f.first = true, f.revision
	}
	f.serial, f.applied, f.rows, f.labels = state.serial, state.applied, rows, state.labels
	return nil
}

func (f *workFeed) version() string { return f.id + "." + strconv.FormatUint(f.revision, 10) }

// revisionOf is the revision a version names, when this feed knows everything that changed after it.
func (f *workFeed) revisionOf(version string) (uint64, bool) {
	id, number, _ := strings.Cut(version, ".")
	revision, err := strconv.ParseUint(number, 10, 64)
	return revision, err == nil && id == f.id && revision >= f.first && revision <= f.revision
}

// WorkVersion is the version of a project's ledger: it moves when a work row or the caller's summary of the rest does.
// It builds no rows for a project whose work nobody has read.
func (s *Store) WorkVersion(projectKey, summary string) (string, error) {
	feed := s.feeds.of(projectKey)
	feed.mu.Lock()
	defer feed.mu.Unlock()
	if feed.built {
		if err := feed.refresh(s, projectKey); err != nil {
			return "", err
		}
	}
	if feed.summary != summary {
		feed.summary = summary
		feed.revision++
	}
	return feed.version(), nil
}

// readWork serves every work item or, with since, the ones that read differently now than at that version. A page's
// rows and version are taken together. A change made after the first page has a later revision than that page's
// version, so a reader that goes on from the first page's version gets it next time.
func (s *Store) readWork(projectKey string, req ReadRequest, limit int, result map[string]any) (map[string]any, error) {
	feed := s.feeds.of(projectKey)
	feed.mu.Lock()
	defer feed.mu.Unlock()
	if err := feed.refresh(s, projectKey); err != nil {
		return nil, err
	}
	var after uint64
	if req.Since != "" {
		revision, known := feed.revisionOf(req.Since)
		result["partial"] = known
		if known {
			after = revision
			if removed := feed.removedAfter(after); req.Cursor == "" && len(removed) > 0 {
				result["removed"] = removed
			}
		}
	}
	entries := make([]ledgerEntry, 0, len(feed.rows))
	for _, row := range feed.rows {
		if row.revision > after {
			entries = append(entries, row.ledgerEntry)
		}
	}
	page, next := pageEntries(entries, req.Cursor, limit, req.Budget)
	result["work"], result["truncated"] = page, next != ""
	if next != "" {
		result["nextCursor"] = next
	}
	result["phaseLabels"], result["version"] = feed.labels, feed.version()
	if feed.steps != nil {
		result["steps"] = feed.steps
	}
	return result, nil
}

func (f *workFeed) removedAfter(revision uint64) []string {
	var ids []string
	for id, at := range f.removed {
		if at > revision {
			ids = append(ids, id)
		}
	}
	slices.SortFunc(ids, CompareIDs)
	return ids
}
