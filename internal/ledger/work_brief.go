package ledger

import (
	"encoding/json"
	"fmt"
	"regexp"
	"slices"
	"strings"
	"time"
	"unicode/utf8"
)

const maxBriefRunes = 600

type Brief struct {
	Changed string    `json:"changed"`
	See     string    `json:"see"`
	Checked string    `json:"checked"`
	By      string    `json:"by,omitempty"`
	At      time.Time `json:"at,omitzero"`
}

type WorkBriefPayload struct {
	ItemID string `json:"itemId"`
	Brief  Brief  `json:"brief"`
	Actor  string `json:"actor"`
}

var briefStates = []WorkState{WorkInProgress, WorkBlocked, WorkInReview}

func (b Brief) normalized() (Brief, error) {
	out := Brief{Changed: strings.TrimSpace(b.Changed), See: strings.TrimSpace(b.See), Checked: strings.TrimSpace(b.Checked)}
	for _, field := range []struct{ name, text string }{{"changed", out.Changed}, {"see", out.See}, {"checked", out.Checked}} {
		switch {
		case field.text == "":
			return Brief{}, refuse("a brief needs changed (what changed for the person), see (how they see it themselves) and checked (what was checked live, and how); %s is empty", field.name)
		case utf8.RuneCountInString(field.text) > maxBriefRunes:
			return Brief{}, refuse("each part of a brief is at most %d characters; %s is longer", maxBriefRunes, field.name)
		}
	}
	return out, nil
}

var (
	briefCommit = regexp.MustCompile(`\b[0-9a-f]{7,40}\b`)
	briefItemID = regexp.MustCompile(`\b(?:[a-z0-9]+-)?W[0-9]+\b`)
)

// briefWarning names what in a brief the person cannot use. It never refuses: a word that looks like an id can be real prose.
func briefWarning(b Brief) string {
	text := strings.Join([]string{b.Changed, b.See, b.Checked}, "\n")
	var found []string
	for _, hash := range briefCommit.FindAllString(text, -1) {
		if strings.ContainsAny(hash, "0123456789") && strings.ContainsAny(hash, "abcdef") {
			found = append(found, hash)
		}
	}
	found = append(found, briefItemID.FindAllString(text, -1)...)
	if len(found) == 0 {
		return ""
	}
	slices.Sort(found)
	return fmt.Sprintf(" Warning: the brief names %s; the person reads it without the ledger or the repository open, so say what changed for them instead.", strings.Join(slices.Compact(found), ", "))
}

func (b *Board) planBrief(req WorkRequest) (EventType, any, string, error) {
	item := b.workItems[req.ItemID]
	if item == nil {
		return "", nil, "", refuse("%q is not a work item in %s", req.ItemID, req.ProjectKey)
	}
	if !slices.Contains(briefStates, item.State) {
		return "", nil, "", refuse("%s is %s; a brief is written while it is %s", item.ID, item.State, joinStates(briefStates))
	}
	if item.Assignee != req.SessionID && !(req.AsLead && item.State == WorkInReview) {
		return "", nil, "", refuse("%s is held by %s; its holder writes the brief, or the project's lead with asLead once it is in review", item.ID, item.Assignee)
	}
	if req.Brief == nil {
		return "", nil, "", refuse("brief needs changed, see and checked")
	}
	brief, err := req.Brief.normalized()
	if err != nil {
		return "", nil, "", err
	}
	return EventWorkBrief, WorkBriefPayload{ItemID: item.ID, Brief: brief, Actor: req.SessionID}, fmt.Sprintf("brief on %s%s", item.ID, briefWarning(brief)), nil
}

func (b *Board) applyWorkBrief(event Event) error {
	var p WorkBriefPayload
	if err := json.Unmarshal(event.Payload, &p); err != nil {
		return err
	}
	item := b.workItems[p.ItemID]
	if item == nil || !slices.Contains(briefStates, item.State) {
		return nil
	}
	brief := p.Brief
	brief.By, brief.At = p.Actor, event.CreatedAt
	item.Brief = &brief
	item.Timeline = append(item.Timeline, WorkEntry{At: event.CreatedAt, Actor: p.Actor, Kind: "brief", Text: brief.Changed})
	return nil
}
