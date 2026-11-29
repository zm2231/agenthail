package ledger

import (
	"slices"
	"strings"
	"time"
)

const maxBatchItems = 50

// workBatch approves, or moves under a parent, each named item in turn, holding the board so no other write lands between them. With the person's words, the list is recorded with the first approval, so the same words approve the rest on a retry and nothing outside the list.
func (s *Store) workBatch(req WorkRequest, now time.Time) (WorkResult, error) {
	switch {
	case req.Action == WorkEdit && !req.Change.onlyParent():
		return WorkResult{}, refuse("an edit of several items only moves them under a parent (--parent or --no-parent); change other fields one item at a time")
	case req.Action != WorkApprove && req.Action != WorkEdit:
		return WorkResult{}, refuse("itemIds lists items only for approve, and for an edit that moves them under a parent; %s takes one itemId", req.Action)
	case req.ItemID != "":
		return WorkResult{}, refuse("give itemId or itemIds, not both")
	}
	board, release, err := s.lockBoard(req.ProjectKey)
	if err != nil {
		return WorkResult{}, err
	}
	defer release()
	ids := make([]string, 0, len(req.ItemIDs))
	for _, id := range req.ItemIDs {
		id = strings.TrimSpace(id)
		if item, ok := board.WorkItem(id); ok {
			id = item.ID
		}
		if id != "" && !slices.Contains(ids, id) {
			ids = append(ids, id)
		}
	}
	switch {
	case len(ids) == 0:
		return WorkResult{}, refuse("itemIds names no item")
	case len(ids) > maxBatchItems:
		return WorkResult{}, refuse("one %s takes at most %d items", req.Action, maxBatchItems)
	}
	if err := board.MovedSince(req.Action, req.Submits, ids); err != nil {
		return WorkResult{}, err
	}
	batch := ids
	if req.Action == WorkApprove {
		batch = board.withCovered(ids)
	}
	var (
		result    WorkResult
		readbacks []string
		covered   []string
	)
	for _, id := range ids {
		if slices.Contains(covered, id) {
			continue
		}
		one := req
		one.ItemIDs, one.ItemID = nil, id
		if req.Action == WorkApprove {
			one.batch = batch
		}
		done, err := s.workLocked(board, one, now)
		if err != nil {
			if len(readbacks) == 0 {
				return WorkResult{}, err
			}
			return WorkResult{}, refuse("%s; then %s: %s", strings.Join(readbacks, "; "), id, err)
		}
		result.Item = done.Item
		if len(done.Items) == 0 {
			done.Items = []WorkItem{done.Item}
		}
		for _, item := range done.Items {
			result.Items, covered = append(result.Items, item), append(covered, item.ID)
		}
		readbacks = append(readbacks, strings.TrimPrefix(done.Readback, "intent ledger: "))
	}
	result.Readback = "intent ledger: " + strings.Join(readbacks, "; ")
	return result, nil
}
