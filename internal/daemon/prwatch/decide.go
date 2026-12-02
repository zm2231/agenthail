package prwatch

import (
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/registry"
)

const (
	CommentWakeLimit = 10
	prWakeNameLimit  = 5
	prWakeTitleLimit = 80
	prWakeLimit      = 600

	commentWatchStopped = "the watch stopped"
)

type prVerdict struct {
	row     registry.SessionPR
	reasons []string
	merged  bool
}

func decidePR(row registry.SessionPR, status github.Status, viewer string) prVerdict {
	next := row
	next.Title, next.State, next.Mergeable, next.Review, next.Checks = status.Title, status.State, status.Mergeable, status.Review, checkSummary(status.Checks)
	if status.HeadSHA != row.HeadSHA {
		next.FailedChecks = nil
	}
	next.HeadSHA = status.HeadSHA
	next.RemarksThrough, next.RemarkIDs = remarksThrough(row, status.Remarks)
	switch status.State {
	case "merged":
		next.Watch = false
		return prVerdict{row: next, merged: true}
	case "closed":
		next.Watch = false
		if row.State == "closed" {
			return prVerdict{row: next}
		}
		next.Wakes++
		return prVerdict{row: next, reasons: []string{"it was closed without merging, so the watch stopped"}}
	}
	var reasons []string
	var failed, optional []string
	considered := map[string]bool{}
	anyRequired := slices.ContainsFunc(status.Checks, func(c github.Check) bool { return c.Required })
	for _, check := range status.Checks {
		if check.State == github.CheckFailed {
			considered[check.Name] = considered[check.Name] || !anyRequired || check.Required
		}
	}
	for _, check := range status.Checks {
		name := check.Name
		if check.State != github.CheckFailed || slices.Contains(failed, name) || slices.Contains(optional, name) {
			continue
		}
		if considered[name] {
			if !slices.Contains(next.FailedChecks, failureKey(name, true)) {
				failed = append(failed, name)
			}
		} else if !slices.Contains(next.FailedChecks, failureKey(name, false)) && (reservedFailureName(name) || !slices.Contains(next.FailedChecks, name)) {
			optional = append(optional, name)
		}
	}
	next.FailedChecks = slices.Clone(next.FailedChecks)
	for _, name := range failed {
		next.FailedChecks = append(next.FailedChecks, failureKey(name, true))
	}
	for _, name := range optional {
		next.FailedChecks = append(next.FailedChecks, failureKey(name, false))
	}
	if len(failed) > 0 {
		reasons = append(reasons, fmt.Sprintf("checks failed: %s", nameList(failed)))
	}
	if checksPassed(status.Checks) && row.PassedHead != status.HeadSHA {
		next.PassedHead = status.HeadSHA
		reasons = append(reasons, "all required checks passed")
	}
	if len(optional) > 0 {
		reasons = append(reasons, optionalFailed(optional))
	}
	if status.Mergeable == "conflicting" && row.ConflictHead != status.HeadSHA {
		next.ConflictHead = status.HeadSHA
		reasons = append(reasons, "it conflicts with its base branch")
	}
	commentOnly := len(reasons) == 0
	if remarks := freshRemarks(row, status.Remarks, viewer); len(remarks) > 0 {
		reasons = append(reasons, remarkLine(remarks))
	}
	if len(reasons) == 0 {
		return prVerdict{row: next}
	}
	next.Wakes++
	if !commentOnly {
		next.CommentWakes = 0
		return prVerdict{row: next, reasons: reasons}
	}
	next.CommentWakes++
	if next.CommentWakes >= CommentWakeLimit {
		next.Watch = false
		reasons = append(reasons, fmt.Sprintf("that is %d comment-only wakes in a row, so %s", CommentWakeLimit, commentWatchStopped))
	}
	return prVerdict{row: next, reasons: reasons}
}

const ChecksOptionalFailing = "optional_failing"

func consideredChecks(checks []github.Check) []github.Check {
	if required := slices.DeleteFunc(slices.Clone(checks), func(c github.Check) bool { return !c.Required }); len(required) > 0 {
		return required
	}
	return checks
}

func checksPassed(checks []github.Check) bool {
	considered := consideredChecks(checks)
	return len(considered) > 0 && !slices.ContainsFunc(considered, func(c github.Check) bool { return c.State != github.CheckPassed })
}

func checkSummary(checks []github.Check) string {
	failed := func(c github.Check) bool { return c.State == github.CheckFailed }
	switch {
	case len(checks) == 0:
		return ""
	case slices.ContainsFunc(consideredChecks(checks), failed):
		return "failing"
	case slices.ContainsFunc(checks, func(c github.Check) bool { return c.State == github.CheckPending }):
		return "pending"
	case slices.ContainsFunc(checks, failed):
		return ChecksOptionalFailing
	}
	return "passing"
}

func freshRemarks(row registry.SessionPR, remarks []github.Remark, viewer string) []github.Remark {
	if row.LastReadAt.IsZero() {
		return nil
	}
	var fresh []github.Remark
	for _, remark := range remarks {
		if remark.Author == viewer {
			continue
		}
		if remark.At.After(row.RemarksThrough) || remark.At.Equal(row.RemarksThrough) && !slices.Contains(row.RemarkIDs, remark.ID) {
			fresh = append(fresh, remark)
		}
	}
	return fresh
}

func remarksThrough(row registry.SessionPR, remarks []github.Remark) (through time.Time, ids []string) {
	through, ids = row.RemarksThrough, row.RemarkIDs
	for _, remark := range remarks {
		switch {
		case remark.At.After(through):
			through, ids = remark.At, []string{remark.ID}
		case remark.At.Equal(through) && !slices.Contains(ids, remark.ID):
			ids = append(slices.Clone(ids), remark.ID)
		}
	}
	return through, ids
}

func remarkLine(remarks []github.Remark) string {
	var parts []string
	for _, remark := range remarks {
		author := remark.Author
		if author == "" {
			author = "someone"
		}
		switch {
		case remark.Kind == github.RemarkReview && remark.State == "approved":
			parts = append(parts, author+" approved")
		case remark.Kind == github.RemarkReview && remark.State == "changes_requested":
			parts = append(parts, author+" requested changes")
		case remark.Kind == github.RemarkReview:
			parts = append(parts, author+" reviewed")
		default:
			parts = append(parts, author+" commented")
		}
	}
	return nameList(parts)
}

const (
	optionalFailurePrefix = "optional: "
	requiredFailurePrefix = "required: "
)

// Optional failures are stored apart so a required failure of the same name still wakes.
func failureKey(name string, considered bool) string {
	switch {
	case !considered:
		return optionalFailurePrefix + name
	case reservedFailureName(name):
		return requiredFailurePrefix + name
	}
	return name
}

func reservedFailureName(name string) bool {
	return strings.HasPrefix(name, optionalFailurePrefix) || strings.HasPrefix(name, requiredFailurePrefix)
}

func optionalFailed(names []string) string {
	if len(names) == 1 {
		return "an optional check failed: " + names[0]
	}
	return "optional checks failed: " + nameList(names)
}

func nameList(names []string) string {
	if len(names) <= prWakeNameLimit {
		return strings.Join(names, ", ")
	}
	return fmt.Sprintf("%s and %d more", strings.Join(names[:prWakeNameLimit], ", "), len(names)-prWakeNameLimit)
}

func shortSHA(sha string) string {
	if len(sha) > 7 {
		return sha[:7]
	}
	return sha
}

func prWakeMessage(owner string, pr registry.SessionPR, reasons []string) string {
	title := pr.Title
	if len(title) > prWakeTitleLimit {
		title = strings.ToValidUTF8(title[:prWakeTitleLimit], "") + "..."
	}
	subject := "Pull request"
	if owner != "" {
		subject = owner + "'s pull request"
	}
	news := fmt.Sprintf("[agenthail] %s #%d (%s): %s.", subject, pr.Number, title, strings.Join(reasons, "; "))
	if len(news) > prWakeLimit {
		news = strings.ToValidUTF8(news[:prWakeLimit-3], "") + "..."
	}
	message := news + "\n" + pr.URL
	if owner != "" {
		message += "\n" + owner + " already reported, so this comes to you."
	}
	if pr.HeadSHA != "" {
		message += "\nHead: " + shortSHA(pr.HeadSHA)
	}
	if slices.ContainsFunc(reasons, func(reason string) bool { return strings.HasSuffix(reason, commentWatchStopped) }) {
		message += "\nagenthail_pr watch turns it back on."
	}
	return message
}
