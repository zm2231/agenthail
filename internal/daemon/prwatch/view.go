package prwatch

import (
	"time"

	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/registry"
)

// View is a linked pull request as a session row shows it.
type View struct {
	Repo      string `json:"repo"`
	Number    int    `json:"number"`
	URL       string `json:"url"`
	Source    string `json:"source"`
	Watch     bool   `json:"watch"`
	Title     string `json:"title,omitempty"`
	State     string `json:"state,omitempty"`
	HeadSHA   string `json:"headSha,omitempty"`
	Mergeable string `json:"mergeable,omitempty"`
	Review    string `json:"review,omitempty"`
	Checks    string `json:"checks,omitempty"`
	Problem   string `json:"problem,omitempty"`
	// LastReadAt is when a read last changed this copy of the pull request,
	// or first read it since its watch last turned on. A read that finds nothing new leaves it, so it moves
	// only when the row does. A watched open copy is read on each watch or link
	// call, and every watched copy on every sweep unless Problem says why
	// not, so of two sessions' copies of one pull request a watched one holds
	// what GitHub has now; between two watched or two unwatched copies, the
	// later one does. An unwatched copy can be changed later than a watched one
	// whose reads since found nothing new.
	LastReadAt time.Time `json:"lastReadAt,omitzero"`
	// Item is the work item the pull request is logged to and ItemLedger the
	// key of the ledger it is on; ItemFrom says whether the link named it or
	// it was the session's only item in progress.
	Item       string `json:"item,omitempty"`
	ItemLedger string `json:"itemLedger,omitempty"`
	ItemFrom   string `json:"itemFrom,omitempty"`
}

func (w *Watcher) Views(prs []registry.SessionPR) []View {
	views := make([]View, 0, len(prs))
	for _, pr := range prs {
		views = append(views, View{Repo: pr.Repo, Number: pr.Number, URL: pr.URL, Source: pr.Source, Watch: pr.Watch, Title: pr.Title, State: pr.State, HeadSHA: pr.HeadSHA,
			Mergeable: pr.Mergeable, Review: pr.Review, Checks: pr.Checks, Problem: w.Problem(pr), LastReadAt: pr.ReadChangedAt, Item: pr.ItemID, ItemLedger: pr.ItemLedger, ItemFrom: pr.ItemFrom})
	}
	return views
}

// Problem is why a watched pull request is not being read: its GitHub host
// refuses or rate limits reads, or GitHub stopped returning it.
func (w *Watcher) Problem(pr registry.SessionPR) string {
	if !pr.Watch {
		return ""
	}
	if repo, ok := github.ParseRepo(pr.Repo); ok {
		if problem := w.state.problem(repo.Host); problem != "" {
			return problem
		}
	}
	if pr.ReadFailures >= registry.PRReadFailureLimit {
		return "GitHub has not returned this pull request on the last few reads"
	}
	return ""
}
