package ledger

import "strings"

// submitCount is how many times the item went into review: a state entry into
// in_review from any other state. An import repeats the state it carried over,
// which is not a new submit.
func submitCount(timeline []WorkEntry) int {
	var (
		state WorkState
		count int
	)
	for _, e := range timeline {
		if e.State == "" || e.Kind != "created" && e.Kind != "state" && e.Kind != "imported" {
			continue
		}
		if e.State == WorkInReview && state != WorkInReview {
			count++
		}
		state = e.State
	}
	return count
}

// MovedSince refuses nothing when submits is empty, so a client that names no
// submit decides whatever is in review.
func (b *Board) MovedSince(action WorkAction, submits map[string]int, ids []string) error {
	b.mu.RLock()
	defer b.mu.RUnlock()
	return b.movedSince(action, b.canonicalSubmits(submits), ids)
}

func (b *Board) movedSince(action WorkAction, submits map[string]int, ids []string) error {
	if len(submits) == 0 {
		return nil
	}
	for _, id := range ids {
		item := b.workItem(id)
		if item == nil {
			continue
		}
		if _, named := submits[item.ID]; !named {
			return refuse("submits names no submit for %s; name the submit you read for every item you decide", item.ID)
		}
		if err := item.movedSince(submits[item.ID]); err != nil {
			return err
		}
		if action != WorkApprove || !item.isFeature() || item.State != WorkInReview {
			continue
		}
		under, _ := b.underFeature(item)
		for _, child := range under {
			read, named := submits[child]
			if !named {
				return refuse("%s went into review under %s after the submits you read; read it before you decide", child, item.ID)
			}
			if err := b.workItems[child].movedSince(read); err != nil {
				return err
			}
		}
	}
	return nil
}

func (item *WorkItem) movedSince(read int) error {
	if read < 1 || read > item.Submit {
		return refuse("%s has no submit %d; it is on submit %d", item.ID, read, item.Submit)
	}
	if item.State == WorkInReview && item.Submit == read {
		return nil
	}
	switch {
	case item.State == WorkInReview:
		return refuse("%s was sent back and submitted again since submit %d, the one you read; it is on submit %d now: read it before you decide", item.ID, read, item.Submit)
	case item.Submit == read && item.State == WorkDone:
		return refuse("%s was approved after submit %d, the one you read", item.ID, read)
	case item.Submit == read && item.State == WorkInProgress:
		return refuse("%s was sent back after submit %d, the one you read; it is in progress again", item.ID, read)
	}
	return refuse("%s moved on since submit %d, the one you read: it is %s now, on submit %d", item.ID, read, item.State, item.Submit)
}

func (b *Board) canonicalSubmits(submits map[string]int) map[string]int {
	if len(submits) == 0 {
		return nil
	}
	out := make(map[string]int, len(submits))
	for id, n := range submits {
		id = strings.TrimSpace(id)
		if item := b.workItem(id); item != nil {
			id = item.ID
		}
		out[id] = n
	}
	return out
}
