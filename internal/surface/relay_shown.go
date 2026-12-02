package surface

import (
	"regexp"
	"strings"
)

// A relay that carries a stopped goal puts the agent's resume command on the first line of its text.
const RelayGoalStopped = "goal=stopped"

var (
	relayTag       = regexp.MustCompile(`^\[agenthail relay hops=\d+([^\]\n]*)\] `)
	relayGoalStops = regexp.MustCompile(`^ id=\d+ turn=[^\]\s]+ ` + RelayGoalStopped + ` source=`)
	relayNameSafe  = strings.NewReplacer("[", "(", "]", ")", "\r", " ", "\n", " ")
	relaySentAge   = regexp.MustCompile(`^\(sent [^)\n]+ ago\) `)
)

func RelaySourceName(name string) string {
	return relayNameSafe.Replace(name)
}

func RelayShown(text string) (string, bool) {
	tag := relayTag.FindStringSubmatchIndex(text)
	if tag == nil {
		return "", false
	}
	body := text[tag[1]:]
	age := relaySentAge.FindString(body)
	body = body[len(age):]
	if relayGoalStops.MatchString(text[tag[2]:tag[3]]) {
		_, body, _ = strings.Cut(body, "\n")
	}
	return age + strings.TrimSpace(body), true
}
