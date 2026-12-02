package daemon

import (
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestACodexTurnAgenthailSentReadsAsItsNoticeWhileItsOtherWordsStayAsSent(t *testing.T) {
	d, r, fake, _, worker := daemonFixture(t)
	for id, sender := range map[string]string{"notice": surface.SystemSessionID, "resume": surface.SystemSessionID, "brief": surface.SystemSessionID, "peer": "lead", "typed": surface.PersonSessionID} {
		if err := r.RecordMessageSender(id, sender); err != nil {
			t.Fatal(err)
		}
	}
	source := journalSource(d, worker, fake)
	at := time.Now()
	for _, want := range []struct{ id, text, origin string }{
		{"notice", "[agenthail] Task 3 (@w) is done.\nRead it with agenthail_result {taskId: 3}.", surface.OriginAgenthailNotice},
		{"brief", "Plan the release", surface.AgentKindPeer},
		{"resume", surface.LimitResumeNotice(), surface.OriginAgenthailNotice},
		{"peer", "[agenthail] looks like a notice", surface.AgentKindPeer},
		{"typed", "[agenthail] my own words", surface.OriginPerson},
	} {
		event := codexInput(want.id, want.text, want.id, "", at)
		if err := source.attributeCodexInput(&event); err != nil {
			t.Fatal(err)
		}
		if event.Origin != want.origin {
			t.Fatalf("%s reads as %q, want %q", want.id, event.Origin, want.origin)
		}
		item := surface.PresentTimelineItem(surface.TimelineItem{Kind: event.Kind, Role: event.Role, Origin: event.Origin, Text: event.Text})
		if notice := item.Kind == "event"; notice != (want.origin == surface.OriginAgenthailNotice) || notice && (item.Shown != surface.NoticeNews(want.text) || item.Text != want.text) {
			t.Fatalf("%s shows as %+v", want.id, item)
		}
	}
}
