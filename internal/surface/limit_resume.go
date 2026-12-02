package surface

import (
	"regexp"
	"strings"
)

// LimitResumeText is what Agenthail tells a session a usage limit stopped,
// once the limit resets, to continue the work it was doing.
const LimitResumeText = LimitResumeNews + "\nContinue the work that was interrupted."

const LimitResumeNews = "Your usage limit has reset."

// NoticeLimitResume is the kind of the notice that resumes a session after its
// usage limit resets.
const NoticeLimitResume = "limit-resume"

var noticeEnvelope = regexp.MustCompile(`(?s)^\s*<agenthail-notice kind="([a-z-]+)">(.*?)</agenthail-notice>\s*$`)

// LimitResumeNotice is the message that resumes a session after its usage
// limit resets. Its envelope lets every reader of the transcript show it as
// Agenthail's notice rather than as something the person typed.
func LimitResumeNotice() string {
	return `<agenthail-notice kind="` + NoticeLimitResume + `">` + LimitResumeText + `</agenthail-notice>`
}

// NoticePrefix opens every notice the daemon writes from a request's fields.
// Only a turn that reaches the session unwrapped and without the person's
// origin is Agenthail's; an agent's text is always wrapped.
const NoticePrefix = "[agenthail] "

const LedgerNoticePrefix = "[intent ledger] "

func IsAgenthailNotice(text string) bool {
	text = strings.TrimSpace(text)
	return strings.HasPrefix(text, NoticePrefix) || strings.HasPrefix(text, LedgerNoticePrefix) || strings.HasPrefix(text, "[agenthail delivery ")
}

const CLIPeerPreamble = "Sent with agenthail send from outside any session; no one reads replies to it.\n\n"

const OriginAgenthailNotice = "agenthail-notice"

// Only the CLI's pseudo-session has the cli surface, so no session can take this name.
const CLIPeerSender = "agenthail/cli: " + CLISenderName

// ParseNotice reports the kind and text of an Agenthail notice.
func ParseNotice(text string) (kind, body string, ok bool) {
	match := noticeEnvelope.FindStringSubmatch(text)
	if match == nil {
		return "", "", false
	}
	return match[1], strings.TrimSpace(match[2]), true
}

func NoticeTitle(kind string) string {
	if kind == NoticeLimitResume {
		return "Usage limit reset"
	}
	return "Agenthail notice"
}

func CLIPeerBody(text string) string {
	body := strings.TrimSpace(text)
	body = strings.TrimSpace(strings.TrimPrefix(body, strings.TrimSpace(CLIPeerPreamble)))
	if marker, rest, ok := strings.Cut(body, ") "); ok && strings.HasPrefix(marker, "(sent ") && strings.HasSuffix(marker, " ago") && !strings.Contains(marker, "\n") {
		return marker + ") " + CLIPeerBody(rest)
	}
	for {
		rest, tagged := strings.CutPrefix(body, "[agenthail]")
		if !tagged {
			return body
		}
		body = strings.TrimSpace(rest)
	}
}

func CLINotice(text string) (TimelineItem, bool) {
	body := strings.TrimSpace(text)
	body = strings.TrimSpace(strings.TrimPrefix(body, strings.TrimSpace(CLIPeerPreamble)))
	kind, notice, ok := ParseNotice(body)
	if !ok {
		return TimelineItem{}, false
	}
	return TimelineItem{Kind: "event", Role: "system", Origin: OriginAgenthailNotice, Sender: CLIPeerSender, Title: NoticeTitle(kind), Text: notice}, true
}
