package ledger

import (
	"fmt"
	"slices"
	"sort"
	"strings"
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

func featureGoal(text string) error {
	if strings.ContainsAny(text, "\r\n") {
		return refuse("a feature is a plain one-line goal; put the rest in its description")
	}
	return nil
}

func (b *Board) underFeature(feature *WorkItem) (inReview, unfinished []string) {
	var walk func(*WorkItem)
	walk = func(parent *WorkItem) {
		for _, id := range parent.Children {
			child := b.workItems[id]
			switch {
			case child == nil || child.State.settled() || slices.Contains(inReview, id):
			case child.State == WorkInReview:
				inReview = append(inReview, id)
				if child.isFeature() {
					walk(child)
				}
			default:
				unfinished = append(unfinished, child.ID)
			}
		}
	}
	walk(feature)
	return inReview, unfinished
}

func (b *Board) featureCovers(req WorkRequest, feature *WorkItem) ([]string, error) {
	covers, unfinished := b.underFeature(feature)
	byNumber := func(x, y string) int { return idNumber(x) - idNumber(y) }
	if len(unfinished) > 0 {
		slices.SortFunc(unfinished, byNumber)
		names := make([]string, len(unfinished))
		for i, id := range unfinished {
			names[i] = fmt.Sprintf("%s %s", id, b.workItems[id].State)
		}
		return nil, refuse("%s still has work under way: %s; it is approved once each of its items is finished and in review", feature.ID, strings.Join(names, ", "))
	}
	slices.SortFunc(covers, byNumber)
	for _, id := range covers {
		one := req
		one.ItemID, one.batch = id, append(slices.Clone(req.batch), append(slices.Clone(covers), feature.ID)...)
		if _, err := b.reviewer(one, b.workItems[id]); err != nil {
			return nil, err
		}
	}
	return covers, nil
}

func (b *Board) InReviewUnder(id string) []string {
	b.mu.RLock()
	defer b.mu.RUnlock()
	feature := b.workItems[id]
	if feature == nil || !feature.isFeature() {
		return nil
	}
	inReview, _ := b.underFeature(feature)
	return inReview
}

func (b *Board) withCovered(ids []string) []string {
	b.mu.RLock()
	defer b.mu.RUnlock()
	batch := slices.Clone(ids)
	for _, id := range ids {
		if feature := b.workItems[id]; feature != nil && feature.isFeature() && feature.State == WorkInReview {
			inReview, _ := b.underFeature(feature)
			batch = append(batch, inReview...)
		}
	}
	return batch
}

func (b *Board) coversAsked(covers []string) bool {
	return slices.ContainsFunc(covers, func(id string) bool { return b.workItems[id].ClauseID != "" })
}
