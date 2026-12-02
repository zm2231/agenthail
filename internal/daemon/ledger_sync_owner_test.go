package daemon

import (
	"context"
	"encoding/json"
	"net"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/buildinfo"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func ownerOf(t *testing.T, node *federationNode) string {
	t.Helper()
	var owner string
	if err := node.reg.ReadDB().QueryRow(`SELECT owner_host_id FROM ledger_state WHERE project_key=?`, widgetKey).Scan(&owner); err != nil && !strings.Contains(err.Error(), "no rows") {
		t.Fatal(err)
	}
	return owner
}

func assignOwner(t *testing.T, mac *federationNode) (int, ledgerOwnerResponse, string) {
	t.Helper()
	code, body := ledgerRequest(t, mac, "/api/v1/ledger/owner", ledgerOwnerRequest{ProjectKey: widgetKey, Host: "vps"})
	var result ledgerOwnerResponse
	if code == http.StatusOK {
		if err := json.Unmarshal([]byte(body), &result); err != nil {
			t.Fatal(err)
		}
	}
	return code, result, body
}

func TestALocalFailureAfterTheClaimAbortsIt(t *testing.T) {
	mac, owner, _ := ledgerOnTwoHosts(t)
	capturePrompt(t, mac, "local-a", "p-before", "keep this")
	if _, err := mac.reg.WriteDB().Exec(`CREATE TRIGGER inject_owner_failure BEFORE INSERT ON ledger_state WHEN NEW.owner_host_id != '' BEGIN SELECT RAISE(ABORT, 'injected local failure'); END`); err != nil {
		t.Fatal(err)
	}
	if code, _, body := assignOwner(t, mac); code == http.StatusOK || !strings.Contains(body, "injected local failure") {
		t.Fatalf("assignment with a failing local commit: status=%d body=%s", code, body)
	}
	if _, pending := owner.daemon.ledgerClaims.lookup(widgetKey); pending {
		t.Fatal("the owner still holds the claim after the requester aborted it")
	}
	if got := ownerOf(t, owner); got != "" {
		t.Fatalf("the owner took the ledger without a confirm: %q", got)
	}
	if got := ownerOf(t, mac); got != "" {
		t.Fatalf("the requester kept an owner after its commit failed: %q", got)
	}

	if _, err := mac.reg.WriteDB().Exec(`DROP TRIGGER inject_owner_failure`); err != nil {
		t.Fatal(err)
	}
	if code, result, body := assignOwner(t, mac); code != http.StatusOK || !result.Confirmed {
		t.Fatalf("retry after the failure: status=%d body=%s", code, body)
	}
	sameLedgerOnBothHosts(t, widgetKey, mac, owner)
}

func TestALostConfirmStillLandsOnce(t *testing.T) {
	for name, loss := range map[string]int32{"answer lost after applying": confirmApplied, "confirm never arrived": confirmUnsent} {
		t.Run(name, func(t *testing.T) {
			mac, owner, _ := ledgerOnTwoHosts(t)
			before := capturePrompt(t, mac, "local-a", "p-before", "said before the move")
			owner.gate.confirmLoss.Store(loss)
			code, result, body := assignOwner(t, mac)
			if code != http.StatusOK || result.Confirmed || result.Pending == "" {
				t.Fatalf("assignment whose confirm was lost: status=%d body=%s", code, body)
			}
			after := capturePrompt(t, mac, "local-a", "p-after", "said after the move")
			testkit.Eventually(t, "the owner confirms through sync", 20*time.Second, func() bool {
				return ownerOf(t, owner) == owner.daemon.hostIdentity().ID
			})
			sameLedgerOnBothHosts(t, widgetKey, mac, owner)
			for _, ref := range []string{before, after} {
				if n := countEvents(t, owner.reg, ledger.EventUtterance, ref); n != 1 {
					t.Fatalf("%s landed %d times on the owner", ref, n)
				}
			}
		})
	}
}

// restartDaemon replaces node's daemon on the same port. A copy of the
// listening socket keeps the port bound through the stop, so no other process
// can take it; connections made meanwhile wait for the new daemon.
func restartDaemon(t *testing.T, node *federationNode) {
	t.Helper()
	tcp, ok := node.listener.(*net.TCPListener)
	if !ok {
		t.Fatalf("restartDaemon keeps a TCP listener's port; this node serves through %T", node.listener)
	}
	kept, err := tcp.File()
	if err != nil {
		t.Fatal(err)
	}
	node.stop()
	node.daemon = newTestDaemon(t, node.reg, []surface.Surface{node.fake})
	node.handler = node.daemon.dashboardHandler(&dashboardServer{token: dashboardTestToken})
	node.daemon.discoverCatalog(context.Background())
	listener, err := net.FileListener(kept)
	kept.Close()
	if err != nil {
		t.Fatal(err)
	}
	node.serve(t, listener)
}

func expireClaims(node *federationNode) {
	claims := &node.daemon.ledgerClaims
	claims.mu.Lock()
	defer claims.mu.Unlock()
	later := time.Now().Add(ledgerClaimTTL + time.Minute)
	claims.now = func() time.Time { return later }
}

func TestAClaimLostBeforeConfirmStillConvergesWhicheverSideHeldHistory(t *testing.T) {
	losses := map[string]func(t *testing.T, owner *federationNode){
		"owner restarts": func(t *testing.T, owner *federationNode) { restartDaemon(t, owner) },
		"claim expires":  func(t *testing.T, owner *federationNode) { expireClaims(owner) },
	}
	for lossName, lose := range losses {
		for _, holder := range []string{"requester", "owner"} {
			t.Run(lossName+", history on the "+holder, func(t *testing.T) {
				mac, owner, _ := ledgerOnTwoHosts(t)
				var history string
				if holder == "requester" {
					history = capturePrompt(t, mac, "local-a", "p-before", "said on the mac before the move")
					mustLedger(t, mac, "/api/v1/ledger/goal", ledgerGoalRequest{ProjectKey: widgetKey, SessionID: "local-a", Name: "Search"}, nil)
				} else {
					history = "claude-prompt:p-owner"
					store := ledger.NewStore(owner.reg.WriteDB(), owner.reg.ReadDB())
					if _, _, err := store.RecordUtterance(ledger.Utterance{ProjectKey: widgetKey, Ref: history, SpeakerID: "remote-a", Text: "said on the owner before the move", CapturedBy: ledger.CapturedByHook}); err != nil {
						t.Fatal(err)
					}
					if _, _, err := store.EnsureGoal(widgetKey, "Infra", "remote-a"); err != nil {
						t.Fatal(err)
					}
				}
				owner.gate.confirmBlocked.Store(true)
				if code, result, body := assignOwner(t, mac); code != http.StatusOK || result.Confirmed {
					t.Fatalf("assignment with confirms blocked: status=%d body=%s", code, body)
				}
				if _, pending := owner.daemon.ledgerClaims.lookup(widgetKey); !pending {
					t.Fatal("the owner holds no pending claim")
				}
				lose(t, owner)
				if _, pending := owner.daemon.ledgerClaims.lookup(widgetKey); pending {
					t.Fatal("the claim survived its loss")
				}
				if got := ownerOf(t, owner); got != "" {
					t.Fatalf("a pending claim became ownership: %q", got)
				}
				after := capturePrompt(t, mac, "local-a", "p-after", "said while unconfirmed")
				owner.gate.confirmBlocked.Store(false)
				testkit.Eventually(t, "the owner confirms through sync", 30*time.Second, func() bool {
					return ownerOf(t, owner) == owner.daemon.hostIdentity().ID
				})
				sameLedgerOnBothHosts(t, widgetKey, mac, owner)
				for _, ref := range []string{history, after} {
					if n := countEvents(t, owner.reg, ledger.EventUtterance, ref); n != 1 {
						t.Fatalf("%s landed %d times on the owner", ref, n)
					}
				}
				if got := ownerOf(t, mac); got != owner.daemon.hostIdentity().ID {
					t.Fatalf("the requester's owner is %q", got)
				}
			})
		}
	}
}

func TestALateConfirmTheOwnerRefusesReturnsTheProjectToLocal(t *testing.T) {
	mac, owner, record := ledgerOnTwoHosts(t)
	capturePrompt(t, mac, "local-a", "p-mac", "kept on the mac")
	mustLedger(t, mac, "/api/v1/ledger/goal", ledgerGoalRequest{ProjectKey: widgetKey, SessionID: "local-a", Name: "Search"}, nil)
	if _, _, err := ledger.NewStore(owner.reg.WriteDB(), owner.reg.ReadDB()).RecordUtterance(ledger.Utterance{ProjectKey: widgetKey, Ref: "claude-prompt:p-vps", SpeakerID: "remote-a", Text: "kept on the owner", CapturedBy: ledger.CapturedByHook}); err != nil {
		t.Fatal(err)
	}
	if err := ledger.NewStore(mac.reg.WriteDB(), mac.reg.ReadDB()).AssignOwner(widgetKey, record.ID); err != nil {
		t.Fatal(err)
	}
	host, ok := mac.daemon.pairedHost(record.ID)
	if !ok {
		t.Fatal("the owner is not paired")
	}
	mac.daemon.wakeLedgerSync(host)
	testkit.Eventually(t, "the requester takes its ledger back", 20*time.Second, func() bool {
		return ownerOf(t, mac) == ""
	})
	if got := ownerOf(t, owner); got != "" {
		t.Fatalf("the owner took a ledger it refused: %q", got)
	}
	capturePrompt(t, mac, "local-a", "p-local", "local again")
}

func TestAPendingClaimBlocksOthersOnlyUntilItExpires(t *testing.T) {
	now := time.Unix(0, 0)
	claims := ledgerClaims{now: func() time.Time { return now }}
	if _, ok := claims.reserve(widgetKey, "mac"); !ok {
		t.Fatal("first claim refused")
	}
	if holder, ok := claims.reserve(widgetKey, "laptop"); ok || holder.requester != "mac" {
		t.Fatalf("a second host claimed over a pending claim: %+v", holder)
	}
	if _, ok := claims.reserve(widgetKey, "mac"); !ok {
		t.Fatal("the same host could not renew its claim")
	}
	now = now.Add(ledgerClaimTTL)
	if _, ok := claims.lookup(widgetKey); ok {
		t.Fatal("an expired claim is still pending")
	}
	if _, ok := claims.reserve(widgetKey, "laptop"); !ok {
		t.Fatal("an expired claim still blocks another host")
	}
	claims.release(widgetKey, "mac")
	if claim, ok := claims.lookup(widgetKey); !ok || claim.requester != "laptop" {
		t.Fatal("one host released another host's claim")
	}
}

func TestAWriteAnOlderHostCannotReadNamesTheHostToUpdateAndLandsOnceItCan(t *testing.T) {
	newer := func(node *federationNode, path string) { node.gate.newerSender.Store(&path) }
	t.Run("claim", func(t *testing.T) {
		mac, owner, _ := ledgerOnTwoHostsBuilt(t, release("v0.2.171"), release("v0.2.170"))
		newer(owner, "/api/v1/ledger/sync/claim")
		if code, _, body := assignOwner(t, mac); code != http.StatusServiceUnavailable || !strings.Contains(body, "Update Agenthail on vps") || !strings.Contains(body, "addedByANewerHost") {
			t.Fatalf("a claim the owner cannot read: status=%d body=%s", code, body)
		}
		if got := ownerOf(t, mac); got != "" {
			t.Fatalf("the requester took an owner the claim never reached: %q", got)
		}
		owner.gate.newerSender.Store(nil)
		if code, result, body := assignOwner(t, mac); code != http.StatusOK || !result.Confirmed {
			t.Fatalf("the claim once the owner reads it: status=%d body=%s", code, body)
		}
	})
	t.Run("confirm held by sync", func(t *testing.T) {
		mac, owner, _ := ledgerOnTwoHostsBuilt(t, release("v0.2.171"), release("v0.2.170"))
		said := capturePrompt(t, mac, "local-a", "p-before", "said before the move")
		newer(owner, "/api/v1/ledger/sync/confirm")
		code, result, body := assignOwner(t, mac)
		if code != http.StatusOK || result.Confirmed || !strings.Contains(result.Pending, "update Agenthail on vps") {
			t.Fatalf("a confirm the owner cannot read: status=%d body=%s", code, body)
		}
		if got := ownerOf(t, owner); got != "" {
			t.Fatalf("the owner took the ledger from a confirm it refused: %q", got)
		}
		owner.gate.newerSender.Store(nil)
		testkit.Eventually(t, "the held confirm lands", 20*time.Second, func() bool {
			return ownerOf(t, owner) == owner.daemon.hostIdentity().ID
		})
		sameLedgerOnBothHosts(t, widgetKey, mac, owner)
		if n := countEvents(t, owner.reg, ledger.EventUtterance, said); n != 1 {
			t.Fatalf("%s landed %d times on the owner", said, n)
		}
	})
	t.Run("write behind a held confirm", func(t *testing.T) {
		mac, owner, _ := ledgerOnTwoHostsBuilt(t, release("v0.2.171"), release("v0.2.170"))
		newer(owner, "/api/v1/ledger/sync/confirm")
		if code, result, body := assignOwner(t, mac); code != http.StatusOK || result.Confirmed {
			t.Fatalf("a confirm the owner cannot read: status=%d body=%s", code, body)
		}
		add := ledger.WorkRequest{ProjectKey: widgetKey, SessionID: "local-a", Action: ledger.WorkAdd, Text: "fix the flag"}
		if code, body := ledgerRequest(t, mac, "/api/v1/ledger/work", add); code != http.StatusServiceUnavailable || !strings.Contains(body, "Update Agenthail on vps") || !strings.Contains(body, ledgerOwnerOutdatedCode) {
			t.Fatalf("a write behind a confirm the owner cannot read: status=%d body=%s", code, body)
		}
		owner.gate.newerSender.Store(nil)
		var added ledger.WorkResult
		mustLedger(t, mac, "/api/v1/ledger/work", add, &added)
		if added.Item.Text != "fix the flag" || ownerOf(t, owner) != owner.daemon.hostIdentity().ID {
			t.Fatalf("the write once the owner reads the confirm: %+v owner=%q", added, ownerOf(t, owner))
		}
		sameLedgerOnBothHosts(t, widgetKey, mac, owner)
	})
	t.Run("an owner that is not older", func(t *testing.T) {
		for name, ownerBuild := range map[string]buildinfo.Identity{"same release": release("v0.2.171"), "newer release": release("v0.2.172"), "unnamed build": {}} {
			t.Run(name, func(t *testing.T) {
				mac, owner, _ := ledgerOnTwoHostsBuilt(t, release("v0.2.171"), ownerBuild)
				newer(owner, "/api/v1/ledger/sync/claim")
				if code, _, body := assignOwner(t, mac); code != http.StatusBadRequest || strings.Contains(body, ledgerOwnerOutdatedCode) || !strings.Contains(body, "this host runs v0.2.171") {
					t.Fatalf("a claim an owner that is not older refuses: status=%d body=%s", code, body)
				}
				newer(owner, "/api/v1/ledger/sync/confirm")
				if code, _, body := assignOwner(t, mac); code != http.StatusBadRequest || strings.Contains(body, ledgerOwnerOutdatedCode) || !strings.Contains(body, "this host runs v0.2.171") || !strings.Contains(body, "keeps the ledger") {
					t.Fatalf("a confirm an owner that is not older refuses: status=%d body=%s", code, body)
				}
				if ownerOf(t, mac) != "" || ownerOf(t, owner) != "" {
					t.Fatalf("an owner kept after a refused confirm: mac=%q owner=%q", ownerOf(t, mac), ownerOf(t, owner))
				}
				if _, pending := owner.daemon.ledgerClaims.lookup(widgetKey); pending {
					t.Fatal("the owner still holds the claim after a refused confirm")
				}
				owner.gate.newerSender.Store(nil)
				if code, result, body := assignOwner(t, mac); code != http.StatusOK || !result.Confirmed {
					t.Fatalf("assignment: status=%d body=%s", code, body)
				}
				add := ledger.WorkRequest{ProjectKey: widgetKey, SessionID: "local-a", Action: ledger.WorkAdd, Text: "fix the flag"}
				newer(owner, "/api/v1/ledger/work")
				code, body := ledgerRequest(t, mac, "/api/v1/ledger/work", add)
				if code != http.StatusBadRequest || strings.Contains(body, ledgerOwnerOutdatedCode) || !strings.Contains(body, "addedByANewerHost") || !strings.Contains(body, "this host runs v0.2.171") {
					t.Fatalf("a write an owner that is not older refuses: status=%d body=%s", code, body)
				}
			})
		}
	})
	t.Run("proxied write", func(t *testing.T) {
		mac, owner, _ := ledgerOnTwoHostsBuilt(t, release("v0.2.171"), release("v0.2.170"))
		if code, result, body := assignOwner(t, mac); code != http.StatusOK || !result.Confirmed {
			t.Fatalf("assignment: status=%d body=%s", code, body)
		}
		add := ledger.WorkRequest{ProjectKey: widgetKey, SessionID: "local-a", Action: ledger.WorkAdd, Text: "fix the flag"}
		newer(owner, "/api/v1/ledger/work")
		if code, body := ledgerRequest(t, mac, "/api/v1/ledger/work", add); code != http.StatusServiceUnavailable || !strings.Contains(body, "Update Agenthail on vps") || !strings.Contains(body, ledgerOwnerOutdatedCode) {
			t.Fatalf("a write the owner cannot read: status=%d body=%s", code, body)
		}
		owner.gate.newerSender.Store(nil)
		var added ledger.WorkResult
		mustLedger(t, mac, "/api/v1/ledger/work", add, &added)
		if added.Item.Text != "fix the flag" {
			t.Fatalf("the write once the owner reads it: %+v", added)
		}
		sameLedgerOnBothHosts(t, widgetKey, mac, owner)
	})
}
