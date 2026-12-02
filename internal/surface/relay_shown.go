package surface

import (
	"regexp"
	"strings"
)

const GoalResumePrefix = "Resume it with: agenthail goal "

var relayTag = regexp.MustCompile(`^\[agenthail relay hops=\d+[^\]\n]*\] `)

func RelayShown(text string) (string, bool) {
	tag := relayTag.FindStringIndex(text)
	if tag == nil {
		return "", false
	}
	body := text[tag[1]:]
	if news, rest, ok := strings.Cut(body, "\n"); ok && strings.HasPrefix(news, "The goal ") {
		how, after, _ := strings.Cut(rest, "\n")
		if strings.HasPrefix(how, GoalResumePrefix) {
			body = news + "\n" + after
		}
	}
	return strings.TrimSpace(body), true
}
