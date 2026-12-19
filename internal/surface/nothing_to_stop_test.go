package surface

import "testing"

func TestAStopWithNoTurnNamesTheBackgroundWorkThatKeepsRunning(t *testing.T) {
	for _, test := range []struct {
		background *BackgroundTasks
		want       string
	}{
		{nil, "Nothing to stop; no turn is running."},
		{&BackgroundTasks{Running: true}, "Nothing to stop; its background work keeps running."},
		{BackgroundOf([]BackgroundTask{{Kind: BackgroundAgent}}, BackgroundSourceHost), "Nothing to stop; 1 background agent keeps running."},
		{BackgroundOf([]BackgroundTask{{Kind: BackgroundShell}, {Kind: BackgroundShell}, {Kind: BackgroundMonitor, Ambient: true}}, BackgroundSourceHost), "Nothing to stop; 2 background shells keep running."},
		{BackgroundOf([]BackgroundTask{{Kind: BackgroundAgent}, {Kind: BackgroundShell}, {Kind: "teammate"}}, BackgroundSourceHost), "Nothing to stop; 3 background tasks keep running (1 agent, 1 shell, 1 task)."},
	} {
		if got := (&NothingToStopError{Background: test.background}).Error(); got != test.want {
			t.Errorf("got %q, want %q", got, test.want)
		}
	}
}
