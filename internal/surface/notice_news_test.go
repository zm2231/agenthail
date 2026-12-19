package surface

import (
	"strings"
	"testing"
	"time"
)

func TestAPersonSeesOnlyTheNewsOfANoticeWhileTheAgentKeepsItsInstructions(t *testing.T) {
	notice := "[agenthail] @worker is waiting on you: pick a name\nAnswer it: agenthail_send {\"target\":\"@worker\",\"message\":\"<your answer>\"}. Its next turn clears the wait."
	claude := PresentTimelineItem(TimelineItem{Kind: "event", Role: "system", Origin: OriginAgenthailNotice, Title: NoticeTitle(""), Text: notice})
	if claude.Shown != "@worker is waiting on you: pick a name" || claude.Text != notice || claude.Agent.Summary != claude.Shown {
		t.Fatalf("a Claude notice shows %q with text %q and summary %q; the agent must keep the whole text", claude.Shown, claude.Text, claude.Agent.Summary)
	}
	codex := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Origin: OriginAgenthailNotice, Title: "user", Text: notice})
	if codex.Kind != "event" || codex.Origin != OriginAgenthailNotice || codex.Shown != "@worker is waiting on you: pick a name" || codex.Text != notice || codex.Title != "Agenthail notice" {
		t.Fatalf("a notice in a Codex conversation reads as %+v", codex)
	}
	ledger := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Origin: OriginAgenthailNotice, Text: "[intent ledger] You ended your turn with open work and no progress on it.\nOpen work:\n  c1"})
	if ledger.Kind != "event" || ledger.Shown != "You ended your turn with open work and no progress on it." {
		t.Fatalf("a ledger notice reads as %+v", ledger)
	}
	unknown := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Text: "[agenthail] example\nPlease investigate this output"})
	if unknown.Kind != "message" || unknown.Shown != "" || unknown.Text != "[agenthail] example\nPlease investigate this output" {
		t.Fatalf("a message of unknown origin was cut down: %+v", unknown)
	}
	typed := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Origin: OriginPerson, Text: "[agenthail] my own words\nsecond line"})
	if typed.Kind != "message" || typed.Text != "[agenthail] my own words\nsecond line" {
		t.Fatalf("the person's own message changed: %+v", typed)
	}
	exchanges := ExchangesFromItems([]TimelineItem{claude, {Kind: "message", Role: "assistant", Text: "Answered @worker."}}, "")
	if len(exchanges) != 1 || exchanges[0].User != notice || exchanges[0].Shown != "@worker is waiting on you: pick a name" {
		t.Fatalf("exchanges = %+v, want the agent's full notice with its news beside it", exchanges)
	}
	if got := ShownMessage(SystemSessionID, notice); got != "@worker is waiting on you: pick a name" {
		t.Fatalf("history shows %q", got)
	}
	for _, sender := range []string{"", PersonSessionID, "worker"} {
		if got := ShownMessage(sender, notice); got != "" {
			t.Fatalf("text from %q that only looks like a notice got shown text %q", sender, got)
		}
	}
	if got := ShownMessage(CLISessionID, notice); got != strings.TrimSpace(strings.TrimPrefix(notice, NoticePrefix)) {
		t.Fatalf("a command line send that looks like a notice shows %q; want its whole text without the tag", got)
	}
	late := WithSentAge(notice, time.Now().Add(-15*time.Minute), time.Now())
	if !strings.HasPrefix(late, NoticePrefix+"(sent 15 min ago) ") || NoticeNews(late) != "(sent 15 min ago) @worker is waiting on you: pick a name" {
		t.Fatalf("a late notice reads %q and shows %q", late, NoticeNews(late))
	}
	lateResume := WithSentAge(LimitResumeNotice(), time.Now().Add(-15*time.Minute), time.Now())
	if kind, _, ok := ParseNotice(lateResume); !ok || kind != NoticeLimitResume || ShownMessage(SystemSessionID, lateResume) != "(sent 15 min ago) "+LimitResumeNews {
		t.Fatalf("a late limit reset reads %q", lateResume)
	}
	if got := ShownMessage(SystemSessionID, LimitResumeNotice()); got != LimitResumeNews {
		t.Fatalf("a queued limit reset shows %q", got)
	}
	if got := NoticeNews(LimitResumeNotice()); got != LimitResumeNews {
		t.Fatalf("the limit reset notice shows %q", got)
	}
}

func TestACommandLineSendShowsItsNewsWithoutTheTagWhileAPeersOwnWordsStay(t *testing.T) {
	tagged := "[agenthail] Pull request #627 checks failed: native."
	if got := ShownMessage(CLISessionID, tagged); got != "Pull request #627 checks failed: native." {
		t.Fatalf("a tagged command line send shows %q", got)
	}
	if got := ShownMessage(CLISessionID, CLIPeerPreamble+tagged); got != "Pull request #627 checks failed: native." {
		t.Fatalf("a command line send with its routing note shows %q", got)
	}
	if got := ShownMessage(CLISessionID, "The nightly build finished."); got != "" {
		t.Fatalf("a plain command line send gained a separate shown line %q", got)
	}
	if got := ShownMessage("sa-crew", tagged); got != "" {
		t.Fatalf("a peer's own words starting with the tag were rewritten to %q", got)
	}
}
