package cli

import (
	"context"
	"fmt"
	"io"
	"os"
	"strings"

	"github.com/zm2231/agenthail/internal/ledger"
)

const ledgerCheckUsage = `usage: agenthail ledger check <goal_id>
       agenthail ledger check-report <run> (--none | --missing "<breadth>" --in <utterance_id> ...)`

func (a *App) ledgerCheck(args []string) error {
	w, err := parseLedgerWrite(args)
	if err != nil {
		return err
	}
	if len(w.positional) != 2 {
		return fmt.Errorf("%s", ledgerCheckUsage)
	}
	ctx := context.Background()
	req := map[string]string{"goalId": w.positional[1]}
	if req["projectKey"], req["sessionId"], err = a.ledgerWriteContext(ctx, w); err != nil {
		return err
	}
	var result struct {
		GoalID string `json:"goalId"`
		Queued bool   `json:"queued"`
	}
	if err := a.ledgerPost(ctx, req["projectKey"], "/api/v1/ledger/check", req, &result); err != nil {
		return err
	}
	if w.bools["--json"] {
		return emit(result)
	}
	if result.Queued {
		fmt.Printf("intent ledger: %s queued for a narrowing check\n", result.GoalID)
	} else {
		fmt.Printf("intent ledger: %s is already being checked or queued\n", result.GoalID)
	}
	return nil
}

func (a *App) ledgerCheckReport(args []string) error {
	w, err := parseLedgerWrite(args)
	if err != nil {
		return err
	}
	missing, from := w.values["--missing"], w.values["--in"]
	if len(w.positional) != 2 || len(missing) != len(from) || w.bools["--none"] == (len(missing) > 0) {
		return fmt.Errorf("%s", ledgerCheckUsage)
	}
	token := checkToken(os.Stdin)
	if token == "" {
		return fmt.Errorf("check-report is the narrowing checker's own command; only the checker Agenthail started can report")
	}
	req := map[string]any{"run": w.positional[1], "token": token, "none": w.bools["--none"]}
	var omissions []ledger.Omission
	for i, breadth := range missing {
		omissions = append(omissions, ledger.Omission{Breadth: breadth, From: from[i]})
	}
	req["missing"] = omissions
	var outcome ledger.CheckOutcome
	if err := a.ledgerPost(context.Background(), "", "/api/v1/ledger/check-report", req, &outcome); err != nil {
		return err
	}
	if w.bools["--json"] {
		return emit(outcome)
	}
	if len(outcome.Cuts) == 0 {
		fmt.Printf("intent ledger: %s checked, nothing missing\n", outcome.GoalID)
		return nil
	}
	fmt.Printf("intent ledger: %s checked, pending cuts %s\n", outcome.GoalID, strings.Join(outcome.Cuts, ", "))
	return nil
}

func checkToken(stdin *os.File) string {
	if info, err := stdin.Stat(); err != nil || info.Mode()&os.ModeCharDevice != 0 {
		return ""
	}
	data, _ := io.ReadAll(io.LimitReader(stdin, 4096))
	return strings.TrimSpace(string(data))
}
