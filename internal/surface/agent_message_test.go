package surface

import (
	"reflect"
	"strings"
	"testing"
)

func TestPresentTimelineItemMarksAgentMessages(t *testing.T) {
	cases := []struct {
		name  string
		item  TimelineItem
		want  TimelineItem
		agent *AgentMessage
	}{
		{
			name:  "claude peer message",
			item:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "agenthail/codex: @builder", Text: "Tests\n\n  pass"},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: "@builder", Summary: "Tests pass"},
		},
		{
			name:  "claude peer message carrying a channel post",
			item:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "@builder", Text: "[from @builder via #ops] deployed"},
			want:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "@builder", Text: "deployed"},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: "@builder", Channel: "ops", Summary: "deployed"},
		},
		{
			name:  "codex prompt from another agent",
			item:  TimelineItem{Kind: "message", Role: "user", Title: "user", Text: "[from reviewer] Please rebase"},
			want:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "reviewer", Title: "reviewer", Text: "Please rebase"},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: "reviewer", Summary: "Please rebase"},
		},
		{
			name: "person's prompt",
			item: TimelineItem{Kind: "message", Role: "user", Title: "user", Text: "fix the build"},
		},
		{
			name: "person's prompt shaped like a bare label",
			item: TimelineItem{Kind: "message", Role: "user", Title: "user", Text: "[from reviewer]"},
		},
		{
			name: "person's words relayed to claude keep their origin",
			item: TimelineItem{Kind: "message", Role: "user", Origin: OriginPerson, Title: "user", Text: "[from reviewer] quoted"},
		},
		{
			name:  "task notification",
			item:  TimelineItem{Kind: "event", Role: "system", Origin: "task-notification", Title: "Task notification", Text: "Build finished"},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindTask, Peer: "Task notification", Summary: "Build finished"},
		},
		{
			name:  "automatic continuation",
			item:  TimelineItem{Kind: "event", Role: "system", Origin: "auto-continuation", Title: "Continued automatically", Text: "go on"},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindContinuation, Peer: "Continued automatically", Summary: "go on"},
		},
		{
			name:  "limit-resume notice the CLI sent a codex session",
			item:  TimelineItem{Kind: "message", Role: "user", Title: "user", Text: CLILabel + LimitResumeNotice()},
			want:  TimelineItem{Kind: "event", Role: "system", Origin: OriginAgenthailNotice, Sender: CLIPeerSender, Title: "Usage limit reset", Text: LimitResumeText, Shown: LimitResumeNews},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindNotice, Peer: "Usage limit reset", Summary: LimitResumeNews},
		},
		{
			name:  "limit-resume notice the CLI sent over a claude peer socket",
			item:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "agenthail/cli: Agenthail CLI", Title: "agenthail/cli: Agenthail CLI", Text: CLIPeerPreamble + LimitResumeNotice()},
			want:  TimelineItem{Kind: "event", Role: "system", Origin: OriginAgenthailNotice, Sender: CLIPeerSender, Title: "Usage limit reset", Text: LimitResumeText, Shown: LimitResumeNews},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindNotice, Peer: "Usage limit reset", Summary: LimitResumeNews},
		},
		{
			name:  "a message the CLI sent over a claude peer socket leads with its news",
			item:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "agenthail/cli: Agenthail CLI", Title: "agenthail/cli: Agenthail CLI", Text: CLIPeerPreamble + "[agenthail] For @builder, which already reported: checks failed."},
			want:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "agenthail/cli: Agenthail CLI", Title: "agenthail/cli: Agenthail CLI", Text: "For @builder, which already reported: checks failed."},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: "Agenthail CLI", Summary: "For @builder, which already reported: checks failed."},
		},
		{
			name:  "a message the CLI sent a codex session leads with its news",
			item:  TimelineItem{Kind: "message", Role: "user", Title: "user", Text: CLILabel + "[agenthail] Checks failed."},
			want:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: CLISenderName, Title: CLISenderName, Text: "Checks failed."},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: CLISenderName, Summary: "Checks failed."},
		},
		{
			name:  "a codex session named like the CLI keeps its tag",
			item:  TimelineItem{Kind: "message", Role: "user", Title: "user", Text: "[from Agenthail CLI] [agenthail] Checks failed."},
			want:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "Agenthail CLI", Title: "Agenthail CLI", Text: "[agenthail] Checks failed."},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: "Agenthail CLI", Summary: "[agenthail] Checks failed."},
		},
		{
			name:  "a channel message the CLI sent a codex session leads with its news",
			item:  TimelineItem{Kind: "message", Role: "user", Title: "user", Text: "[from " + CLIChannelSender + " via #ops] [agenthail] Checks failed."},
			want:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: CLIChannelSender, Title: CLIChannelSender, Text: "Checks failed."},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: CLIChannelSender, Channel: "ops", Summary: "Checks failed."},
		},
		{
			name:  "a channel message from another agent keeps its tag",
			item:  TimelineItem{Kind: "message", Role: "user", Title: "user", Text: "[from @builder via #ops] [agenthail] kept"},
			want:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "@builder", Title: "@builder", Text: "[agenthail] kept"},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: "@builder", Channel: "ops", Summary: "[agenthail] kept"},
		},
		{
			name:  "a peer quoting the CLI channel label keeps its words",
			item:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "agenthail/claude: @builder", Title: "agenthail/claude: @builder", Text: "[from " + CLIChannelSender + " via #ops] [agenthail] quoted"},
			want:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "agenthail/claude: @builder", Title: "agenthail/claude: @builder", Text: "[agenthail] quoted"},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: "@builder", Channel: "ops", Summary: "[agenthail] quoted"},
		},
		{
			name:  "a claude session named like the CLI stays its message",
			item:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "agenthail/claude: Agenthail CLI", Title: "agenthail/claude: Agenthail CLI", Text: CLIPeerPreamble + LimitResumeNotice()},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: "Agenthail CLI", Summary: AgentSummary(CLIPeerPreamble + LimitResumeNotice())},
		},
		{
			name:  "a codex session named like the CLI stays its message",
			item:  TimelineItem{Kind: "message", Role: "user", Title: "user", Text: "[from Agenthail CLI] " + LimitResumeNotice()},
			want:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "Agenthail CLI", Title: "Agenthail CLI", Text: LimitResumeNotice()},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: "Agenthail CLI", Summary: AgentSummary(LimitResumeNotice())},
		},
		{
			name:  "notice text from another agent stays its message",
			item:  TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: "@builder", Title: "@builder", Text: LimitResumeNotice()},
			agent: &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: "@builder", Summary: AgentSummary(LimitResumeNotice())},
		},
		{
			name: "other injected prompt",
			item: TimelineItem{Kind: "event", Role: "system", Origin: "system", Title: "Injected prompt", Text: "x"},
		},
		{
			name:  "SendMessage call",
			item:  TimelineItem{Kind: "toolCall", Title: "SendMessage", Text: `{"to":"@collab","summary":"","message":"Audit done\nDetails follow"}`},
			agent: &AgentMessage{Direction: AgentOut, Kind: AgentKindSend, Peer: "@collab", Summary: "Audit done", Body: "Audit done\nDetails follow"},
		},
		{
			name: "other tool call",
			item: TimelineItem{Kind: "toolCall", Title: "Bash", Text: `{"command":"go test ./..."}`},
		},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			got := PresentTimelineItem(c.item)
			want := c.want
			if reflect.DeepEqual(want, TimelineItem{}) {
				want = c.item
			}
			want.Agent = c.agent
			if !reflect.DeepEqual(got, want) {
				t.Fatalf("PresentTimelineItem = %+v (agent %+v); want %+v (agent %+v)", got, got.Agent, want, want.Agent)
			}
		})
	}
}

func TestPresentExchangesReadsEnvelopes(t *testing.T) {
	got := PresentExchanges([]Exchange{
		{User: "[from reviewer] Please rebase"},
		{User: "[from reviewer] already marked", Origin: "task-notification"},
		{User: "[from x] printed", Command: true},
		{User: "fix it"},
		{User: CLIPeerPreamble + "[agenthail] Checks failed.", Origin: AgentKindPeer, Sender: CLIPeerSender},
		{User: CLILabel + "[agenthail] Rerun it."},
		{User: CLILabel + "(sent 12 min ago) [agenthail] Late."},
		{User: "[from builder] [agenthail] kept"},
		{User: "[from " + CLIChannelSender + " via #ops] [agenthail] Heads up."},
	})
	want := []Exchange{
		{User: "Please rebase", Origin: AgentKindPeer, Sender: "reviewer"},
		{User: "[from reviewer] already marked", Origin: "task-notification"},
		{User: "[from x] printed", Command: true},
		{User: "fix it"},
		{User: "Checks failed.", Origin: AgentKindPeer, Sender: CLIPeerSender},
		{User: "Rerun it.", Origin: AgentKindPeer, Sender: CLISenderName},
		{User: "(sent 12 min ago) Late.", Origin: AgentKindPeer, Sender: CLISenderName},
		{User: "[agenthail] kept", Origin: AgentKindPeer, Sender: "builder"},
		{User: "Heads up.", Origin: AgentKindPeer, Sender: CLIChannelSender},
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("PresentExchanges = %+v", got)
	}
}

func TestAgentSummaryCollapsesAndCaps(t *testing.T) {
	if got := AgentSummary("  a\n\tb  "); got != "a b" {
		t.Fatalf("collapsed summary = %q", got)
	}
	long := strings.Repeat("é", agentSummaryRunes+10)
	got := AgentSummary(long)
	if []rune(got)[agentSummaryRunes] != '…' || len([]rune(got)) != agentSummaryRunes+1 {
		t.Fatalf("capped summary has %d runes", len([]rune(got)))
	}
}

func TestPeerDisplayNameDropsTheAgenthailPrefix(t *testing.T) {
	for sender, want := range map[string]string{"agenthail/claude: @collab": "@collab", "agenthail/codex: Fix the build": "Fix the build", "reviewer": "reviewer", "agenthail/claude: ": "agenthail/claude:"} {
		if got := PeerDisplayName(sender); got != want {
			t.Errorf("PeerDisplayName(%q) = %q; want %q", sender, got, want)
		}
	}
}
