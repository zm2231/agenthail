package prwatch

import (
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/registry"
)

func TestAPullRequestWakeOpensWithItsNewsAndKeepsTheLinkAndHeadForTheAgent(t *testing.T) {
	pr := registry.SessionPR{Number: 42, Title: "Fix the login", URL: "https://github.com/acme/app/pull/42", HeadSHA: "aaaaaaa1111"}
	for owner, want := range map[string]string{
		"":         "[agenthail] Pull request #42 (Fix the login): checks failed: test.",
		"@builder": "[agenthail] @builder's pull request #42 (Fix the login): checks failed: test.",
	} {
		message := prWakeMessage(owner, pr, []string{"checks failed: test"})
		news, rest, _ := strings.Cut(message, "\n")
		reported := ""
		if owner != "" {
			reported = "\n" + owner + " already reported, so this comes to you."
		}
		if news != want || rest != pr.URL+reported+"\nHead: aaaaaaa" {
			t.Fatalf("owner %q: wake = %q", owner, message)
		}
	}
	stopped := prWakeMessage("", pr, []string{"someone commented", "that is 10 comment-only wakes in a row, so " + commentWatchStopped})
	if news, _, _ := strings.Cut(stopped, "\n"); strings.Contains(news, "agenthail_pr") || !strings.HasSuffix(stopped, "\nagenthail_pr watch turns it back on.") {
		t.Fatalf("a stopped watch reads %q", stopped)
	}
}
