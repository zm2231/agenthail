package surface

import (
	"regexp"
	"strings"
)

// A relay that carries a stopped goal puts the agent's resume command on the first line of its text.
const RelayGoalStopped = "goal=stopped"

var relayTag = regexp.MustCompile(`^\[agenthail relay hops=\d+([^\]\n]*)\] `)

func RelayShown(text string) (string, bool) {
	tag := relayTag.FindStringSubmatchIndex(text)
	if tag == nil {
		return "", false
	}
	body := text[tag[1]:]
	if strings.HasSuffix(text[tag[2]:tag[3]], " "+RelayGoalStopped) {
		_, body, _ = strings.Cut(body, "\n")
	}
	return strings.TrimSpace(body), true
}
