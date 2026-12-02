package surface

import "strings"

// Notices keep the agent's instructions, with tool names and commands, after the first line.
func NoticeNews(text string) string {
	body := strings.TrimSpace(text)
	if _, inner, ok := ParseNotice(body); ok {
		body = inner
	}
	for {
		rest, tagged := strings.CutPrefix(body, strings.TrimSpace(NoticePrefix))
		if !tagged {
			rest, tagged = strings.CutPrefix(body, strings.TrimSpace(LedgerNoticePrefix))
		}
		if !tagged {
			break
		}
		body = strings.TrimSpace(rest)
	}
	news, _, _ := strings.Cut(body, "\n")
	return strings.TrimSpace(news)
}

func ShownMessage(sourceSessionID, message string) string {
	if _, _, enveloped := ParseNotice(message); sourceSessionID != SystemSessionID || !enveloped && !IsAgenthailNotice(message) {
		return ""
	}
	return NoticeNews(message)
}
