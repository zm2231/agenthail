package ledger

import (
	"regexp"
	"slices"
	"strings"
	"time"
)

type SimilarCase struct {
	ItemID    string   `json:"itemId"`
	Originals []string `json:"originals"`
}

var (
	duplicateReason = regexp.MustCompile(`(?i)^\s*duplicate`)
	itemNumberRef   = regexp.MustCompile(`\bW\d+\b`)
)

// DuplicateCases reads the repeats a ledger recorded: items closed with a
// reason that starts "duplicate" and names other items. When a named item was
// filed after the duplicate, the later of the two is the case, since only it
// could have been shown the other when it was filed.
func DuplicateCases(items []WorkItem) []SimilarCase {
	byID := map[string]WorkItem{}
	for _, item := range items {
		byID[item.ID] = item
	}
	var cases []SimilarCase
	add := func(itemID, original string) {
		for i := range cases {
			if cases[i].ItemID == itemID {
				if !slices.Contains(cases[i].Originals, original) {
					cases[i].Originals = append(cases[i].Originals, original)
				}
				return
			}
		}
		cases = append(cases, SimilarCase{ItemID: itemID, Originals: []string{original}})
	}
	for _, item := range items {
		if item.State != WorkClosed || !duplicateReason.MatchString(item.Reason) {
			continue
		}
		prefix := item.ID[:strings.LastIndex(item.ID, "-W")+1]
		for _, ref := range itemNumberRef.FindAllString(item.Reason, -1) {
			named, ok := byID[prefix+ref]
			if !ok || named.ID == item.ID {
				continue
			}
			if filedBefore(named, item) {
				add(item.ID, named.ID)
			} else {
				add(named.ID, item.ID)
			}
		}
	}
	return cases
}

func filedBefore(a, b WorkItem) bool {
	if at, bt := a.created(), b.created(); !at.Equal(bt) {
		return at.Before(bt)
	}
	return idNumber(a.ID) < idNumber(b.ID)
}

// AsOf is the item as it stood just before at. Its title is rebuilt from
// the timeline; a description or acceptance edited at or after at is left
// out, since the timeline does not keep what it said before. Timestamps are
// whole seconds, so what happened in at's own second counts as after it.
func (item WorkItem) AsOf(at time.Time) WorkItem {
	out := item
	out.Timeline = nil
	out.State = ""
	if len(item.Timeline) > 0 && item.Timeline[0].Kind == "created" {
		out.Text = item.Timeline[0].Text
	}
	for _, e := range item.Timeline {
		if !e.At.Before(at) {
			if e.Kind == "edit" {
				for _, change := range strings.Split(e.Text, "; ") {
					switch change {
					case "description":
						out.Description = ""
					case "acceptance":
						out.Acceptance = ""
					}
				}
			}
			continue
		}
		out.Timeline = append(out.Timeline, e)
		if e.State != "" {
			out.State = e.State
		}
		if e.Kind == "edit" && strings.HasPrefix(e.Text, "text: ") {
			out.Text = editedTitle.ReplaceAllString(strings.TrimPrefix(e.Text, "text: "), "")
		}
	}
	if !out.State.settled() {
		out.Reason = ""
	}
	return out
}

// editedTitle matches the changes an edit lists after a new title.
var editedTitle = regexp.MustCompile(`(; (type \S+|priority \S+|description|acceptance|[+-]\S+|parent \S+|no parent))+$`)

func boardAsOf(items []WorkItem, itemID string) (*Board, WorkItem, bool) {
	i := slices.IndexFunc(items, func(item WorkItem) bool { return item.ID == itemID })
	if i < 0 || len(items[i].Timeline) == 0 {
		return nil, WorkItem{}, false
	}
	query, board := items[i], NewBoard()
	at := query.created()
	for _, item := range items {
		if filedBefore(item, query) {
			then := item.AsOf(at)
			board.workItems[then.ID] = &then
		}
	}
	return board, query.AsOf(at), true
}

func SimilarAsOf(items []WorkItem, itemID string, vectors map[string]float64, limit int) []SimilarItem {
	board, query, ok := boardAsOf(items, itemID)
	if !ok {
		return nil
	}
	return board.Similar(SimilarQuery(query.Text, query.WorkFields), vectors, limit)
}

func VectorPartsAsOf(items []WorkItem, itemID string) []VectorPart {
	board, _, ok := boardAsOf(items, itemID)
	if !ok {
		return nil
	}
	var parts []VectorPart
	board.eachVectorPart(func(p VectorPart) bool {
		parts = append(parts, p)
		return true
	})
	return parts
}
