package surface

import (
	"strings"
	"unicode"
	"unicode/utf8"
)

type AgentMessage struct {
	Direction string `json:"direction"`
	Kind      string `json:"kind"`
	Peer      string `json:"peer,omitempty"`
	Channel   string `json:"channel,omitempty"`
	Summary   string `json:"summary"`
	Body      string `json:"body,omitempty"`
}

const (
	AgentIn  = "in"
	AgentOut = "out"

	AgentKindPeer         = "peer"
	AgentKindTask         = "task"
	AgentKindContinuation = "continuation"
	AgentKindNotice       = "notice"
	AgentKindSend         = "send"

	OriginPerson           = "person"
	OriginHostedPrompt     = "sdk"
	OriginTaskNotification = "task-notification"

	agentSummaryRunes = 400
)

var injectedNoticeKinds = map[string]string{
	OriginTaskNotification: AgentKindTask,
	"auto-continuation":    AgentKindContinuation,
	"agenthail-notice":     AgentKindNotice,
}

func PresentTimelineItem(item TimelineItem) TimelineItem {
	channel := ""
	fromCLI := item.Kind == "message" && item.Role == "peer" && item.Sender == CLIPeerSender
	if (item.Kind == "message" || item.Kind == "text") && item.Role == "user" && item.Origin == OriginAgenthailNotice {
		item.Kind, item.Role, item.Origin, item.Title = "event", "system", OriginAgenthailNotice, NoticeTitle("")
	}
	if (item.Kind == "message" || item.Kind == "text") && item.Role == "user" && (item.Origin == "" || item.Origin == AgentKindPeer || item.Origin == OriginHostedPrompt) {
		fromCLI = strings.HasPrefix(item.Text, CLILabel)
		if envelope, ok := ParsePeerEnvelope(item.Text); ok {
			item.Role, item.Origin, item.Sender, item.Title, item.Text = "peer", AgentKindPeer, envelope.Sender, envelope.Sender, envelope.Body
			channel = envelope.Channel
			fromCLI = fromCLI || cliChannel(envelope)
		}
	}
	if item.Kind == "message" && item.Role == "peer" && channel == "" {
		if envelope, ok := ParsePeerEnvelope(item.Text); ok && envelope.Channel != "" {
			item.Text, channel = envelope.Body, envelope.Channel
		}
	}
	if fromCLI {
		if notice, ok := CLINotice(item.Text); ok {
			item.Kind, item.Role, item.Origin, item.Sender, item.Title, item.Text = notice.Kind, notice.Role, notice.Origin, notice.Sender, notice.Title, notice.Text
		} else if item.Kind == "message" && item.Role == "peer" {
			item.Text = CLIPeerBody(item.Text)
		}
	}
	if item.Kind == "event" && item.Origin == OriginAgenthailNotice {
		item.Shown = NoticeNews(item.Text)
	}
	if shown, relayed := RelayShown(item.Text); relayed && (item.Kind == "message" || item.Kind == "text") && (item.Role == "peer" || item.Role == "user" && item.Origin != OriginPerson) {
		item.Shown = shown
	}
	item.Agent = agentMessage(item, channel)
	item.View = viewRef(item)
	return item
}

func cliChannel(envelope PeerEnvelope) bool {
	return envelope.Channel != "" && envelope.Sender == CLIChannelSender
}

func PresentExchanges(exchanges []Exchange) []Exchange {
	for index := range exchanges {
		if exchanges[index].Origin == AgentKindPeer && exchanges[index].Sender == CLIPeerSender {
			exchanges[index].User = CLIPeerBody(exchanges[index].User)
			continue
		}
		if exchange := exchanges[index]; exchange.Command || exchange.Origin != "" && exchange.Origin != OriginHostedPrompt && (exchange.Origin != AgentKindPeer || exchange.Sender != "") {
			if shown, relayed := RelayShown(exchange.User); relayed && exchange.Origin == AgentKindPeer && exchange.Shown == "" {
				exchanges[index].Shown = shown
			}
			continue
		}
		if envelope, ok := ParsePeerEnvelope(exchanges[index].User); ok {
			if strings.HasPrefix(exchanges[index].User, CLILabel) || cliChannel(envelope) {
				envelope.Body = CLIPeerBody(envelope.Body)
			}
			exchanges[index].Origin, exchanges[index].Sender, exchanges[index].User = AgentKindPeer, envelope.Sender, envelope.Body
			if shown, relayed := RelayShown(envelope.Body); relayed {
				exchanges[index].Shown = shown
			}
		}
	}
	return exchanges
}

func PresentTimelineItems(items []TimelineItem) []TimelineItem {
	for index := range items {
		items[index] = PresentTimelineItem(items[index])
	}
	return items
}

func agentMessage(item TimelineItem, channel string) *AgentMessage {
	switch {
	case item.Kind == "message" && item.Role == "peer":
		return &AgentMessage{Direction: AgentIn, Kind: AgentKindPeer, Peer: PeerDisplayName(item.Sender), Channel: channel, Summary: AgentSummary(shownText(item))}
	case item.Kind == "event" && item.Role == "system" && injectedNoticeKinds[item.Origin] != "":
		lead, _, _ := strings.Cut(strings.TrimSpace(item.Text), "\n\n")
		if item.Shown != "" {
			lead = item.Shown
		}
		return &AgentMessage{Direction: AgentIn, Kind: injectedNoticeKinds[item.Origin], Peer: item.Title, Summary: AgentSummary(lead)}
	case isToolCallKind(item.Kind):
		if send, ok := ParseOutgoingSend(item.Title, item.Text); ok {
			return outgoingAgentMessage(send)
		}
		if item.Truncated && item.Agent != nil && item.Agent.Direction == AgentOut && item.Agent.Kind == AgentKindSend {
			return item.Agent
		}
	}
	return nil
}

func isToolCallKind(kind string) bool {
	return kind == "toolCall" || kind == "tool" || kind == "command"
}

func outgoingAgentMessage(send OutgoingSend) *AgentMessage {
	return &AgentMessage{Direction: AgentOut, Kind: AgentKindSend, Peer: send.Target, Summary: send.Summary, Body: send.Body}
}

// SendBeforeCut parses the whole input, since its first limit bytes won't parse.
func SendBeforeCut(kind, tool, input string, limit int) *AgentMessage {
	if !isToolCallKind(kind) {
		return nil
	}
	send, ok := ParseOutgoingSend(tool, input)
	if !ok {
		return nil
	}
	message := outgoingAgentMessage(send)
	message.Body = TextPrefix(message.Body, limit)
	return message
}

func TextPrefix(text string, limit int) string {
	if len(text) <= limit {
		return text
	}
	cut := max(limit, 0)
	for cut > 0 && !utf8.RuneStart(text[cut]) {
		cut--
	}
	return text[:cut]
}

func PeerDisplayName(sender string) string {
	if rest, ok := strings.CutPrefix(sender, "agenthail/"); ok {
		if _, name, found := strings.Cut(rest, ": "); found && strings.TrimSpace(name) != "" {
			return strings.TrimSpace(name)
		}
	}
	return strings.TrimSpace(sender)
}

func AgentSummary(text string) string {
	collapsed := strings.Join(strings.FieldsFunc(text, unicode.IsSpace), " ")
	runes := []rune(collapsed)
	if len(runes) <= agentSummaryRunes {
		return collapsed
	}
	return strings.TrimRightFunc(string(runes[:agentSummaryRunes]), unicode.IsSpace) + "…"
}
