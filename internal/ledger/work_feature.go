package ledger

import (
	"fmt"
	"slices"
	"sort"
	"strings"
	"time"
)

const (
	flatChildrenNudge = 10
	featuresNamed     = 3
)

func (item *WorkItem) isFeature() bool {
	return item.Type == WorkFeature
}

func (b *Board) featureOf(id string) *WorkItem {
	seen := map[string]bool{}
	for item := b.workItems[id]; item != nil && !seen[item.ID]; item = b.workItems[item.Parent] {
		if item.isFeature() {
			return item
		}
		seen[item.ID] = true
	}
	return nil
}

func (b *Board) openFeatures() []*WorkItem {
	var open []*WorkItem
	for _, item := range b.workItems {
		if item.isFeature() && !item.State.settled() && item.State != WorkParked {
			open = append(open, item)
		}
	}
	sort.Slice(open, func(i, j int) bool { return idNumber(open[i].ID) < idNumber(open[j].ID) })
	return open
}

func (b *Board) addNudge(fields WorkFields) string {
	if fields.Type == WorkFeature {
		return ""
	}
	if fields.Parent == "" {
		open := b.openFeatures()
		if len(open) == 0 {
			return ""
		}
		names := make([]string, 0, featuresNamed)
		for _, feature := range open[:min(len(open), featuresNamed)] {
			names = append(names, fmt.Sprintf("%s (%s)", feature.ID, oneLine(feature.Text)))
		}
		return fmt.Sprintf(". Open features: %s; put it under the one it belongs to with agenthail ledger edit <item> --parent <feature>", strings.Join(names, ", "))
	}
	parent := b.workItems[fields.Parent]
	if parent == nil || parent.isFeature() || len(parent.Children)+1 < flatChildrenNudge {
		return ""
	}
	return fmt.Sprintf(". %s has %d items directly under it; group them into features, each a plain one-line goal: agenthail ledger add \"<goal>\" --type feature --parent %s, then agenthail ledger edit <item>... --parent <feature>", parent.ID, len(parent.Children)+1, parent.ID)
}

// featureApproval is the in-review children an approve of a feature
// approves with it, after checking that the whole feature can be approved,
// so a refusal leaves every child as it was.
func (b *Board) featureApproval(req WorkRequest) ([]string, error) {
	b.mu.RLock()
	defer b.mu.RUnlock()
	req = b.canonicalWorkRefs(req)
	feature := b.workItems[req.ItemID]
	if feature == nil || !feature.isFeature() || feature.State != WorkInReview {
		return nil, nil
	}
	var children, unfinished []string
	asked := feature.ClauseID != ""
	for _, id := range feature.Children {
		child := b.workItems[id]
		switch {
		case child == nil || child.State.settled():
		case child.State == WorkInReview:
			children = append(children, id)
			asked = asked || child.ClauseID != ""
		default:
			unfinished = append(unfinished, fmt.Sprintf("%s %s", child.ID, child.State))
		}
	}
	if len(unfinished) > 0 {
		slices.SortFunc(unfinished, func(x, y string) int { return idNumber(strings.Fields(x)[0]) - idNumber(strings.Fields(y)[0]) })
		return nil, refuse("%s still has work under way: %s; it is approved once each of its items is finished and in review", feature.ID, strings.Join(unfinished, ", "))
	}
	if len(children) == 0 {
		return nil, nil
	}
	slices.SortFunc(children, func(x, y string) int { return idNumber(x) - idNumber(y) })
	whole := append(slices.Clone(children), feature.ID)
	for _, id := range whole {
		one := req
		one.ItemID, one.batch = id, whole
		if _, err := b.reviewer(one, b.workItems[id]); err != nil {
			return nil, err
		}
	}
	if asked && req.UtteranceID == "" {
		evidence := feature
		if covering := b.workItems[req.feature]; covering != nil {
			evidence = covering
		}
		if err := approvableForThePerson(req, evidence); err != nil {
			return nil, err
		}
	}
	return children, nil
}

func (s *Store) workFeature(req WorkRequest, children []string, now time.Time) (WorkResult, error) {
	whole := append(slices.Clone(children), req.ItemID)
	var (
		result    WorkResult
		readbacks []string
	)
	for _, id := range whole {
		one := req
		one.ItemID, one.ItemIDs = id, nil
		if id != req.ItemID {
			one.feature = req.ItemID
		}
		if req.UtteranceID != "" {
			one.batch = whole
		}
		done, err := s.Work(one, now)
		if err != nil {
			if len(readbacks) == 0 {
				return WorkResult{}, err
			}
			return WorkResult{}, refuse("%s; then %s: %s", strings.Join(readbacks, "; "), id, err)
		}
		result.Item = done.Item
		result.Items = append(result.Items, done.Item)
		readbacks = append(readbacks, strings.TrimPrefix(done.Readback, "intent ledger: "))
	}
	result.Readback = "intent ledger: " + strings.Join(readbacks, "; ")
	return result, nil
}
