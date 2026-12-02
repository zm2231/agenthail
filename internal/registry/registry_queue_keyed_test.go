package registry

import (
	"errors"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestCancelingByKeyOnlyWithdrawsAPendingItemAndRecordsWhy(t *testing.T) {
	r := openTestRegistry(t)
	for _, id := range []string{"pending", "inflight", "delivered"} {
		if err := r.RecordObservedSession(surface.Session{ID: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle}); err != nil {
			t.Fatal(err)
		}
		if _, err := r.QueueMessageWithKey(id, "notice for "+id, "key-"+id); err != nil {
			t.Fatal(err)
		}
	}
	claimed, err := r.ClaimNextMessage("inflight", time.Now())
	if err != nil || claimed == nil {
		t.Fatalf("claimed=%+v err=%v", claimed, err)
	}
	delivered, err := r.ClaimNextMessage("delivered", time.Now())
	if err != nil || delivered == nil {
		t.Fatalf("delivered=%+v err=%v", delivered, err)
	}
	if err := r.AckMessage(delivered.ID); err != nil {
		t.Fatal(err)
	}
	for key, want := range map[string]bool{"key-pending": true, "key-inflight": false, "key-delivered": false, "key-unknown": false, "": false} {
		if canceled, err := r.CancelPendingByKey(key); err != nil || canceled != want {
			t.Fatalf("%q: canceled=%v err=%v", key, canceled, err)
		}
	}
	if again, err := r.CancelPendingByKey("key-pending"); err != nil || again {
		t.Fatalf("a canceled item was canceled again: %v %v", again, err)
	}
	rows, err := r.ListQueue(true, nil)
	if err != nil {
		t.Fatal(err)
	}
	statuses := map[string]string{}
	for _, row := range rows {
		statuses[row.SessionID] = row.Status
	}
	if statuses["pending"] != "canceled" || statuses["inflight"] != "inflight" || statuses["delivered"] != "delivered" {
		t.Fatalf("statuses=%v", statuses)
	}
	history, err := r.ListHistory(0, "pending")
	if err != nil {
		t.Fatal(err)
	}
	found := false
	for _, entry := range history {
		found = found || entry.Kind == "canceled" && entry.Result == "no longer needed"
	}
	if !found {
		t.Fatalf("history=%+v", history)
	}
	for _, key := range []string{"key-pending", "key-delivered"} {
		if used, err := r.DeliveryKeyUsed(key); err != nil || !used {
			t.Fatalf("%s: used=%v err=%v", key, used, err)
		}
	}
}

func TestAWithdrawnOrCanceledNoticeKeepsItsSenderInTheHistory(t *testing.T) {
	r := openTestRegistry(t)
	if err := r.RecordObservedSession(surface.Session{ID: "lead", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle}); err != nil {
		t.Fatal(err)
	}
	notice := "[agenthail] @w is waiting on you: pick a name\nAnswer it: agenthail_send {\"target\":\"@w\"}"
	if _, err := r.QueueMessageWithOptions("lead", notice, "withdrawn", surface.SendOptions{SourceSessionID: surface.SystemSessionID}); err != nil {
		t.Fatal(err)
	}
	removed, err := r.QueueMessageWithOptions("lead", notice, "removed", surface.SendOptions{SourceSessionID: surface.SystemSessionID})
	if err != nil {
		t.Fatal(err)
	}
	if canceled, err := r.CancelPendingByKey("withdrawn"); err != nil || !canceled {
		t.Fatalf("canceled=%v err=%v", canceled, err)
	}
	if _, err := r.CancelMessage(removed); err != nil {
		t.Fatal(err)
	}
	if _, err := r.QueueMessageWithOptions("lead", notice, "cleared", surface.SendOptions{SourceSessionID: surface.SystemSessionID}); err != nil {
		t.Fatal(err)
	}
	if n, err := r.CancelMessagesForSession("lead", nil); err != nil || n != 1 {
		t.Fatalf("cleared %d: %v", n, err)
	}
	history, err := r.ListHistory(20, "lead")
	if err != nil {
		t.Fatal(err)
	}
	canceled := 0
	for _, entry := range history {
		if entry.Kind != "canceled" {
			continue
		}
		canceled++
		if entry.SourceSessionID != surface.SystemSessionID || surface.ShownMessage(entry.SourceSessionID, entry.Message) != "@w is waiting on you: pick a name" {
			t.Fatalf("a canceled notice reads %+v", entry)
		}
	}
	if canceled != 3 {
		t.Fatalf("history = %+v, want three canceled notices", history)
	}
}

func TestAnAgenthailNoticeStartsNothingInAnArchivedSession(t *testing.T) {
	r := openTestRegistry(t)
	for _, id := range []string{"live", "shelved"} {
		if err := r.RecordObservedSession(surface.Session{ID: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle}); err != nil {
			t.Fatal(err)
		}
	}
	if err := r.ArchiveSession("shelved", time.Now()); err != nil {
		t.Fatal(err)
	}
	if _, err := r.QueueAgenthailNotice("live", "[agenthail] Pull request #4 (Fix): checks failed: test.", "pr:live"); err != nil {
		t.Fatal(err)
	}
	if _, err := r.QueueAgenthailNotice("shelved", "[agenthail] Pull request #4 (Fix): checks failed: test.", "pr:shelved"); !errors.Is(err, ErrSessionArchived) {
		t.Fatalf("an archived session took Agenthail's notice: %v", err)
	}
	rows, err := r.ListQueue(true, nil)
	if err != nil {
		t.Fatal(err)
	}
	if len(rows) != 1 || rows[0].SessionID != "live" || rows[0].SourceSessionID != surface.SystemSessionID {
		t.Fatalf("queue = %+v, want only the live session's notice, from Agenthail", rows)
	}
}
