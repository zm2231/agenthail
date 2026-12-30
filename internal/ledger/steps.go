package ledger

import (
	"slices"
	"strings"
	"unicode/utf8"
)

// Step is how a project shows a phase of its work. Work is on the last step at
// or before its phase that has no tag, or a tag among the work's labels.
type Step struct {
	ID    string `json:"id"`
	Label string `json:"label"`
	Phase Phase  `json:"phase"`
	Tag   string `json:"tag,omitempty"`
}

const maxSteps = 12

// Steps are the ledger's own: one for each phase, under the project's names.
func (b *Board) Steps() []Step {
	labels := b.PhaseLabels()
	steps := make([]Step, 0, len(Phases))
	for _, phase := range Phases {
		steps = append(steps, Step{ID: string(phase), Label: labels[phase], Phase: phase})
	}
	return steps
}

func validSteps(steps []Step) bool {
	if len(steps) == 0 || len(steps) > maxSteps {
		return false
	}
	at := 0
	for _, step := range steps {
		phase := slices.Index(Phases, step.Phase)
		if step.ID == "" || strings.TrimSpace(step.Label) == "" || utf8.RuneCountInString(step.Label) > maxPhaseLabel || phase < at {
			return false
		}
		at = phase
	}
	return true
}

// SetSteps takes the steps plugins give projects, by project key; a project
// left out has its ledger's own. Whoever follows a project whose steps moved
// hears of it as of any change to its ledger.
func (s *Store) SetSteps(steps map[string][]Step) {
	next := map[string][]Step{}
	for key, own := range steps {
		if validSteps(own) {
			next[key] = slices.Clone(own)
		}
	}
	var before map[string][]Step
	if held := s.steps.Swap(&next); held != nil {
		before = *held
	}
	for key := range before {
		if _, still := next[key]; !still {
			s.notify(key)
		}
	}
	for key, own := range next {
		if !slices.Equal(before[key], own) {
			s.notify(key)
		}
	}
}

// PluginSteps are the steps plugins gave a project, or nil.
func (s *Store) PluginSteps(projectKey string) []Step {
	if held := s.steps.Load(); held != nil {
		return (*held)[projectKey]
	}
	return nil
}
