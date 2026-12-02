package daemon

import (
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

var agentOnlyWords = []string{"agenthail_", "agenthail last", "agenthail send", "agenthail answer", "agenthail ask ", "agenthail ledger", "agenthail history", "agenthail requests", "agenthail goal", "agenthail read", "{", "}", "http://", "https://", "end_turn", "waitingOn", "--"}

func agentOnlyWord(news string) string {
	for _, word := range agentOnlyWords {
		if strings.Contains(news, word) {
			return word
		}
	}
	return ""
}

func TestEveryNoticeLiteralOpensWithWordsForThePerson(t *testing.T) {
	var paths []string
	for _, dir := range []string{".", "../registry", "../surface", "../ledger"} {
		if err := filepath.WalkDir(dir, func(path string, entry os.DirEntry, err error) error {
			if err == nil && !entry.IsDir() && strings.HasSuffix(path, ".go") && !strings.HasSuffix(path, "_test.go") {
				paths = append(paths, path)
			}
			return err
		}); err != nil {
			t.Fatal(err)
		}
	}
	found := 0
	for _, path := range paths {
		source, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		file, err := parser.ParseFile(token.NewFileSet(), path, source, 0)
		if err != nil {
			t.Fatal(err)
		}
		ast.Inspect(file, func(node ast.Node) bool {
			literal, ok := node.(*ast.BasicLit)
			if !ok || literal.Kind != token.STRING {
				return true
			}
			text, err := strconv.Unquote(literal.Value)
			if err != nil || !surface.IsAgenthailNotice(text) || strings.HasPrefix(text, "[agenthail delivery ") {
				return true
			}
			found++
			if word := agentOnlyWord(surface.NoticeNews(text)); word != "" {
				t.Errorf("%s: the first line of %q shows the person %q; put it on a later line", path, text, word)
			}
			return true
		})
	}
	if found < 25 {
		t.Fatalf("found %d notice literals; the scan lost its sources", found)
	}
}

func TestBuiltNoticesOpenWithWordsForThePerson(t *testing.T) {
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
		news := surface.NoticeNews(notice)
		if news == "" {
			t.Errorf("%s: %q has no news for the person", name, notice)
		}
		if word := agentOnlyWord(news); word != "" {
			t.Errorf("%s: the person sees %q in %q", name, word, news)
		}
	}
	if note := goalStopNews(goal); agentOnlyWord(note) != "" || strings.Contains(note, "\n") {
		t.Fatalf("the person's goal note carries the agent's command: %q", note)
	}
}
