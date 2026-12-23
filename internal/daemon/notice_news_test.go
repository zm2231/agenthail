package daemon

import (
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestEveryBuiltNoticeIsReadAsANoticeWithNews(t *testing.T) {
	ask := registry.Ask{ID: "ask-1", SessionID: "w", Origin: registry.AskOriginAgent, Title: "Ship it?", Questions: []registry.AskQuestion{{Question: "Ship?", Options: []registry.AskOption{{ID: "y", Label: "Yes"}}, Default: "y"}}, Deadline: time.Now()}
	goal := &surface.GoalState{Objective: "Finish the board", Status: surface.GoalStatusBudgetLimited, Reason: "spent"}
	notices := map[string]string{
		"wait":              turnWaitNotice("@w", "@w", "t1", "pick a name", true, false),
		"wait reminder":     turnWaitNotice("@w", "@w", "t1", "pick a name", false, true),
		"prompt":            permissionNotice("@w", "@w", "ask-1", "Bash: make", true, time.Minute, false),
		"prompt reminder":   permissionNotice("@w", "@w", "ask-1", "Bash: make", false, time.Minute, true),
		"ask":               askNotice("@w asks: Ship it?", ask, "@w", true),
		"ask by command":    askNotice("@w asks: Ship it?", ask, "@w", false),
		"refused stop":      turnStopNotice("@w", "@w", &surface.TurnStop{Refused: true}),
		"error stop":        turnStopNotice("@w", "@w", &surface.TurnStop{Reason: "It failed."}),
		"default":           askDefaultMessage(ask),
		"unasked":           unaskedNotice,
		"goal":              "[agenthail] @w stopped working on its goal. " + goalStopNews(goal) + "\n" + goalResumeHow("@w", goal),
		"open work":         gateNotice([]ledger.GateResult{{ProjectKey: "p", Blocked: []string{"c1"}}}, "@lead"),
		"open work no lead": gateNotice([]ledger.GateResult{{ProjectKey: "p", Blocked: []string{"c1"}}}, ""),
	}
	for name, notice := range notices {
		if !strings.HasPrefix(notice, surface.NoticePrefix) && !strings.HasPrefix(notice, surface.LedgerNoticePrefix) {
			t.Errorf("%s: %q lost the prefix agents read it by", name, notice)
		}
		if surface.NoticeNews(notice) == "" {
			t.Errorf("%s: %q has no news for the person", name, notice)
		}
	}
}
