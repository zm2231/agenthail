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

func IsNoticeText(text string) bool {
	_, _, enveloped := ParseNotice(text)
	return enveloped || IsAgenthailNotice(text)
}

func ShownMessage(sourceSessionID, message string) string {
	if shown, relayed := RelayShown(message); relayed && sourceSessionID != PersonSessionID {
		return shown
	}
	if sourceSessionID == CLISessionID {
		if notice, ok := CLINotice(message); ok {
			return NoticeNews(notice.Text)
		}
		if body := CLIPeerBody(message); body != strings.TrimSpace(message) {
			return body
		}
		return ""
	}
	if sourceSessionID != SystemSessionID || !IsNoticeText(message) {
		return ""
	}
	return NoticeNews(message)
}
