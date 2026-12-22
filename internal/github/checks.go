package github

import (
	"slices"
	"time"
)

const (
	CheckPending = "pending"
	CheckPassed  = "passed"
	CheckFailed  = "failed"

	// UnlistedRequired stands for the required checks when GitHub does not list them.
	UnlistedRequired = "required checks"

	// cancelGrace is how long after a cancelled workflow run ends its checks
	// stay pending: a rerun starts only once the run it replaces has ended.
	cancelGrace = time.Minute
)

// Check is one check on a pull request's head. A required check that has not
// reported yet, and a workflow run that may still add checks, are pending ones.
type Check struct {
	Name     string
	Required bool
	State    string
}

type contextsNode struct {
	TotalCount int           `json:"totalCount"`
	Nodes      []contextNode `json:"nodes"`
}

type contextNode struct {
	Typename    string     `json:"__typename"`
	Name        string     `json:"name"`
	Status      string     `json:"status"`
	Conclusion  string     `json:"conclusion"`
	Context     string     `json:"context"`
	State       string     `json:"state"`
	StartedAt   time.Time  `json:"startedAt"`
	CompletedAt time.Time  `json:"completedAt"`
	CreatedAt   time.Time  `json:"createdAt"`
	DatabaseID  int64      `json:"databaseId"`
	CheckSuite  *suiteNode `json:"checkSuite"`
	IsRequired  bool       `json:"isRequired"`
}

type suiteNode struct {
	DatabaseID int64     `json:"databaseId"`
	Status     string    `json:"status"`
	UpdatedAt  time.Time `json:"updatedAt"`
	App        *struct {
		Slug string `json:"slug"`
	} `json:"app"`
	WorkflowRun *struct {
		Workflow struct {
			DatabaseID int64  `json:"databaseId"`
			Name       string `json:"name"`
		} `json:"workflow"`
	} `json:"workflowRun"`
}

type baseNode struct {
	// RefUpdateRule is classic branch protection as anyone who can read the
	// repository sees it. Rules holds the rulesets, which it leaves out.
	RefUpdateRule *struct {
		RequiredStatusCheckContexts []string `json:"requiredStatusCheckContexts"`
	} `json:"refUpdateRule"`
	Rules *struct {
		Nodes []struct {
			Type       string `json:"type"`
			Parameters *struct {
				RequiredStatusChecks []struct {
					Context string `json:"context"`
				} `json:"requiredStatusChecks"`
			} `json:"parameters"`
		} `json:"nodes"`
	} `json:"rules"`
}

type workflowRun struct {
	id       int64
	workflow int64
	name     string
	ended    bool
	endedAt  time.Time
	// startedAt is zero while every check is queued.
	startedAt   time.Time
	cancelledAt time.Time
	pending     bool
}

func (c contextsNode) truncated() bool { return c.TotalCount > len(c.Nodes) }

func (c contextsNode) workflowRuns() []*workflowRun {
	var runs []*workflowRun
	for _, context := range c.Nodes {
		suite := context.CheckSuite
		if suite == nil || suite.WorkflowRun == nil {
			continue
		}
		run := runOf(runs, suite)
		if run == nil {
			run = &workflowRun{id: suite.DatabaseID, workflow: suite.WorkflowRun.Workflow.DatabaseID, name: suite.WorkflowRun.Workflow.Name, ended: suite.Status == "COMPLETED", endedAt: suite.UpdatedAt}
			runs = append(runs, run)
		}
		if at := context.StartedAt; !at.IsZero() && (run.startedAt.IsZero() || at.Before(run.startedAt)) {
			run.startedAt = at
		}
		if at := context.CompletedAt; context.Conclusion == "CANCELLED" && (run.cancelledAt.IsZero() || at.Before(run.cancelledAt)) {
			run.cancelledAt = at
		}
	}
	return runs
}

func runOf(runs []*workflowRun, suite *suiteNode) *workflowRun {
	if suite == nil || suite.WorkflowRun == nil {
		return nil
	}
	if i := slices.IndexFunc(runs, func(run *workflowRun) bool { return run.id == suite.DatabaseID }); i >= 0 {
		return runs[i]
	}
	return nil
}

func (r *workflowRun) replaced(check contextNode, runs []*workflowRun) bool {
	return !check.StartedAt.IsZero() && slices.ContainsFunc(runs, func(other *workflowRun) bool {
		return other.id != r.id && other.workflow == r.workflow && (other.startedAt.IsZero() || other.startedAt.After(check.StartedAt))
	})
}

// undone is whether the check failed only because its run was cancelled: it
// was cancelled itself, or started after a job it may need had been.
func (r *workflowRun) undone(check contextNode) bool {
	return check.Conclusion == "CANCELLED" || !r.cancelledAt.IsZero() && !check.StartedAt.Before(r.cancelledAt)
}

func (c contextsNode) checks(now time.Time) []Check {
	type report struct {
		at    time.Time
		id    int64
		index int
	}
	type producer struct {
		kind, app, name string
		workflow        int64
	}
	var checks []Check
	latest := map[producer]report{}
	runs := c.workflowRuns()
	for _, context := range c.Nodes {
		check := Check{Name: context.Name, Required: context.IsRequired, State: checkRunState(context.Status, context.Conclusion)}
		this := report{at: context.StartedAt, id: context.DatabaseID, index: len(checks)}
		if context.Typename == "StatusContext" {
			check.Name, check.State, this.at = context.Context, statusContextState(context.State), context.CreatedAt
		}
		if run := runOf(runs, context.CheckSuite); run != nil {
			if check.State == CheckFailed {
				if run.replaced(context, runs) {
					continue
				}
				if run.undone(context) && (!run.ended || now.Sub(run.endedAt) < cancelGrace) {
					check.State = CheckPending
				}
			}
			run.pending = run.pending || check.State == CheckPending
		}
		key := producer{kind: context.Typename, name: check.Name}
		if suite := context.CheckSuite; suite != nil {
			if suite.App != nil {
				key.app = suite.App.Slug
			}
			if suite.WorkflowRun != nil {
				key.workflow = suite.WorkflowRun.Workflow.DatabaseID
			}
		}
		seen, found := latest[key]
		if !found {
			latest[key] = this
			checks = append(checks, check)
			continue
		}
		if newerRun(this.at, this.id, seen.at, seen.id) {
			this.index = seen.index
			latest[key] = this
			checks[seen.index] = check
		}
	}
	for _, run := range runs {
		if !run.ended && !run.pending {
			checks = append(checks, Check{Name: run.name, State: CheckPending})
		}
	}
	return checks
}

// awaited is the checks the base branch requires that none of reported is.
// GitHub's merge state decides only when the required checks can't be listed,
// because it also holds back a pull request that lacks a review.
func (n watchNode) awaited(reported []Check, truncated bool) []Check {
	required, listed := n.BaseRef.requiredChecks()
	if !listed || truncated {
		switch n.MergeStateStatus {
		case "CLEAN", "HAS_HOOKS", "UNSTABLE":
			return nil
		}
		return []Check{{Name: UnlistedRequired, Required: true, State: CheckPending}}
	}
	var missing []Check
	for _, name := range required {
		if !slices.ContainsFunc(reported, func(c Check) bool { return c.Required && c.Name == name }) {
			missing = append(missing, Check{Name: name, Required: true, State: CheckPending})
		}
	}
	return missing
}

// requiredChecks is false when the branch's rules could not be read or require
// a workflow, whose checks the rule does not name.
func (b *baseNode) requiredChecks() ([]string, bool) {
	if b == nil || b.Rules == nil {
		return nil, false
	}
	var names []string
	if b.RefUpdateRule != nil {
		names = append(names, b.RefUpdateRule.RequiredStatusCheckContexts...)
	}
	for _, rule := range b.Rules.Nodes {
		if rule.Type == "WORKFLOWS" {
			return nil, false
		}
		if rule.Parameters != nil {
			for _, check := range rule.Parameters.RequiredStatusChecks {
				names = append(names, check.Context)
			}
		}
	}
	slices.Sort(names)
	return slices.Compact(names), true
}

// A queued rerun has no startedAt yet and is still the newest run.
func newerRun(at time.Time, id int64, thanAt time.Time, thanID int64) bool {
	switch {
	case at.IsZero() != thanAt.IsZero():
		return at.IsZero()
	case !at.Equal(thanAt):
		return at.After(thanAt)
	}
	return id > thanID
}

func checkRunState(status, conclusion string) string {
	if status != "COMPLETED" {
		return CheckPending
	}
	switch conclusion {
	case "SUCCESS", "NEUTRAL", "SKIPPED":
		return CheckPassed
	}
	return CheckFailed
}

func statusContextState(state string) string {
	switch state {
	case "SUCCESS":
		return CheckPassed
	case "FAILURE", "ERROR":
		return CheckFailed
	}
	return CheckPending
}
