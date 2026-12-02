package surface

import (
	"testing"
	"time"
)

func TestARelayShowsTheRelayedWordsWithoutItsTagOrTheGoalCommand(t *testing.T) {
	for _, tc := range []struct{ name, text, want string }{
		{"plain", "[agenthail relay hops=1 id=4 turn=msg_9 source=@sa] Finished the check.\nAll green.", "Finished the check.\nAll green."},
		{"goal stop", "[agenthail relay hops=2 id=4 turn=t goal=stopped source=@sa] Resume it with: agenthail goal @sa resume.\nThe goal \"ship it\" is blocked: needs a token.\n\nStuck on the token.", "The goal \"ship it\" is blocked: needs a token.\n\nStuck on the token."},
		{"multiline reason", "[agenthail relay hops=1 id=4 turn=t goal=stopped source=claude/Fix the importer] Resume it with: agenthail goal @sa resume.\nThe goal \"x\" is blocked: needs a token\nand a second approval.\n\nDone so far.", "The goal \"x\" is blocked: needs a token\nand a second approval.\n\nDone so far."},
		{"source named like the marker", "[agenthail relay hops=1 id=4 turn=t source=x goal=stopped] First line.\nSecond line.", "First line.\nSecond line."},
		{"source with brackets", "[agenthail relay hops=1 id=4 turn=t source=" + RelaySourceName("Fix [parser]\nnow") + "] Done.", "Done."},
		{"late", "[agenthail relay hops=1 id=4 turn=t source=@sa] (sent 12 min ago) Done.", "(sent 12 min ago) Done."},
		{"late goal stop", "[agenthail relay hops=1 id=4 turn=t goal=stopped source=@sa] (sent 2 h ago) Resume it with: agenthail goal @sa resume.\nThe goal \"x\" is blocked.\n\nStuck.", "(sent 2 h ago) The goal \"x\" is blocked.\n\nStuck."},
		{"reply that reads like a goal note", "[agenthail relay hops=1 id=4 turn=t source=@sa] The goal \"x\" is blocked.\nResume it with: agenthail goal @sa resume.", "The goal \"x\" is blocked.\nResume it with: agenthail goal @sa resume."},
	} {
		got, ok := RelayShown(tc.text)
		if !ok || got != tc.want {
			t.Fatalf("%s: got %q %v, want %q", tc.name, got, ok, tc.want)
		}
	}
	for _, text := range []string{"Finished the check.", "quoting [agenthail relay hops=1] later", "[agenthail] note"} {
		if got, ok := RelayShown(text); ok {
			t.Fatalf("%q read as a relay: %q", text, got)
		}
	}
}

func TestOnlyARelayAgenthailOrAnAgentSentIsShortenedInTheQueue(t *testing.T) {
	relay := "[agenthail relay hops=1 id=4 turn=t source=@sa] Finished."
	if got := ShownMessage("sa-session", relay); got != "Finished." {
		t.Fatalf("relay shown %q", got)
	}
	if got := ShownMessage(PersonSessionID, relay); got != "" {
		t.Fatalf("the person's own words were shortened: %q", got)
	}
	if got := ShownMessage("sa-session", "[agenthail] not from Agenthail"); got != "" {
		t.Fatalf("a peer's tagged words were shortened: %q", got)
	}
}

func TestARelayInAConversationShowsItsWordsAndAgentsKeepTheTag(t *testing.T) {
	text := "[agenthail relay hops=1 id=4 turn=t source=@sa] Finished the check."
	item := PresentTimelineItem(TimelineItem{Kind: "message", Role: "peer", Origin: AgentKindPeer, Sender: "@sa", Text: text})
	if item.Text != text || item.Shown != "Finished the check." || item.Agent == nil || item.Agent.Summary != "Finished the check." {
		t.Fatalf("relay item %+v agent %+v", item, item.Agent)
	}
	hosted := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Origin: OriginHostedPrompt, Title: "user", Text: "[from @sa] " + text})
	if hosted.Role != "peer" || hosted.Sender != "@sa" || hosted.Text != text || hosted.Shown != "Finished the check." {
		t.Fatalf("a relay into a hosted Claude session %+v", hosted)
	}
	typed := PresentTimelineItem(TimelineItem{Kind: "message", Role: "user", Origin: OriginPerson, Text: text})
	if typed.Shown != "" {
		t.Fatalf("the person's typed text was shortened: %+v", typed)
	}
}

func TestARelayExchangeShowsItsWordsWhereverItCameFrom(t *testing.T) {
	text := "[agenthail relay hops=1 id=4 turn=t source=@sa] Finished the check."
	got := PresentExchanges([]Exchange{
		{User: "[from @sa] " + text, Origin: OriginHostedPrompt},
		{User: text, Origin: AgentKindPeer, Sender: "@sa"},
		{User: text, Origin: OriginPerson},
	})
	if got[0].Origin != AgentKindPeer || got[0].Sender != "@sa" || got[0].User != text || got[0].Shown != "Finished the check." {
		t.Fatalf("hosted relay exchange %+v", got[0])
	}
	if got[1].Shown != "Finished the check." {
		t.Fatalf("peer relay exchange %+v", got[1])
	}
	if got[2].Shown != "" {
		t.Fatalf("the person's own words were shortened: %+v", got[2])
	}
}

func TestALateRelayKeepsItsTagFirstSoItStillReadsAsARelay(t *testing.T) {
	relay := "[agenthail relay hops=1 id=4 turn=t goal=stopped source=@sa] Resume it with: agenthail goal @sa resume.\nThe goal \"x\" is blocked.\n\nStuck."
	sent := time.Now().Add(-15 * time.Minute)
	for _, message := range []string{relay, "[from @sa] " + relay} {
		late := WithSentAge(message, sent, time.Now())
		body := late
		if envelope, ok := ParsePeerEnvelope(late); ok {
			body = envelope.Body
		}
		got, ok := RelayShown(body)
		if !ok || got != "(sent 15 min ago) The goal \"x\" is blocked.\n\nStuck." {
			t.Fatalf("%q reads as %q %v", late, got, ok)
		}
	}
}
