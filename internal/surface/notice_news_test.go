package surface

import "testing"

func TestAPersonSeesOnlyTheNewsOfANoticeWhileTheAgentKeepsItsInstructions(t *testing.T) {
	notice := "[agenthail] @worker is waiting on you: pick a name\nAnswer it: agenthail_send {\"target\":\"@worker\",\"message\":\"<your answer>\"}. Its next turn clears the wait."
	claude := PresentTimelineItem(TimelineItem{Kind: "event", Role: "system", Origin: OriginAgenthailNotice, Title: NoticeTitle(""), Text: notice})
	if claude.Text != "@worker is waiting on you: pick a name" {
		t.Fatalf("a Claude notice shows %q", claude.Text)
	}
	codex := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Title: "user", Text: notice})
	if codex.Kind != "event" || codex.Origin != OriginAgenthailNotice || codex.Text != "@worker is waiting on you: pick a name" || codex.Title != "Agenthail notice" {
		t.Fatalf("a notice in a Codex conversation reads as %+v", codex)
	}
	ledger := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Text: "[intent ledger] You ended your turn with open work and no progress on it.\nOpen work:\n  c1"})
	if ledger.Kind != "event" || ledger.Text != "You ended your turn with open work and no progress on it." {
		t.Fatalf("a ledger notice reads as %+v", ledger)
	}
	typed := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Origin: OriginPerson, Text: "[agenthail] my own words\nsecond line"})
	if typed.Kind != "message" || typed.Text != "[agenthail] my own words\nsecond line" {
		t.Fatalf("the person's own message changed: %+v", typed)
	}
	if got := ShownMessage(notice); got != "@worker is waiting on you: pick a name" {
		t.Fatalf("history shows %q", got)
	}
	if got := ShownMessage("Ship it\nthen tell me"); got != "" {
		t.Fatalf("an agent's message got shown text %q", got)
	}
	if got := NoticeNews(LimitResumeNotice()); got != LimitResumeText {
		t.Fatalf("the limit reset notice shows %q", got)
	}
}
