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
	for _, candidate := range catalogScopes {
		families := p.families(candidate, filters)
		p.view.Counts[candidate] = countViewFamilies(families)
		if candidate == scope {
			p.view.Families = families
		}
	}
	p.view.Summary = p.summary(p.view.Families)
	kinds := map[string]bool{}
	for _, row := range rows {
		kinds[string(row.Surface)] = true
	}
	for kind := range kinds {
		summary := SessionViewSurface{Surface: kind, Counts: map[string]SessionViewCount{}}
		if filters.Surface != "" && filters.Surface != kind {
			continue
		}
		f := filters
		f.Surface = kind
		for _, candidate := range catalogScopes {
			families := p.families(candidate, f)
			summary.Counts[candidate] = countViewFamilies(families)
			if candidate == scope {
				summary.Summary = p.summary(families)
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

func (p *sessionViewPlan) qualifies(row *dashboardSession, scope string, filters SessionViewFilters) bool {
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
	return presentationMatches(row, scope, p.now) && (filters.Surface == "" || string(row.Surface) == filters.Surface) && (filters.Status == "" || row.Display.Kind == filters.Status) && (!filters.Attention || presentationNeedsYou(row)) && (filters.Worktree == "" || settledOnDisk(row.Worktree)) && (filters.Query == "" || strings.Contains(presentationSearch(*row), filters.Query))
}

func (p *sessionViewPlan) families(scope string, filters SessionViewFilters) []SessionViewFamily {
	matched := map[string]bool{}
	needed := map[string]bool{}
	for id, row := range p.rows {
		if !p.qualifies(row, scope, filters) {
			continue
		}
		matched[id] = true
	}
	for id := range matched {
		for at := id; at != "" && !needed[at]; at = p.up(at, matched) {
			needed[at] = true
		}
	}
	working := p.workingSubagents(matched)
	families := []SessionViewFamily{}
	for id, row := range p.rows {
		if p.roots[id] == "" || !needed[id] || p.up(id, matched) != "" {
			continue
		}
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

func (p *sessionViewPlan) summary(families []SessionViewFamily) SessionViewSummary {
	var result SessionViewSummary
	for _, family := range families {
		attention, working := false, false
		for _, member := range family.Members {
			if member.ContextOnly {
				continue
			}
			row := p.rows[member.ID]
			result.QueuedMessages += row.QueueCount
			attention = attention || presentationNeedsYou(row)
			working = working || presentationWorking(row)
		}
		switch {
		case attention:
			result.AttentionFamilies++
		case working:
			result.WorkingFamilies++
		}
	}
	return result
}
