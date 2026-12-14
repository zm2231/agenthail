package daemon

import (
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
)

const scheduledMost = 7 * 24 * time.Hour

// minutesText takes a count of minutes as a JSON number or string, since agents send either.
type minutesText string

func (m *minutesText) UnmarshalJSON(raw []byte) error {
	var number json.Number
	if err := json.Unmarshal(raw, &number); err == nil {
		*m = minutesText(number)
		return nil
	}
	var text string
	if err := json.Unmarshal(raw, &text); err != nil {
		return fmt.Errorf("a number of minutes or a release tag")
	}
	*m = minutesText(text)
	return nil
}

const scheduledForms = "at is a time with its zone offset, such as 2026-12-14T18:47:00-06:00 or 2026-12-14T18:47:00Z; after is a number of minutes, such as 90"

// A clock time alone is refused: the computer's zone may not be the person's.
func scheduledTime(at, after string, now time.Time) (time.Time, error) {
	at, after = strings.TrimSpace(at), strings.TrimSpace(after)
	var due time.Time
	switch {
	case at != "" && after != "":
		return time.Time{}, refuse("invalid", "Give at or after, not both: "+scheduledForms+".")
	case at != "":
		parsed, err := time.Parse(time.RFC3339, at)
		if err != nil {
			return time.Time{}, refuse("invalid", fmt.Sprintf("%q is not a time Agenthail can read: %s. A clock time alone is refused, since this computer's zone may not be yours.", at, scheduledForms))
		}
		due = parsed
	case after != "":
		minutes, err := strconv.Atoi(after)
		if err != nil || minutes < 1 {
			return time.Time{}, refuse("invalid", "after is a whole number of minutes, 1 or more: "+scheduledForms+".")
		}
		due = now.Add(time.Duration(minutes) * time.Minute)
	default:
		return time.Time{}, refuse("invalid", "Say when: "+scheduledForms+".")
	}
	switch {
	case !due.After(now):
		return time.Time{}, refuse("invalid", fmt.Sprintf("%s has passed: give a time still to come.", due.UTC().Format(time.RFC3339)))
	case due.Sub(now) < time.Minute:
		return time.Time{}, refuse("invalid", fmt.Sprintf("%s is less than a minute away: give a time at least a minute ahead.", due.UTC().Format(time.RFC3339)))
	case due.Sub(now) > scheduledMost:
		return time.Time{}, refuse("invalid", fmt.Sprintf("%s is more than 7 days away; the latest is %s.", due.Format(time.RFC3339), now.Add(scheduledMost).UTC().Truncate(time.Second).Format(time.RFC3339)))
	}
	return due.UTC().Truncate(time.Millisecond), nil
}

func lateText(due, now time.Time) string {
	late := now.Sub(due)
	if late < time.Minute {
		return ""
	}
	return fmt.Sprintf(" It fires %s late: Agenthail was not running then.", durationText(late))
}

func durationText(d time.Duration) string {
	d = d.Truncate(time.Minute)
	hours, minutes := int(d.Hours()), int(d.Minutes())%60
	switch {
	case hours == 0:
		return daemonapi.CountText(minutes, "minute")
	case minutes == 0:
		return daemonapi.CountText(hours, "hour")
	}
	return daemonapi.CountText(hours, "hour") + " " + daemonapi.CountText(minutes, "minute")
}

func dueText(at time.Time) string {
	return at.UTC().Format("Jan 2 15:04 UTC")
}
