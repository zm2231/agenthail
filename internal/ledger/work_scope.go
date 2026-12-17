package ledger

import (
	"encoding/json"
	"fmt"
	"maps"
	"slices"
	"strings"
	"unicode/utf8"
)

const (
	WorkResearch WorkType = "research"
	WorkModelRun WorkType = "model-run"
	WorkUIChange WorkType = "ui-change"
)

const (
	WorkScope     WorkAction = "scope"
	WorkProcedure WorkAction = "procedure"
)

const workProcedureVersion = 1

const (
	SectionProblem          = "problem"
	SectionPriorArt         = "prior-art"
	SectionCurrentBehavior  = "current-behavior"
	SectionBeforeAfter      = "before-after"
	SectionPreserve         = "preserve"
	SectionExamples         = "examples"
	SectionSplittingExample = "splitting-example"
	SectionAssumptions      = "assumptions"
	SectionKillAssumption   = "kill-assumption"
	SectionMethod           = "method"
	SectionDataset          = "dataset"
	SectionPilot            = "pilot"
	SectionCost             = "cost"
	SectionAlternatives     = "alternatives"
	SectionAuthority        = "authority"
)

var typeSections = map[WorkType][]string{
	WorkFeature:  {SectionProblem, SectionPriorArt, SectionCurrentBehavior, SectionBeforeAfter, SectionPreserve, SectionExamples, SectionSplittingExample, SectionAssumptions, SectionAlternatives, SectionAuthority},
	WorkUIChange: {SectionPriorArt, SectionCurrentBehavior, SectionBeforeAfter, SectionPreserve, SectionExamples, SectionAssumptions, SectionAuthority},
	WorkBug:      {SectionProblem, SectionCurrentBehavior, SectionBeforeAfter, SectionPreserve, SectionExamples},
	WorkResearch: {SectionProblem, SectionPriorArt, SectionMethod, SectionExamples, SectionSplittingExample, SectionAssumptions},
	WorkModelRun: {SectionProblem, SectionPriorArt, SectionMethod, SectionDataset, SectionPilot, SectionCost, SectionExamples, SectionSplittingExample, SectionAssumptions, SectionKillAssumption, SectionAuthority},
}

var textSections = []string{SectionProblem, SectionPriorArt, SectionCurrentBehavior, SectionBeforeAfter, SectionPreserve, SectionExamples, SectionSplittingExample, SectionMethod, SectionDataset, SectionPilot, SectionCost, SectionAlternatives, SectionAuthority}

var sectionName = map[string]string{
	SectionProblem:          "the problem",
	SectionPriorArt:         "prior art: what already exists, here or in other work",
	SectionCurrentBehavior:  "current behavior",
	SectionBeforeAfter:      "before and after",
	SectionPreserve:         "what must not change (a preserve on the ask, or this section)",
	SectionExamples:         "examples (on the ask, or this section)",
	SectionSplittingExample: "an example where two readings of the ask disagree (on the ask, or this section)",
	SectionAssumptions:      "at least one assumption with its check",
	SectionKillAssumption:   "an assumption that would make the run worthless if false (kill)",
	SectionMethod:           "the method",
	SectionDataset:          "the dataset: counts, sources, gaps and how it was verified",
	SectionPilot:            "a pilot and its result",
	SectionCost:             "the cost",
	SectionAlternatives:     "alternatives",
	SectionAuthority:        "authority: what the holder may do alone, and limits",
}

const maxScopeRunes = 8000

type Assumption struct {
	ID     string `json:"id"`
	Claim  string `json:"claim"`
	Why    string `json:"why,omitempty"`
	Check  string `json:"check"`
	Kill   bool   `json:"kill,omitempty"`
	Status string `json:"status"`
}

const (
	AssumptionUnverified = "unverified"
	AssumptionConfirmed  = "confirmed"
	AssumptionRefuted    = "refuted"
)

type ScopeWrite struct {
	Sections    map[string]string `json:"sections,omitempty"`
	Assumptions []Assumption      `json:"assumptions,omitempty"`
	Drop        []string          `json:"drop,omitempty"`
}

type WorkScopePayload struct {
	ItemID      string            `json:"itemId"`
	Sections    map[string]string `json:"sections,omitempty"`
	Assumptions []Assumption      `json:"assumptions,omitempty"`
	Drop        []string          `json:"drop,omitempty"`
	Actor       string            `json:"actor"`
}

type WorkProcedurePayload struct {
	Type     WorkType `json:"type"`
	Sections []string `json:"sections"`
	Actor    string   `json:"actor"`
}

func (b *Board) planWorkScope(req WorkRequest) (EventType, any, string, error) {
	item := b.workItems[req.ItemID]
	if item == nil {
		return "", nil, "", refuse("%q is not a work item in %s", req.ItemID, req.ProjectKey)
	}
	if item.State.settled() || item.State == WorkDeleted {
		return "", nil, "", refuse("%s is %s; scoping is written before it is settled", item.ID, item.State)
	}
	if item.Assignee != req.SessionID && !req.AsLead {
		holder := item.Assignee
		if holder == "" {
			holder = "no one"
		}
		return "", nil, "", refuse("%s is held by %s; its holder scopes it, or the project's lead with asLead", item.ID, holder)
	}
	if req.Scope == nil || len(req.Scope.Sections) == 0 && len(req.Scope.Assumptions) == 0 && len(req.Scope.Drop) == 0 {
		return "", nil, "", refuse("scope needs sections {name: text}, assumptions [{claim, check}] or drop [assumption ids]")
	}
	allowed := b.textSectionsFor(item.Type)
	sections := map[string]string{}
	for name, text := range req.Scope.Sections {
		name = strings.ToLower(strings.TrimSpace(name))
		if !slices.Contains(allowed, name) {
			return "", nil, "", refuse("%q is not a section; the sections are %s", name, strings.Join(allowed, ", "))
		}
		text = strings.TrimSpace(text)
		if utf8.RuneCountInString(text) > maxScopeRunes {
			return "", nil, "", refuse("a section is at most %d characters; put the rest in a view and name it here", maxScopeRunes)
		}
		sections[name] = text
	}
	next := item.AssumptionSeq
	var assumptions []Assumption
	for _, a := range req.Scope.Assumptions {
		a.Claim, a.Why, a.Check = strings.TrimSpace(a.Claim), strings.TrimSpace(a.Why), strings.TrimSpace(a.Check)
		if a.Claim == "" || a.Check == "" {
			return "", nil, "", refuse("an assumption needs its claim and the cheapest check that would settle it")
		}
		if a.ID = strings.TrimSpace(a.ID); a.ID == "" {
			next++
			a.ID = fmt.Sprintf("A%d", next)
		} else if !slices.ContainsFunc(item.Assumptions, func(have Assumption) bool { return have.ID == a.ID }) {
			return "", nil, "", refuse("%s has no assumption %s; leave id out to add one", item.ID, a.ID)
		}
		a.Status = AssumptionUnverified
		if have := item.assumption(a.ID); have != nil {
			a.Status = have.Status
		}
		assumptions = append(assumptions, a)
	}
	for _, id := range req.Scope.Drop {
		if item.assumption(id) == nil {
			return "", nil, "", refuse("%s has no assumption %s", item.ID, id)
		}
	}
	payload := WorkScopePayload{ItemID: item.ID, Sections: sections, Assumptions: assumptions, Drop: req.Scope.Drop, Actor: req.SessionID}
	after := item.clone()
	after.applyScope(payload)
	readback := fmt.Sprintf("scope on %s", item.ID)
	if missing := b.scopeMissing(&after); len(missing) > 0 {
		readback += "; still missing: " + strings.Join(missing, "; ")
	} else if b.scopeRequired(&after) {
		readback += "; scoping is complete"
	}
	return EventWorkScope, payload, readback, nil
}

func (b *Board) planWorkProcedure(req WorkRequest) (EventType, any, string, error) {
	if !req.AsLead {
		return "", nil, "", refuse("the project's lead sets what a type of item must be scoped with, with asLead")
	}
	typ, err := workType(string(req.Fields.Type))
	if err != nil || typ == "" {
		return "", nil, "", refuse("procedure needs fields.type: the type of item it adds sections to")
	}
	var sections []string
	for _, name := range req.Procedure {
		name = strings.ToLower(strings.TrimSpace(name))
		if name == "" || strings.ContainsAny(name, " \t\n") {
			return "", nil, "", refuse("a section name is one word, dashes allowed: %q", name)
		}
		if !slices.Contains(sections, name) {
			sections = append(sections, name)
		}
	}
	return EventWorkProcedure, WorkProcedurePayload{Type: typ, Sections: sections, Actor: req.SessionID},
		fmt.Sprintf("%s items in this project also need: %s", typ, orNone(sections)), nil
}

func orNone(names []string) string {
	if len(names) == 0 {
		return "nothing more"
	}
	return strings.Join(names, ", ")
}

func (b *Board) applyWorkScope(event Event) error {
	var p WorkScopePayload
	if err := json.Unmarshal(event.Payload, &p); err != nil {
		return err
	}
	item := b.workItems[p.ItemID]
	if item == nil {
		return nil
	}
	item.applyScope(p)
	item.Timeline = append(item.Timeline, WorkEntry{At: event.CreatedAt, Actor: p.Actor, Kind: "scope", Text: scopeSummary(p)})
	return nil
}

func (b *Board) applyWorkProcedure(event Event) error {
	var p WorkProcedurePayload
	if err := json.Unmarshal(event.Payload, &p); err != nil {
		return err
	}
	if b.procedures == nil {
		b.procedures = map[WorkType][]string{}
	}
	if len(p.Sections) == 0 {
		delete(b.procedures, p.Type)
		return nil
	}
	b.procedures[p.Type] = p.Sections
	return nil
}

func (item *WorkItem) applyScope(p WorkScopePayload) {
	for name, text := range p.Sections {
		if item.Sections == nil {
			item.Sections = map[string]string{}
		}
		if text == "" {
			delete(item.Sections, name)
		} else {
			item.Sections[name] = text
		}
	}
	for _, a := range p.Assumptions {
		if have := item.assumption(a.ID); have != nil {
			*have = a
		} else {
			item.Assumptions = append(item.Assumptions, a)
		}
		var n int
		if _, err := fmt.Sscanf(a.ID, "A%d", &n); err == nil && n > item.AssumptionSeq {
			item.AssumptionSeq = n
		}
	}
	item.Assumptions = slices.DeleteFunc(item.Assumptions, func(a Assumption) bool { return slices.Contains(p.Drop, a.ID) })
}

func (item *WorkItem) assumption(id string) *Assumption {
	for i := range item.Assumptions {
		if item.Assumptions[i].ID == id {
			return &item.Assumptions[i]
		}
	}
	return nil
}

func (item WorkItem) clone() WorkItem {
	item.Sections = maps.Clone(item.Sections)
	item.Assumptions = slices.Clone(item.Assumptions)
	return item
}

func scopeSummary(p WorkScopePayload) string {
	var parts []string
	names := slices.Sorted(maps.Keys(p.Sections))
	if len(names) > 0 {
		parts = append(parts, strings.Join(names, ", "))
	}
	if n := len(p.Assumptions); n > 0 {
		parts = append(parts, fmt.Sprintf("%d assumption(s)", n))
	}
	if len(p.Drop) > 0 {
		parts = append(parts, "dropped "+strings.Join(p.Drop, ", "))
	}
	return strings.Join(parts, "; ")
}

func (b *Board) textSectionsFor(t WorkType) []string {
	out := slices.Clone(textSections)
	for _, name := range b.procedures[t] {
		if !slices.Contains(out, name) {
			out = append(out, name)
		}
	}
	return out
}

func (b *Board) requiredSections(t WorkType) []string {
	out := slices.Clone(typeSections[t])
	for _, name := range b.procedures[t] {
		if !slices.Contains(out, name) {
			out = append(out, name)
		}
	}
	return out
}

func (b *Board) scopeRequired(item *WorkItem) bool {
	return item.Procedure > 0 && len(b.requiredSections(item.Type)) > 0
}

func (b *Board) scopeMissing(item *WorkItem) []string {
	return b.missingScope(item, false)
}

func (b *Board) submitMissing(item *WorkItem) []string {
	return b.missingScope(item, true)
}

func (b *Board) missingScope(item *WorkItem, bound bool) []string {
	if !b.scopeRequired(item) || b.scopedByFeature(item, bound, 0) {
		return nil
	}
	return b.requiredMissing(item, bound)
}

func (b *Board) requiredMissing(item *WorkItem, bound bool) []string {
	var ask *Ask
	if c := b.clauses[item.ClauseID]; c != nil && c.State != StateRejected {
		ask = b.asks[c.AskID]
	}
	var missing []string
	for _, name := range b.requiredSections(item.Type) {
		if !b.hasSection(item, ask, name, bound) {
			label := sectionName[name]
			if label == "" {
				label = name
			}
			missing = append(missing, label)
		}
	}
	return missing
}

func (b *Board) hasSection(item *WorkItem, ask *Ask, name string, bound bool) bool {
	counts := func(c *Clause) bool { return !bound || c.Source != SourceProposed }
	switch name {
	case SectionPreserve:
		return item.Sections[name] != "" || askHas(ask, func(c *Clause) bool { return c.Kind == ClauseKindPreserve && counts(c) })
	case SectionExamples:
		return item.Sections[name] != "" || askHas(ask, func(c *Clause) bool { return c.Kind == ClauseKindExample && counts(c) })
	case SectionSplittingExample:
		return item.Sections[name] != "" || askHas(ask, func(c *Clause) bool { return c.Kind == ClauseKindExample && len(c.Readings) >= 2 && counts(c) })
	case SectionAssumptions:
		return len(item.Assumptions) > 0
	case SectionKillAssumption:
		return slices.ContainsFunc(item.Assumptions, func(a Assumption) bool { return a.Kill })
	}
	return item.Sections[name] != ""
}

func askHas(ask *Ask, match func(*Clause) bool) bool {
	if ask == nil {
		return false
	}
	return slices.ContainsFunc(ask.Clauses, func(c *Clause) bool {
		return c.State != StateRejected && !clauseFullyCut(c) && match(c)
	})
}

func (b *Board) ScopeMissing(id string) []string {
	b.mu.RLock()
	defer b.mu.RUnlock()
	item := b.workItems[id]
	if item == nil {
		return nil
	}
	return b.scopeMissing(item)
}

func (b *Board) view(item *WorkItem) WorkItem {
	out := item.snapshot()
	out.ScopeMissing = b.scopeMissing(item)
	return out
}

func (b *Board) scopedByFeature(item *WorkItem, bound bool, depth int) bool {
	parent := b.workItems[item.Parent]
	if parent == nil || depth > 16 || !parent.isFeature() {
		return false
	}
	if b.scopeRequired(parent) && len(b.requiredMissing(parent, bound)) == 0 {
		return true
	}
	return b.scopedByFeature(parent, bound, depth+1)
}
