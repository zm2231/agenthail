package extension

import (
	"testing"
	"time"
)

func TestAGrantCannotChangeWhileSomethingActsOnIt(t *testing.T) {
	approvals := NewApprovals(t.TempDir())
	if err := approvals.Grant("tracker", Manifest{Label: "Tracker", Capabilities: []string{LedgerCapability}}); err != nil {
		t.Fatal(err)
	}
	if _, err := approvals.SetLedgers("tracker", []string{"repo:example.com/acme/alpha"}, nil); err != nil {
		t.Fatal(err)
	}
	release := approvals.Hold()
	revoked := make(chan error, 1)
	go func() {
		_, err := approvals.SetLedgers("tracker", nil, []string{"repo:example.com/acme/alpha"})
		revoked <- err
	}()
	select {
	case err := <-revoked:
		t.Fatalf("the grant was revoked while held: %v", err)
	case <-time.After(100 * time.Millisecond):
	}
	if grant, err := approvals.Granted("tracker"); err != nil || !grant.ReachesLedger("repo:example.com/acme/alpha") {
		t.Fatalf("while held the grant reads %+v %v", grant, err)
	}
	release()
	if err := <-revoked; err != nil {
		t.Fatal(err)
	}
	if grant, _ := approvals.Granted("tracker"); grant.ReachesLedger("repo:example.com/acme/alpha") {
		t.Fatal("the revocation was lost")
	}
}
