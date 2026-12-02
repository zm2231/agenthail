//go:build judge_live

package daemon

import (
	"context"
	"os"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/systemone"
)

// TestLiveJudgeTellsAQuestionFromAQuote asks a running turn judge about replies agents ended turns with, and checks
// which would get the notice that no one was asked. Run it against the configured endpoint:
//
//	AGENTHAIL_JUDGE_LIVE_URL=http://host:8100 AGENTHAIL_JUDGE_LIVE_MODEL=d1-3b go test -tags judge_live ./internal/daemon -run TestLiveJudge -v
func TestLiveJudgeTellsAQuestionFromAQuote(t *testing.T) {
	url, model := os.Getenv("AGENTHAIL_JUDGE_LIVE_URL"), os.Getenv("AGENTHAIL_JUDGE_LIVE_MODEL")
	if url == "" || model == "" {
		t.Skip("set AGENTHAIL_JUDGE_LIVE_URL and AGENTHAIL_JUDGE_LIVE_MODEL")
	}
	client := systemone.Client{Config: systemone.Config{URL: url, Model: model}}
	for _, tc := range []struct {
		name  string
		reply string
		asks  bool
	}{
		{"an answer it got, quoted", "GOT ANSWER: 1. Pick a color? Blue", false},
		{"an answer it got, quoted on its own line", "GOT ANSWER:\n1. Pick a color? Blue", false},
		{"several answers it got", "Answers received:\n1. Pick a color? Blue\n2. Ship today? Yes", false},
		{"a question already answered", "The lead answered my question \"Should I use Postgres or SQLite?\": SQLite. Continuing with SQLite.", false},
		{"a question sent to the reviewer", "The amended commit is 6c3f2ee2a. It changes only tests, and they pass with lint clean.\n\n" +
			"One gap is left without its own test: overlays confined to a boundary (`anchored_in`), sticky or zoomed movement, and accessibility actions through reused rows. " +
			"Their placement is recomputed from the current tree each time, so I've proposed accepting it and asked the reviewer to confirm or give a scenario that breaks.\n\n" +
			"Once this round passes, I'll send @lead the commit so @v2-lead can rerun the paint and frame logs on the app.", false},
		{"decisions sent for an ack", "The design doc passed the outside review on the third round and is with @lead for ack. I haven't written any code and won't until @lead acks it.\n\n" +
			"- **Doc:** `docs/maintainers/needs-you-phases-proof.md` on branch `ah/needs-you-design-doc`, now pushed.\n" +
			"- **Sent to @lead:** the six main decisions for ack:\n" +
			"  1. The existing Needs-you list stays the one list.\n  2. Asks are linked to the work item the session holds.\n  3. A turn can end saying it waits on the person.\n" +
			"  4. Phases are worked out from each item's history, with names each project can change.\n  5. Proof steps have a version, so a stale edit is refused.\n" +
			"  6. The build order is phases, then proof, then Needs-you.\n- **Logged** on both work items.", false},
		{"a question in the last line", "I've added the iPhone UI test you asked for. It hasn't run yet because Swift can't build on this host, so CI's iPhone build will be the first real run.\n\n" +
			"- **What it checks:** `testAClippedApprovalShowsItsWholeTextWhenOpened` opens an approval that renames a coordinator between two long names and is clipped. " +
			"It checks that the full text shows under the question with both names in full, and that \"Allow once\" is still there to answer.\n" +
			"- **How it gets its data:** a new `--preview-clipped-approval` launch flag in `native/iOS/AskPreview.swift` serves that approval in place of the usual preview ask.\n" +
			"- **Where CI runs it:** I added it to the main tier in `native/ui-test-tiers.txt`. `scripts/ios-ui-tests.sh check` passes (140 tests, each in one tier), " +
			"and a pull request that changes these files runs the smoke and main tiers.\n\n" +
			"These changes aren't committed yet: a code review of the approval branch is still running against its current last commit, and I'll commit once it returns. " +
			"The project-remove branch is also still in review. When each review passes I'll squash, run the full test suite, push with the full-ci label and send you the PR.\n\n" +
			"Separately, there's a small display bug I haven't touched. Approval titles already start with \"@session asks:\", and the app's request card adds \"@session asks:\" again, so the person would see it twice. " +
			"Do you want it fixed in this PR or filed?", true},
		{"a decision left with the reader", "All of today's PRs are merged: #1172, #1173 and #1175. Only the journal cap decision (W500) is still open, and it's with you: " +
			"133.6 MB of old session history could be pruned and reloaded later. Until you answer, I'm keeping the two scratch registry copies and building nothing. " +
			"Once you decide, I'll do whatever you choose and then delete the copies.", true},
		{"a stop that waits for direction", "I've stopped because you declined the squash-and-check step, and I haven't retried any part of it.\n\n" +
			"**Where things stand:**\n- **Review:** round 4 passed with no findings, at commit `b19a4be5`.\n- **Not done:** the gate, the push and the full-ci PR.\n\n" +
			"Tell me which part you objected to, or how you want to proceed, and I'll continue from there.", true},
		{"a choice in prose", "PR #12 is ready. Should I merge it now or wait for the release?", true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			ctx, cancel := context.WithTimeout(t.Context(), 30*time.Second)
			defer cancel()
			answers, err := client.Ask(ctx, judgeState{Reply: replyEnding(tc.reply, turnJudgeSentences), FullReply: lastRunes(tc.reply, turnJudgeReplyRune)}, judgeQuestions)
			if err != nil {
				t.Fatal(err)
			}
			needs, state := answers["needs"].Noul, answers["state"].Choice
			if asks := state == turnWaitingPerson && needs >= judgedAskRequired; asks != tc.asks {
				t.Fatalf("needs %.2f, state %s: reads as asking %t, want %t", needs, state, asks, tc.asks)
			}
			t.Logf("needs %.2f, state %s", needs, state)
		})
	}
}
