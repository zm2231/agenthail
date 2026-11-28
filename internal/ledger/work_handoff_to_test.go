package ledger_test

import (
	"testing"

	"github.com/zm2231/agenthail/internal/ledger"
)

func TestOnlyTheHolderHandsAnItemToAnotherSessionWhichThenHoldsIt(t *testing.T) {
	s := newStore(t)
	searchAsk(t, s)
	items(t, s, "add the index")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: "widget-W1"})
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkHandoff, ItemID: "widget-W1", SessionID: "bystander", Handoff: ledger.Handoff{To: "worker"}}, "only its assignee hands it off")
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkHandoff, ItemID: "widget-W1", Handoff: ledger.Handoff{To: "s1"}}, "you already hold widget-W1")
	handed := work(t, s, ledger.WorkRequest{Action: ledger.WorkHandoff, ItemID: "widget-W1", Handoff: ledger.Handoff{To: "worker"}})
	if handed.Item.State != ledger.WorkInProgress || handed.Item.Assignee != "worker" || handed.Item.Handoff != nil {
		t.Fatalf("handed = %+v, want in_progress held by worker with no handoff notes", handed.Item)
	}
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1", SessionID: "worker"})
}
