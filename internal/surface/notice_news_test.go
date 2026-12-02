package surface

import (
	"strings"
	"testing"
	"time"
)

func TestAPersonSeesOnlyTheNewsOfANoticeWhileTheAgentKeepsItsInstructions(t *testing.T) {
	notice := "[agenthail] @worker is waiting on you: pick a name\nAnswer it: agenthail_send {\"target\":\"@worker\",\"message\":\"<your answer>\"}. Its next turn clears the wait."
	claude := PresentTimelineItem(TimelineItem{Kind: "event", Role: "system", Origin: OriginAgenthailNotice, Title: NoticeTitle(""), Text: notice})
	if claude.Text != "@worker is waiting on you: pick a name" {
		t.Fatalf("a Claude notice shows %q", claude.Text)
	}
	long := PresentTimelineItem(TimelineItem{Kind: "event", Role: "system", Origin: OriginAgenthailNotice, Text: notice, Truncated: true, TruncationReason: "size", BodyRef: "body-1"})
	if long.Truncated || long.BodyRef != "" || long.TruncationReason != "" {
		t.Fatalf("a long notice still offers its full text: %+v", long)
	}
	codex := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Origin: OriginAgenthailNotice, Title: "user", Text: notice})
	if codex.Kind != "event" || codex.Origin != OriginAgenthailNotice || codex.Text != "@worker is waiting on you: pick a name" || codex.Title != "Agenthail notice" {
		t.Fatalf("a notice in a Codex conversation reads as %+v", codex)
	}
	ledger := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Origin: OriginAgenthailNotice, Text: "[intent ledger] You ended your turn with open work and no progress on it.\nOpen work:\n  c1"})
	if ledger.Kind != "event" || ledger.Text != "You ended your turn with open work and no progress on it." {
		t.Fatalf("a ledger notice reads as %+v", ledger)
	}
	unknown := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Text: "[agenthail] example\nPlease investigate this output"})
	if unknown.Kind != "message" || unknown.Text != "[agenthail] example\nPlease investigate this output" {
		t.Fatalf("a message of unknown origin was cut down: %+v", unknown)
	}
	typed := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Origin: OriginPerson, Text: "[agenthail] my own words\nsecond line"})
	if typed.Kind != "message" || typed.Text != "[agenthail] my own words\nsecond line" {
		t.Fatalf("the person's own message changed: %+v", typed)
	}
	if got := ShownMessage(SystemSessionID, notice); got != "@worker is waiting on you: pick a name" {
		t.Fatalf("history shows %q", got)
	}
	for _, sender := range []string{"", PersonSessionID, CLISessionID, "worker"} {
		if got := ShownMessage(sender, notice); got != "" {
			t.Fatalf("text from %q that only looks like a notice got shown text %q", sender, got)
		}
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
