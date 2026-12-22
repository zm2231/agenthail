package daemon

import (
	"sort"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
)

type sessionViewPlan struct {
	view     SessionView
	rows     map[string]*dashboardSession
	roots    map[string]string
	parent   map[string]string
	worker   map[string]bool
	children map[string][]string
	now      time.Time
}

func presentationCurrent(row *dashboardSession) bool {
	return !row.Archived && (row.Current && row.CurrentReason != "queued" || !row.PinnedAt.IsZero() || presentationWorking(row) || row.QueueCount > 0 || row.WaitingOn != nil || row.Attention != nil)
}

func presentationMatches(row *dashboardSession, scope string, now time.Time) bool {
	if scope == "archived" {
		return row.Archived
	}
	if row.Archived {
		return false
	}
	switch scope {
	case "all":
		return true
	case "running":
		return presentationWorking(row) && !presentationNeedsYou(row)
	case "current":
		return presentationCurrent(row)
	case "recent":
		return presentationCurrent(row) || !row.LastActive.IsZero() && !row.LastActive.Before(now.Add(-24*time.Hour))
	}
	return false
}

func presentationPinned(row *dashboardSession) bool {
	return presentationWorking(row) || row.QueueCount > 0 || row.WaitingOn != nil || row.Attention != nil
}

func newSessionViewPlan(rows []dashboardSession, scope string, filters SessionViewFilters, now time.Time) sessionViewPlan {
	p := sessionViewPlan{view: SessionView{Scope: scope, Filters: filters, AsOf: now, Counts: map[string]SessionViewCount{}, Projects: []SessionViewProject{}, Families: []SessionViewFamily{}, Surfaces: []SessionViewSurface{}}, rows: make(map[string]*dashboardSession, len(rows)), roots: map[string]string{}, parent: map[string]string{}, worker: map[string]bool{}, children: map[string][]string{}, now: now}
	for _, row := range rows {
		if row.Display == nil {
			display := sessionDisplay(row, now)
			row.Display = &display
		}
		p.rows[row.ID] = &row
	}
	p.link()
	for _, row := range rows {
		seen := map[string]bool{}
		at := row.ID
		for at != "" && !seen[at] {
			seen[at] = true
			member, found := p.rows[at]
			if !found {
				break
			}
			if p.parent[at] == "" {
				if !member.Delegated && member.Source != "subAgent" {
					p.roots[row.ID] = at
				}
				break
			}
			at = p.parent[at]
		}
		if parent := p.parent[row.ID]; parent != "" && p.roots[row.ID] != "" {
			p.children[parent] = append(p.children[parent], row.ID)
		}
		p.deadlines(row)
	}
	for parent := range p.children {
		sort.Slice(p.children[parent], func(i, j int) bool {
			return presentationBefore(*p.rows[p.children[parent][i]], *p.rows[p.children[parent][j]])
		})
	}
	matches := p.matches(filters)
	for _, candidate := range catalogScopes {
		tally := p.tally(matches[candidate])
		p.view.Counts[candidate] = tally.count
		if candidate == scope {
			p.view.Families, p.view.Summary = p.families(tally.matched), tally.summary
		}
	}
	kinds := map[string]bool{}
	for i := range rows {
		kinds[string(rows[i].Surface)] = true
	}
	for kind := range kinds {
		if filters.Surface != "" && filters.Surface != kind {
			continue
		}
		summary := SessionViewSurface{Surface: kind, Counts: map[string]SessionViewCount{}}
		for _, candidate := range catalogScopes {
			tally := p.tally(p.onSurface(matches[candidate], kind))
			summary.Counts[candidate] = tally.count
			if candidate == scope {
				summary.Summary = tally.summary
			}
		}
		p.view.Surfaces = append(p.view.Surfaces, summary)
	}
	sort.Slice(p.view.Surfaces, func(i, j int) bool { return p.view.Surfaces[i].Surface < p.view.Surfaces[j].Surface })
	p.orderProjects()
	return p
}

const sessionHold = 10 * time.Minute

func presentationNeedsYou(row *dashboardSession) bool {
	return !row.Archived && row.Attention != nil && row.Attention.Kind != daemonapi.AttentionReplacedRequest
}

func presentationWaitingSince(row *dashboardSession) time.Time {
	if row.WaitingOn == nil {
		return time.Time{}
	}
	return row.WaitingOn.Since
}

func (p *sessionViewPlan) held(activity time.Time) bool {
	return !activity.IsZero() && activity.After(p.now.Add(-sessionHold))
}

func presentationBefore(a, b dashboardSession) bool {
	if !a.RegisteredAt.Equal(b.RegisteredAt) {
		return a.RegisteredAt.After(b.RegisteredAt)
	}
	return a.ID < b.ID
}

func (p *sessionViewPlan) qualifies(row *dashboardSession, filters SessionViewFilters) bool {
	root := p.rows[p.roots[row.ID]]
	if root == nil {
		return false
	}
	if row.Subagent != nil && row.ID != root.ID && !row.Archived && !presentationMatches(row, "recent", p.now) {
		return false
	}
	if filters.ProjectID != "" && (root.Project == nil || root.Project.ID != filters.ProjectID) {
		return false
	}
	return (filters.Surface == "" || string(row.Surface) == filters.Surface) && (filters.Status == "" || row.Display.Kind == filters.Status) && (!filters.Attention || presentationNeedsYou(row)) && (filters.Worktree == "" || settledOnDisk(row.Worktree)) && (filters.Query == "" || strings.Contains(presentationSearch(*row), filters.Query))
}

func (p *sessionViewPlan) matches(filters SessionViewFilters) map[string][]string {
	matches := make(map[string][]string, len(catalogScopes))
	for id, row := range p.rows {
		if !p.qualifies(row, filters) {
			continue
		}
		for _, scope := range catalogScopes {
			if presentationMatches(row, scope, p.now) {
				matches[scope] = append(matches[scope], id)
			}
		}
	}
	return matches
}

func (p *sessionViewPlan) onSurface(ids []string, kind string) []string {
	if kind == "" {
		return ids
	}
	var kept []string
	for _, id := range ids {
		if string(p.rows[id].Surface) == kind {
			kept = append(kept, id)
		}
	}
	return kept
}

type sessionViewTally struct {
	matched map[string]bool
	count   SessionViewCount
	summary SessionViewSummary
}

// tally must count what families would build from the same ids.
func (p *sessionViewPlan) tally(ids []string) sessionViewTally {
	t := sessionViewTally{matched: make(map[string]bool, len(ids)), count: SessionViewCount{Sessions: len(ids)}}
	for _, id := range ids {
		t.matched[id] = true
	}
	type need struct{ attention, working bool }
	families := map[string]need{}
	for _, id := range ids {
		top := id
		for at := p.up(top, t.matched); at != ""; at = p.up(top, t.matched) {
			top = at
		}
		row, family := p.rows[id], families[top]
		family.attention = family.attention || presentationNeedsYou(row)
		family.working = family.working || presentationWorking(row)
		families[top] = family
		t.summary.QueuedMessages += row.QueueCount
	}
	t.count.Families = len(families)
	for _, family := range families {
		switch {
		case family.attention:
			t.summary.AttentionFamilies++
		case family.working:
			t.summary.WorkingFamilies++
		}
	}
	return t
}

func (p *sessionViewPlan) families(matched map[string]bool) []SessionViewFamily {
	needed := map[string]bool{}
	for id := range matched {
		for at := id; at != "" && !needed[at]; at = p.up(at, matched) {
			needed[at] = true
		}
	}
	working := p.workingSubagents(matched)
	families := []SessionViewFamily{}
	for id := range needed {
		if p.up(id, matched) != "" {
			continue
		}
		row := p.rows[id]
		family := SessionViewFamily{ID: id, RootID: id, Members: []SessionViewMember{}}
		if row.Project != nil {
			family.ProjectID = row.Project.ID
		}
		if row.Checkout != nil {
			family.CheckoutID = row.Checkout.ID
		}
		needsYou := false
		var waitingSince time.Time
		var walk func(string, int)
		walk = func(at string, depth int) {
			if !needed[at] {
				return
			}
			member := p.rows[at]
			pinned := matched[at] && presentationPinned(member)
			worker := depth > 0 && p.worker[at]
			task := worker && member.Task
			family.Members = append(family.Members, SessionViewMember{ID: at, Depth: depth, ContextOnly: !matched[at], Pinned: pinned, Worker: worker && !task, Task: task})
			family.Pinned = family.Pinned || pinned
			switch {
			case task && matched[at]:
				family.Tasks = rollUp(family.Tasks, member)
			case worker && matched[at]:
				family.Workers = rollUp(family.Workers, member)
			}
			if matched[at] && presentationNeedsYou(member) {
				needsYou = true
				if since := presentationWaitingSince(member); !since.IsZero() && (waitingSince.IsZero() || since.Before(waitingSince)) {
					waitingSince = since
				}
			}
			if matched[at] && member.LastActive.After(family.activity) {
				family.activity = member.LastActive
			}
			for _, child := range p.children[at] {
				if p.up(child, matched) == at {
					walk(child, depth+1)
				}
			}
		}
		walk(id, 0)
		family.WorkingSubagents = working[id]
		family.key = sessionViewKey{Band: sessionBandIdle, At: family.activity, ID: id}
		switch {
		case needsYou:
			family.key.Band, family.key.At = sessionBandNeedsYou, row.RegisteredAt
			if !waitingSince.IsZero() {
				family.key.At = waitingSince
			}
		case !row.PinnedAt.IsZero():
			family.key.Band, family.key.At = sessionBandPinned, row.PinnedAt
		case family.Pinned || p.held(family.activity):
			family.key.Band, family.key.At = sessionBandActive, row.RegisteredAt
		}
		family.Pinned = family.key.Band != sessionBandIdle
		families = append(families, family)
	}
	return families
}

func countViewFamilies(families []SessionViewFamily) SessionViewCount {
	count := SessionViewCount{Families: len(families)}
	for _, family := range families {
		for _, member := range family.Members {
			if !member.ContextOnly {
				count.Sessions++
			}
		}
	}
	return count
}
