package daemon

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

func listedHosts(t *testing.T, node *federationNode) map[string]hostView {
	t.Helper()
	response := node.request(t, http.MethodGet, "/api/v1/hosts", nil)
	var listing struct {
		Hosts []hostView `json:"hosts"`
	}
	if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &listing) != nil {
		t.Fatalf("hosts status=%d body=%s", response.Code, response.Body.String())
	}
	views := map[string]hostView{}
	for _, view := range listing.Hosts {
		views[view.Name] = view
	}
	return views
}

func tokensFor(t *testing.T, node *federationNode, name string) (active, revoked []registry.Device) {
	t.Helper()
	devices, err := node.reg.ListDevices(true)
	if err != nil {
		t.Fatal(err)
	}
	for _, device := range devices {
		if device.Name != name {
			continue
		}
		if device.RevokedAt == "" {
			active = append(active, device)
		} else {
			revoked = append(revoked, device)
		}
	}
	return active, revoked
}

func relayLeg(t *testing.T, from *federationNode, target, source, message string) int64 {
	t.Helper()
	id, err := from.reg.QueueHostSend(registry.HostSend{SessionID: target, Message: message, Key: "relay:" + message, SourceSessionID: source, RelayHops: 1})
	if err != nil {
		t.Fatal(err)
	}
	return id
}

func awaitRelayLeg(t *testing.T, node *federationNode, target, message string) {
	t.Helper()
	testkit.Eventually(t, "relay leg "+message+" queued on "+target, 10*time.Second, func() bool {
		claimed, err := node.reg.ClaimNextMessage(target, time.Now())
		if err != nil || claimed == nil {
			return false
		}
		if ackErr := node.reg.AckMessage(claimed.ID); ackErr != nil {
			t.Fatal(ackErr)
		}
		return claimed.Message == message && claimed.RelayHops == 1
	})
}

func TestAnOldStylePairingIsNamedAndPairingAgainRepairsItInPlace(t *testing.T) {
	for _, test := range []struct {
		name   string
		scopes []string
		bound  bool
	}{
		{"without the host scope", []string{"read", "control"}, true},
		{"not bound to its host", []string{"read", "control", registry.HostScope}, false},
	} {
		t.Run(test.name, func(t *testing.T) {
			t.Setenv("HOME", t.TempDir())
			laptop := newFederationNode(t, "laptop-a")
			vps := newFederationNode(t, "vps-a")
			laptop.serve(t, nil)
			vps.serve(t, nil)
			roots := testRoots(laptop.server)
			laptop.start(t, roots)
			vps.start(t, roots)
			vpsRecord := laptop.pair(t, vps, "vps")
			laptopIdentity, _ := laptop.reg.HostIdentity()
			vpsIdentity, _ := vps.reg.HostIdentity()

			pairing, err := laptop.reg.CreateDevicePairing("Agenthail host", test.scopes, time.Minute)
			if err != nil {
				t.Fatal(err)
			}
			hostID := ""
			if test.bound {
				hostID = vpsIdentity.ID
			}
			_, oldToken, err := laptop.reg.CompleteDevicePairing(pairing.Secret, vpsIdentity.Name, hostID)
			if err != nil {
				t.Fatal(err)
			}
			laptopRecord, err := vps.reg.AddHost(registry.PairedHost{ID: laptopIdentity.ID, Name: "laptop", Endpoint: laptop.endpoint(), Address: laptop.address, Token: oldToken})
			if err != nil {
				t.Fatal(err)
			}
			if err := vps.daemon.attachHost(laptopRecord); err != nil {
				t.Fatal(err)
			}
			testkit.Eventually(t, "both mirrors", 10*time.Second, func() bool {
				return len(sessionsOf(laptop.snapshot(t), vpsRecord.ID)) == 1 && len(sessionsOf(vps.snapshot(t), laptopRecord.ID)) == 1
			})

			fix := hosts.Unproven("laptop")
			testkit.Eventually(t, "the host list names the old pairing", 10*time.Second, func() bool {
				return listedHosts(t, vps)["laptop"].Problem == fix
			})
			if problem := listedHosts(t, laptop)["vps"].Problem; problem != "" {
				t.Fatalf("the laptop's own pairing reports %q", problem)
			}

			refused := relayLeg(t, vps, "laptop-a", "vps-a", "before")
			testkit.Eventually(t, "the old pairing refuses the relay", 10*time.Second, func() bool {
				row, err := vps.reg.QueueItem(refused, nil)
				return err == nil && row.Status == "dead"
			})
			if err := vps.reg.SyncDeliveryAsks(time.Now()); err != nil {
				t.Fatal(err)
			}
			if asks, _ := vps.reg.OpenAsks(); slices.ContainsFunc(asks, func(ask registry.Ask) bool { return ask.Ref == fmt.Sprintf("queue:%d:dead", refused) }) {
				t.Fatalf("a refused relay asked someone: %+v", asks)
			}
			if problem := listedHosts(t, vps)["laptop"].Problem; problem != fix {
				t.Fatalf("the host list says %q, want the pairing to fix", problem)
			}
			relayLeg(t, laptop, "vps-a", "laptop-a", "outbound")
			awaitRelayLeg(t, vps, "vps-a", "outbound")

			if err := vps.reg.SetAlias("lap", "laptop-a"); err != nil {
				t.Fatal(err)
			}
			route := vps.request(t, http.MethodPost, "/api/v1/actions", map[string]any{"action": "relay-add", "fromId": "vps-a", "toId": hosts.Qualify(laptopIdentity.ID, "laptop-a")})
			if route.Code != http.StatusOK {
				t.Fatalf("relay-add status=%d body=%s", route.Code, route.Body.String())
			}
			routesBefore, _ := vps.reg.ListRoutes()
			store := ledger.NewStore(vps.reg.WriteDB(), vps.reg.ReadDB())
			if err := store.AssignOwner("repo:example", laptopIdentity.ID); err != nil {
				t.Fatal(err)
			}
			before, _ := vps.reg.Host(laptopIdentity.ID)

			response := vps.asPerson(t, http.MethodPost, "/api/v1/hosts", map[string]string{"pairingUrl": laptop.invite(t), "address": laptop.address})
			if response.Code != http.StatusOK || !strings.Contains(response.Body.String(), `"repaired":true`) || strings.Contains(response.Body.String(), "ahd_") {
				t.Fatalf("pair again status=%d body=%s", response.Code, response.Body.String())
			}

			after, err := vps.reg.Host(laptopIdentity.ID)
			if err != nil || after.Name != before.Name || after.CreatedAt != before.CreatedAt || after.CatalogEpoch != before.CatalogEpoch {
				t.Fatalf("host record before=%+v after=%+v err=%v", before, after, err)
			}
			if listed, _ := vps.reg.ListHosts(); len(listed) != 1 {
				t.Fatalf("pairing again duplicated the host: %+v", listed)
			}
			active, revoked := tokensFor(t, laptop, vpsIdentity.Name)
			if len(active) != 1 || !active[0].IsHost() || active[0].HostID != vpsIdentity.ID || len(revoked) != 1 {
				t.Fatalf("laptop tokens for vps active=%+v revoked=%+v", active, revoked)
			}
			testkit.Eventually(t, "the host list clears", 10*time.Second, func() bool {
				return listedHosts(t, vps)["laptop"].Problem == ""
			})
			if rows := sessionsOf(vps.snapshot(t), laptopIdentity.ID); len(rows) != 1 || rows[0].ID != hosts.Qualify(laptopIdentity.ID, "laptop-a") {
				t.Fatalf("mirrored rows after pairing again=%+v", rows)
			}
			if alias, _ := vps.reg.ReverseAlias("laptop-a"); alias != "lap" {
				t.Fatalf("alias after pairing again=%q", alias)
			}
			if routes, _ := vps.reg.ListRoutes(); len(routes) != 1 || len(routesBefore) != 1 || routes[0].ID != routesBefore[0].ID || routes[0].ToSession != "laptop-a" {
				t.Fatalf("routes before=%+v after=%+v", routesBefore, routes)
			}
			if owner, _, _ := store.Owner("repo:example"); owner != laptopIdentity.ID {
				t.Fatalf("ledger owner after pairing again=%q", owner)
			}

			if err := vps.reg.RetryMessage(refused); err != nil {
				t.Fatal(err)
			}
			awaitRelayLeg(t, laptop, "laptop-a", "before")
			relayLeg(t, vps, "laptop-a", "vps-a", "after")
			awaitRelayLeg(t, laptop, "laptop-a", "after")
			relayLeg(t, laptop, "vps-a", "laptop-a", "outbound again")
			awaitRelayLeg(t, vps, "vps-a", "outbound again")
		})
	}
}

func TestPairingAgainRefusesAnotherName(t *testing.T) {
	local, remote, record := pairedFederation(t)
	response := local.asPerson(t, http.MethodPost, "/api/v1/hosts", map[string]string{"pairingUrl": remote.invite(t), "address": remote.address, "name": "elsewhere"})
	if response.Code != http.StatusConflict || !strings.Contains(response.Body.String(), "already paired as "+record.Name) {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	localIdentity, _ := local.reg.HostIdentity()
	if active, _ := tokensFor(t, remote, localIdentity.Name); len(active) != 1 {
		t.Fatalf("the refused pairing left %d tokens on the host", len(active))
	}
}

func TestAHeldHostActionReplayedAfterPairingAgainDoesNotRunTwice(t *testing.T) {
	local, remote, record := pairedFederation(t)
	before, _ := local.daemon.pairedHost(record.ID)
	key := "held-across-pairing"
	request := []byte(`{"action":"interrupt","sessionId":"remote-a"}`)
	response, err := before.client.Do(t.Context(), http.MethodPost, "/api/v1/actions", nil, request, http.Header{actionIdempotencyHeader: []string{key}})
	if err != nil {
		t.Fatal(err)
	}
	response.Body.Close()
	if response.StatusCode != http.StatusOK || remote.fake.interrupts() != 1 {
		t.Fatalf("first send status=%d interrupts=%d", response.StatusCode, remote.fake.interrupts())
	}

	repaired := local.asPerson(t, http.MethodPost, "/api/v1/hosts", map[string]string{"pairingUrl": remote.invite(t), "address": remote.address})
	if repaired.Code != http.StatusOK || !strings.Contains(repaired.Body.String(), `"repaired":true`) {
		t.Fatalf("pair again status=%d body=%s", repaired.Code, repaired.Body.String())
	}
	after, _ := local.daemon.pairedHost(record.ID)
	if after == before {
		t.Fatal("pairing again kept the old host connection")
	}
	testkit.Eventually(t, "the host connects with its new pairing", 10*time.Second, func() bool {
		state, _ := after.status()
		return state == hostStateConnected
	})

	if _, err := local.reg.HoldHostAction(record.ID, key, "stop remote-a", request, true); err != nil {
		t.Fatal(err)
	}
	local.daemon.drainHostDeliveries(t.Context(), after)
	if held, err := local.reg.HostHeldActions(record.ID); err != nil || len(held) != 0 {
		t.Fatalf("held=%+v err=%v, want it settled", held, err)
	}
	if got := remote.fake.interrupts(); got != 1 {
		t.Fatalf("the replay under the new pairing ran the action again: interrupts=%d", got)
	}
}

func TestAKeyedActionFromAHostTokenThatNamesNoHostIsRefusedUntilPairedAgain(t *testing.T) {
	_, remote, _ := pairedFederation(t)
	pairing, err := remote.reg.CreateDevicePairing("Agenthail host", []string{"read", "control", registry.HostScope}, time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	_, token, err := remote.reg.CompleteDevicePairing(pairing.Secret, "old-laptop", "")
	if err != nil {
		t.Fatal(err)
	}
	request := httptest.NewRequest(http.MethodPost, "/api/v1/actions", strings.NewReader(`{"action":"interrupt","sessionId":"remote-a"}`))
	request.Header.Set("Authorization", "Bearer "+token)
	request.Header.Set(actionIdempotencyHeader, "from-an-old-pairing")
	response := httptest.NewRecorder()
	remote.handler.ServeHTTP(response, request)
	if response.Code != http.StatusForbidden || apiErrorCode(t, response) != hosts.UnprovenCode {
		t.Fatalf("status=%d body=%s, want the pairing to fix", response.Code, response.Body.String())
	}
	if got := remote.fake.interrupts(); got != 0 {
		t.Fatalf("the refused action ran: interrupts=%d", got)
	}
}
