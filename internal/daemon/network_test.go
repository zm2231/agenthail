package daemon

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"slices"
	"sort"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

func networkNodes(t *testing.T, names ...string) []*federationNode {
	t.Helper()
	t.Setenv("HOME", t.TempDir())
	nodes := make([]*federationNode, 0, len(names))
	for _, name := range names {
		node := newFederationNode(t, name+"-session")
		if response := node.request(t, http.MethodPut, "/api/v1/host", map[string]string{"name": name}); response.Code != http.StatusOK {
			t.Fatalf("rename status=%d body=%s", response.Code, response.Body.String())
		}
		node.daemon.federation.networkSyncEvery = 50 * time.Millisecond
		node.daemon.network.retryMin = 50 * time.Millisecond
		node.daemon.network.addressOf = func(string) (string, error) { return "127.0.0.1", nil }
		node.serve(t, nil)
		nodes = append(nodes, node)
	}
	for _, node := range nodes {
		node.daemon.network.endpoint = func() (string, error) { return node.endpoint(), nil }
		node.start(t, testRoots(node.server))
	}
	return nodes
}

func pairedNames(t *testing.T, node *federationNode) []string {
	t.Helper()
	paired, err := node.reg.ListHosts()
	if err != nil {
		t.Fatal(err)
	}
	names := []string{}
	for _, host := range paired {
		names = append(names, host.Name)
	}
	sort.Strings(names)
	return names
}

func awaitPaired(t *testing.T, node *federationNode, want ...string) {
	t.Helper()
	sort.Strings(want)
	identity, _ := node.reg.HostIdentity()
	testkit.Eventually(t, identity.Name+" paired with "+join(want), 20*time.Second, func() bool {
		return slices.Equal(pairedNames(t, node), want)
	})
}

func join(names []string) string {
	out := ""
	for i, name := range names {
		if i > 0 {
			out += ", "
		}
		out += name
	}
	if out == "" {
		return "nothing"
	}
	return out
}

func activeTokens(t *testing.T, node *federationNode, hostName string) int {
	t.Helper()
	active, _ := tokensFor(t, node, hostName)
	return len(active)
}

func deviceRequest(t *testing.T, node *federationNode, method, target, token string, body any) *httptest.ResponseRecorder {
	t.Helper()
	encoded, _ := json.Marshal(body)
	request := httptest.NewRequest(method, target, bytes.NewReader(encoded))
	if token != "" {
		request.Header.Set("Authorization", "Bearer "+token)
	}
	response := httptest.NewRecorder()
	node.handler.ServeHTTP(response, request)
	return response
}

func TestAComputerThatPairsWithOneMemberIsPairedWithEveryMember(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo", "charlie")
	alpha, bravo, charlie := nodes[0], nodes[1], nodes[2]
	alpha.pair(t, bravo, "bravo")
	awaitPaired(t, bravo, "alpha")

	charlie.pair(t, alpha, "alpha")

	awaitPaired(t, alpha, "bravo", "charlie")
	awaitPaired(t, bravo, "alpha", "charlie")
	awaitPaired(t, charlie, "alpha", "bravo")
	for _, node := range nodes {
		members, err := node.reg.NetworkMembers()
		if err != nil {
			t.Fatal(err)
		}
		active := 0
		for _, member := range members {
			if member.Active() {
				active++
			}
		}
		if active != 3 {
			t.Fatalf("members=%+v, want the three computers", members)
		}
	}
}

func TestTwoNetworksMergeWhenOneOfEachPairs(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo", "charlie", "delta")
	alpha, bravo, charlie, delta := nodes[0], nodes[1], nodes[2], nodes[3]
	alpha.pair(t, bravo, "bravo")
	charlie.pair(t, delta, "delta")
	awaitPaired(t, bravo, "alpha")
	awaitPaired(t, delta, "charlie")

	bravo.pair(t, charlie, "charlie")

	awaitPaired(t, alpha, "bravo", "charlie", "delta")
	awaitPaired(t, bravo, "alpha", "charlie", "delta")
	awaitPaired(t, charlie, "alpha", "bravo", "delta")
	awaitPaired(t, delta, "alpha", "bravo", "charlie")
}

func TestRemovingAComputerOnOneMemberRemovesItEverywhere(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo", "charlie")
	alpha, bravo, charlie := nodes[0], nodes[1], nodes[2]
	alpha.pair(t, bravo, "bravo")
	charlie.pair(t, alpha, "alpha")
	awaitPaired(t, bravo, "alpha", "charlie")
	awaitPaired(t, charlie, "alpha", "bravo")

	if response := alpha.request(t, http.MethodDelete, "/api/v1/hosts", map[string]string{"host": "charlie"}); response.Code != http.StatusOK {
		t.Fatalf("remove status=%d body=%s", response.Code, response.Body.String())
	}

	awaitPaired(t, alpha, "bravo")
	awaitPaired(t, bravo, "alpha")
	testkit.Eventually(t, "charlie's tokens signed out on alpha and bravo", 20*time.Second, func() bool {
		return activeTokens(t, alpha, "charlie") == 0 && activeTokens(t, bravo, "charlie") == 0
	})
	time.Sleep(300 * time.Millisecond)
	if got := pairedNames(t, alpha); !slices.Equal(got, []string{"bravo"}) {
		t.Fatalf("alpha paired with %v after the removal settled; the network paired charlie again", got)
	}
}

func TestAMemberThatWasOffDuringARemovalAppliesItWhenItIsBack(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo", "charlie")
	alpha, bravo, charlie := nodes[0], nodes[1], nodes[2]
	alpha.pair(t, bravo, "bravo")
	charlie.pair(t, alpha, "alpha")
	awaitPaired(t, bravo, "alpha", "charlie")
	awaitPaired(t, alpha, "bravo", "charlie")

	bravo.cancel()
	bravo.daemon.stopFederation()
	bravo.gate.proxyDown.Store(true)
	if response := alpha.request(t, http.MethodDelete, "/api/v1/hosts", map[string]string{"host": "charlie"}); response.Code != http.StatusOK {
		t.Fatalf("remove status=%d body=%s", response.Code, response.Body.String())
	}
	awaitPaired(t, alpha, "bravo")
	time.Sleep(300 * time.Millisecond)
	if got := pairedNames(t, bravo); !slices.Equal(got, []string{"alpha", "charlie"}) {
		t.Fatalf("bravo, while off, paired with %v", got)
	}

	bravo.gate.proxyDown.Store(false)
	bravo.start(t, testRoots(bravo.server))

	awaitPaired(t, bravo, "alpha")
	testkit.Eventually(t, "charlie's token signed out on bravo", 20*time.Second, func() bool {
		return activeTokens(t, bravo, "charlie") == 0
	})
}

func pairDevice(t *testing.T, node *federationNode, name string) string {
	t.Helper()
	pairing, err := node.reg.CreateDevicePairing(name, []string{"read", "control"}, time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	_, token, err := node.reg.CompleteDevicePairing(pairing.Secret, name, "")
	if err != nil {
		t.Fatal(err)
	}
	return token
}

func networkIDOf(t *testing.T, node *federationNode, name string) (string, bool) {
	t.Helper()
	devices, err := node.reg.ListDevices(true)
	if err != nil {
		t.Fatal(err)
	}
	for _, device := range devices {
		if device.Name == name {
			return device.NetworkID, device.RevokedAt == ""
		}
	}
	return "", false
}

func TestAPhoneJoinsEveryComputerThroughOneAndIsSignedOutEverywhereFromAny(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo")
	alpha, bravo := nodes[0], nodes[1]
	alpha.pair(t, bravo, "bravo")
	awaitPaired(t, bravo, "alpha")
	phone := pairDevice(t, alpha, "phone")

	members := deviceRequest(t, alpha, http.MethodGet, "/api/v1/network", phone, nil)
	if members.Code != http.StatusOK {
		t.Fatalf("network status=%d body=%s", members.Code, members.Body.String())
	}
	var introduction networkIntroduction
	bravoID, _ := bravo.reg.HostIdentity()
	testkit.Eventually(t, "alpha introduces the phone to bravo", 20*time.Second, func() bool {
		response := deviceRequest(t, alpha, http.MethodPost, "/api/v1/network/introduce", phone, map[string]string{"host": bravoID.ID})
		return response.Code == http.StatusOK && json.Unmarshal(response.Body.Bytes(), &introduction) == nil
	})
	if introduction.Host.ID != bravoID.ID || introduction.Host.Address == "" || introduction.Host.Endpoint == "" {
		t.Fatalf("introduction=%+v", introduction)
	}
	link, err := hosts.ParsePairingLink(introduction.PairingURL)
	if err != nil {
		t.Fatal(err)
	}
	redeemed := deviceRequest(t, bravo, http.MethodPost, "/api/v1/pair", "", map[string]string{"secret": link.Secret, "name": "phone"})
	if redeemed.Code != http.StatusCreated {
		t.Fatalf("pair on bravo status=%d body=%s", redeemed.Code, redeemed.Body.String())
	}
	var completed struct {
		Device registry.Device `json:"device"`
		Token  string          `json:"token"`
	}
	if err := json.Unmarshal(redeemed.Body.Bytes(), &completed); err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(completed.Device.Scopes, []string{"control", "read"}) {
		t.Fatalf("scopes on bravo=%v, want the phone's own", completed.Device.Scopes)
	}
	alphaCopy, _ := networkIDOf(t, alpha, "phone")
	if alphaCopy == "" || completed.Device.NetworkID != alphaCopy {
		t.Fatalf("network ids alpha=%q bravo=%q, want one shared id", alphaCopy, completed.Device.NetworkID)
	}
	if again := deviceRequest(t, bravo, http.MethodPost, "/api/v1/pair", "", map[string]string{"secret": link.Secret, "name": "phone"}); again.Code == http.StatusCreated {
		t.Fatal("the link paired a second time")
	}

	if response := bravo.request(t, http.MethodDelete, "/api/v1/devices", map[string]string{"id": completed.Device.ID}); response.Code != http.StatusOK {
		t.Fatalf("revoke status=%d body=%s", response.Code, response.Body.String())
	}
	testkit.Eventually(t, "the phone signed out on alpha", 20*time.Second, func() bool {
		_, active := networkIDOf(t, alpha, "phone")
		return !active
	})
	if response := deviceRequest(t, alpha, http.MethodGet, "/api/v1/network", phone, nil); response.Code != http.StatusUnauthorized {
		t.Fatalf("revoked phone read the network: status=%d", response.Code)
	}
}

func TestOnlyAMemberComputerGetsALinkMadeAndOnlyForAMember(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo")
	alpha, bravo := nodes[0], nodes[1]
	alpha.pair(t, bravo, "bravo")
	awaitPaired(t, bravo, "alpha")
	phone := pairDevice(t, bravo, "phone")
	stranger := registry.NetworkMember{Subject: "h0123456789ab", Kind: registry.NetworkHost}

	if response := deviceRequest(t, bravo, http.MethodPost, "/api/v1/network/invite", phone, networkInvite{Kind: registry.NetworkHost, Subject: stranger.Subject}); response.Code != http.StatusForbidden {
		t.Fatalf("a phone asked bravo for a computer's link: status=%d body=%s", response.Code, response.Body.String())
	}
	bravoID, _ := bravo.reg.HostIdentity()
	host, ok := alpha.daemon.connectedHost(bravoID.ID)
	if !ok {
		t.Fatal("alpha is not connected to bravo")
	}
	var answer map[string]any
	err := networkCall(t.Context(), host.client, "/api/v1/network/invite", networkInvite{Kind: registry.NetworkHost, Subject: stranger.Subject, Name: "stranger"}, &answer)
	if err == nil {
		t.Fatalf("bravo made a link for a computer outside the network: %v", answer)
	}
	if response := deviceRequest(t, bravo, http.MethodPost, "/api/v1/network/offer", phone, map[string]string{"pairingUrl": "agenthail://pair?endpoint=https://example.com&secret=x"}); response.Code != http.StatusForbidden {
		t.Fatalf("a phone offered bravo a pairing: status=%d", response.Code)
	}
}

func TestAPairingMadeForOneComputerCannotBeRedeemedByAnother(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	node := newFederationNode(t)
	if _, err := node.reg.MarkNetworkMember("h0000000000b1", registry.NetworkHost, "bravo", registry.NetworkJoined, "h0000000000a1", time.Now()); err != nil {
		t.Fatal(err)
	}
	pairing, err := node.reg.CreateNetworkPairing("bravo", networkHostScopes, time.Minute, "h0000000000b1")
	if err != nil {
		t.Fatal(err)
	}
	if _, _, err := node.reg.CompleteDevicePairing(pairing.Secret, "mallory", "h0000000000c1"); err == nil {
		t.Fatal("another computer redeemed the pairing")
	}
	device, _, err := node.reg.CompleteDevicePairing(pairing.Secret, "bravo", "h0000000000b1")
	if err != nil {
		t.Fatalf("the named computer could not redeem it: %s", err)
	}
	if device.HostID != "h0000000000b1" || device.NetworkID != "" {
		t.Fatalf("device=%+v, want bound to its computer with no device network id", device)
	}
}

func TestALinkMadeForAMemberBeforeItWasRemovedDoesNotBringItBack(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	node := newFederationNode(t)
	const bravo, alpha = "h0000000000b1", "h0000000000a1"
	if _, err := node.reg.MarkNetworkMember(bravo, registry.NetworkHost, "bravo", registry.NetworkJoined, alpha, time.Now()); err != nil {
		t.Fatal(err)
	}
	pairing, err := node.reg.CreateNetworkPairing("bravo", networkHostScopes, time.Minute, bravo)
	if err != nil {
		t.Fatal(err)
	}
	removal := registry.NetworkMember{Subject: bravo, Kind: registry.NetworkHost, Name: "bravo", State: registry.NetworkRemoved, ChangedAt: time.Now().Add(time.Hour).UnixNano(), ChangedBy: alpha}
	if err := node.daemon.mergeNetwork([]registry.NetworkMember{removal}); err != nil {
		t.Fatal(err)
	}
	body, _ := json.Marshal(map[string]string{"secret": pairing.Secret, "name": "bravo", "hostId": bravo})
	response := httptest.NewRecorder()
	node.handler.ServeHTTP(response, httptest.NewRequest(http.MethodPost, "/api/v1/pair", bytes.NewReader(body)))
	if response.Code == http.StatusCreated {
		t.Fatalf("a removed member redeemed a link made for it before the removal: %s", response.Body.String())
	}
	if node.daemon.networkActive(bravo) {
		t.Fatal("redeeming a stale link brought the removed member back")
	}
}

func TestARemovedComputerLearnsItWasRemovedEvenIfItWasAway(t *testing.T) {
	for _, away := range []bool{false, true} {
		name := "online"
		if away {
			name = "away"
		}
		t.Run(name, func(t *testing.T) {
			nodes := networkNodes(t, "alpha", "bravo")
			alpha, bravo := nodes[0], nodes[1]
			alpha.pair(t, bravo, "bravo")
			awaitPaired(t, bravo, "alpha")
			if away {
				bravo.cancel()
				bravo.daemon.stopFederation()
				bravo.gate.proxyDown.Store(true)
			}

			if response := alpha.request(t, http.MethodDelete, "/api/v1/hosts", map[string]string{"host": "bravo"}); response.Code != http.StatusOK {
				t.Fatalf("remove status=%d body=%s", response.Code, response.Body.String())
			}
			awaitPaired(t, alpha)
			if away {
				time.Sleep(300 * time.Millisecond)
				if self, _, _ := bravo.reg.NetworkMember(mustHostID(t, bravo)); !self.Active() {
					t.Fatal("bravo heard of its removal while it was away")
				}
				bravo.gate.proxyDown.Store(false)
				bravo.start(t, testRoots(bravo.server))
			}

			awaitPaired(t, bravo)
			self, found, err := bravo.reg.NetworkMember(mustHostID(t, bravo))
			if err != nil || !found || self.Active() {
				t.Fatalf("bravo's own entry=%+v found=%v err=%v, want removed", self, found, err)
			}
		})
	}
}

func TestASignedOutComputerLearnsOnlyItsOwnRemoval(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo", "charlie")
	alpha, bravo, charlie := nodes[0], nodes[1], nodes[2]
	alpha.pair(t, bravo, "bravo")
	charlie.pair(t, alpha, "alpha")
	awaitPaired(t, charlie, "alpha", "bravo")
	record, err := charlie.reg.Host("alpha")
	if err != nil {
		t.Fatal(err)
	}
	charlie.cancel()
	charlie.daemon.stopFederation()
	if response := alpha.request(t, http.MethodDelete, "/api/v1/hosts", map[string]string{"host": "charlie"}); response.Code != http.StatusOK {
		t.Fatalf("remove status=%d body=%s", response.Code, response.Body.String())
	}
	awaitPaired(t, alpha, "bravo")
	testkit.Eventually(t, "charlie's token signed out on alpha", 20*time.Second, func() bool {
		return activeTokens(t, alpha, "charlie") == 0
	})

	forged := registry.NetworkMember{Subject: mustHostID(t, bravo), Kind: registry.NetworkHost, State: registry.NetworkRemoved, ChangedAt: time.Now().Add(time.Hour).UnixNano(), ChangedBy: mustHostID(t, charlie)}
	response := deviceRequest(t, alpha, http.MethodPost, "/api/v1/network", record.Token, map[string]any{"members": []registry.NetworkMember{forged}})
	var view networkView
	if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &view) != nil {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	if len(view.Members) != 1 || view.Members[0].Subject != mustHostID(t, charlie) || view.Members[0].Active() {
		t.Fatalf("a removed computer was shown %+v", view.Members)
	}
	if bravoEntry, _, _ := alpha.reg.NetworkMember(mustHostID(t, bravo)); !bravoEntry.Active() {
		t.Fatal("a removed computer's copy removed bravo")
	}
	if got := deviceRequest(t, alpha, http.MethodGet, "/api/v1/network", record.Token, nil); got.Code != http.StatusUnauthorized {
		t.Fatalf("a removed computer read the network: status=%d", got.Code)
	}
}

func TestRemovingAComputerWhileTheNetworkIsPairingDoesNotHang(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo", "charlie")
	alpha, bravo, charlie := nodes[0], nodes[1], nodes[2]
	alpha.pair(t, bravo, "bravo")
	awaitPaired(t, bravo, "alpha")
	held, release := make(chan struct{}), make(chan struct{})
	var once sync.Once
	charlie.daemon.network.beforePair = func() {
		once.Do(func() {
			close(held)
			<-release
		})
	}
	charlie.pair(t, alpha, "alpha")
	select {
	case <-held:
	case <-time.After(20 * time.Second):
		t.Fatal("charlie never started pairing with bravo")
	}

	removed := make(chan int, 1)
	go func() {
		removed <- charlie.request(t, http.MethodDelete, "/api/v1/hosts", map[string]string{"host": "alpha"}).Code
	}()
	select {
	case code := <-removed:
		if code != http.StatusOK {
			t.Fatalf("remove status=%d", code)
		}
	case <-time.After(10 * time.Second):
		close(release)
		t.Fatal("removing alpha hung while charlie was pairing with bravo")
	}
	close(release)
}

func TestAPairingInFlightWhenThisComputerIsRemovedIsNotKept(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo", "charlie")
	alpha, bravo, charlie := nodes[0], nodes[1], nodes[2]
	alpha.pair(t, bravo, "bravo")
	awaitPaired(t, bravo, "alpha")
	held, release := make(chan struct{}), make(chan struct{})
	var once sync.Once
	charlie.daemon.network.beforePair = func() {
		once.Do(func() {
			close(held)
			<-release
		})
	}
	charlie.pair(t, alpha, "alpha")
	select {
	case <-held:
	case <-time.After(20 * time.Second):
		t.Fatal("charlie never started pairing with bravo")
	}

	if response := alpha.request(t, http.MethodDelete, "/api/v1/hosts", map[string]string{"host": "charlie"}); response.Code != http.StatusOK {
		close(release)
		t.Fatalf("remove status=%d body=%s", response.Code, response.Body.String())
	}
	testkit.Eventually(t, "charlie learns it was removed and leaves", 20*time.Second, func() bool {
		self, _, _ := charlie.reg.NetworkMember(mustHostID(t, charlie))
		return !self.Active() && len(pairedNames(t, charlie)) == 0
	})
	close(release)

	time.Sleep(500 * time.Millisecond)
	if got := pairedNames(t, charlie); len(got) != 0 {
		t.Fatalf("charlie kept a pairing made while it was being removed: %v", got)
	}
	testkit.Eventually(t, "charlie holds no token on bravo", 20*time.Second, func() bool {
		return activeTokens(t, bravo, "charlie") == 0
	})
}

func TestLeavingTheNetworkWhileAPairingIsBeingSavedDropsThatPairingToo(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo", "charlie")
	alpha, bravo, charlie := nodes[0], nodes[1], nodes[2]
	alpha.pair(t, bravo, "bravo")
	awaitPaired(t, bravo, "alpha")
	held, release := make(chan struct{}), make(chan struct{})
	var once sync.Once
	charlie.daemon.network.committing = func() {
		once.Do(func() {
			close(held)
			<-release
		})
	}
	charlie.pair(t, alpha, "alpha")
	select {
	case <-held:
	case <-time.After(20 * time.Second):
		t.Fatal("charlie never started saving a pairing")
	}

	removal := registry.NetworkMember{Subject: mustHostID(t, charlie), Kind: registry.NetworkHost, Name: "charlie", State: registry.NetworkRemoved, ChangedAt: time.Now().Add(time.Hour).UnixNano(), ChangedBy: mustHostID(t, alpha)}
	if err := charlie.daemon.mergeNetwork([]registry.NetworkMember{removal}); err != nil {
		close(release)
		t.Fatal(err)
	}
	time.Sleep(200 * time.Millisecond)
	close(release)

	testkit.Eventually(t, "charlie keeps no pairing after leaving", 20*time.Second, func() bool {
		return len(pairedNames(t, charlie)) == 0
	})
	time.Sleep(300 * time.Millisecond)
	if got := pairedNames(t, charlie); len(got) != 0 {
		t.Fatalf("charlie paired with %v after leaving", got)
	}
}

func TestAMemberRemovedWhileAPairingWithItIsBeingSavedIsNotKept(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo", "charlie")
	alpha, bravo, charlie := nodes[0], nodes[1], nodes[2]
	alpha.pair(t, bravo, "bravo")
	awaitPaired(t, bravo, "alpha")
	held, release := make(chan struct{}), make(chan struct{})
	var once sync.Once
	charlie.daemon.network.committing = func() {
		once.Do(func() {
			close(held)
			<-release
		})
	}
	charlie.pair(t, alpha, "alpha")
	select {
	case <-held:
	case <-time.After(20 * time.Second):
		t.Fatal("charlie never started saving a pairing")
	}

	removal := registry.NetworkMember{Subject: mustHostID(t, bravo), Kind: registry.NetworkHost, Name: "bravo", State: registry.NetworkRemoved, ChangedAt: time.Now().Add(time.Hour).UnixNano(), ChangedBy: mustHostID(t, alpha)}
	if err := charlie.daemon.mergeNetwork([]registry.NetworkMember{removal}); err != nil {
		close(release)
		t.Fatal(err)
	}
	time.Sleep(200 * time.Millisecond)
	close(release)

	testkit.Eventually(t, "charlie keeps only alpha", 20*time.Second, func() bool {
		return slices.Equal(pairedNames(t, charlie), []string{"alpha"})
	})
	time.Sleep(300 * time.Millisecond)
	if got := pairedNames(t, charlie); !slices.Equal(got, []string{"alpha"}) {
		t.Fatalf("charlie paired with %v after bravo was removed", got)
	}
}

func TestAPairingTheNetworkRemovedIsDroppedOnTheNextSyncIfTheFirstTryMissedIt(t *testing.T) {
	nodes := networkNodes(t, "alpha", "bravo")
	alpha, bravo := nodes[0], nodes[1]
	alpha.pair(t, bravo, "bravo")
	awaitPaired(t, bravo, "alpha")
	removal := registry.NetworkMember{Subject: mustHostID(t, bravo), Kind: registry.NetworkHost, Name: "bravo", State: registry.NetworkRemoved, ChangedAt: time.Now().Add(time.Hour).UnixNano(), ChangedBy: mustHostID(t, alpha)}
	if _, err := alpha.reg.MergeNetworkMembers([]registry.NetworkMember{removal}); err != nil {
		t.Fatal(err)
	}

	awaitPaired(t, alpha)
	testkit.Eventually(t, "bravo's token signed out on alpha", 20*time.Second, func() bool {
		return activeTokens(t, alpha, "bravo") == 0
	})
}

func TestAStaleRemovalDoesNotUndoAPairingMadeAfterIt(t *testing.T) {
	for _, self := range []bool{false, true} {
		name := "of the other computer"
		if self {
			name = "of this computer"
		}
		t.Run(name, func(t *testing.T) {
			nodes := networkNodes(t, "alpha", "bravo")
			alpha, bravo := nodes[0], nodes[1]
			alpha.pair(t, bravo, "bravo")
			awaitPaired(t, bravo, "alpha")
			bravo.cancel()
			bravo.daemon.stopFederation()
			bravo.gate.proxyDown.Store(true)
			held, release := make(chan struct{}), make(chan struct{})
			var once sync.Once
			alpha.daemon.network.removing = func() {
				once.Do(func() {
					close(held)
					<-release
				})
			}
			subject, label := mustHostID(t, bravo), "bravo"
			if self {
				subject, label = mustHostID(t, alpha), "alpha"
			}
			removal := registry.NetworkMember{Subject: subject, Kind: registry.NetworkHost, Name: label, State: registry.NetworkRemoved, ChangedAt: time.Now().UnixNano(), ChangedBy: mustHostID(t, bravo)}
			if _, err := alpha.reg.MergeNetworkMembers([]registry.NetworkMember{removal}); err != nil {
				t.Fatal(err)
			}
			alpha.daemon.applyNetwork([]registry.NetworkMember{removal})
			select {
			case <-held:
			case <-time.After(20 * time.Second):
				t.Fatal("alpha never scheduled the removal")
			}
			alpha.daemon.markNetwork(subject, registry.NetworkHost, label, registry.NetworkJoined)
			close(release)

			time.Sleep(500 * time.Millisecond)
			if got := pairedNames(t, alpha); !slices.Equal(got, []string{"bravo"}) {
				t.Fatalf("alpha paired with %v; the stale removal undid the pairing", got)
			}
			if activeTokens(t, alpha, "bravo") == 0 {
				t.Fatal("the stale removal signed bravo out of alpha")
			}
		})
	}
}

func awaitHostState(t *testing.T, node *federationNode, hostID, want string) {
	t.Helper()
	testkit.Eventually(t, "host "+hostID+" shown as "+want, 20*time.Second, func() bool {
		host, ok := node.daemon.pairedHost(hostID)
		if !ok {
			return false
		}
		state, _ := host.status()
		return state == want
	})
}

func TestARecordedRemovalDropsThePairingWhateverTheOtherComputerAnswers(t *testing.T) {
	for _, answer := range []string{hostStateUnauthorized, hostStateUnreachable} {
		for _, removed := range []string{"bravo", "alpha"} {
			t.Run(answer+"/"+removed+" removed", func(t *testing.T) {
				nodes := networkNodes(t, "alpha", "bravo")
				alpha, bravo := nodes[0], nodes[1]
				alpha.pair(t, bravo, "bravo")
				awaitPaired(t, bravo, "alpha")
				alphaID, bravoID := mustHostID(t, alpha), mustHostID(t, bravo)
				bravo.cancel()
				bravo.daemon.stopFederation()
				if answer == hostStateUnauthorized {
					if _, err := bravo.reg.RevokeHostDevices(alphaID); err != nil {
						t.Fatal(err)
					}
				} else {
					bravo.gate.proxyDown.Store(true)
				}
				bravo.server.CloseClientConnections()
				awaitHostState(t, alpha, bravoID, answer)
				time.Sleep(300 * time.Millisecond)
				if got := pairedNames(t, alpha); !slices.Equal(got, []string{"bravo"}) {
					t.Fatalf("alpha paired with %v; it dropped a computer nobody removed", got)
				}

				subject := bravoID
				if removed == "alpha" {
					subject = alphaID
				}
				removal := registry.NetworkMember{Subject: subject, Kind: registry.NetworkHost, Name: removed, State: registry.NetworkRemoved, ChangedAt: time.Now().Add(time.Hour).UnixNano(), ChangedBy: alphaID}
				if _, err := alpha.reg.MergeNetworkMembers([]registry.NetworkMember{removal}); err != nil {
					t.Fatal(err)
				}

				awaitPaired(t, alpha)
				testkit.Eventually(t, "bravo's token signed out on alpha", 20*time.Second, func() bool {
					return activeTokens(t, alpha, "bravo") == 0
				})

				bravo.gate.proxyDown.Store(false)
				alpha.pair(t, bravo, "bravo")
				time.Sleep(300 * time.Millisecond)
				if got := pairedNames(t, alpha); !slices.Equal(got, []string{"bravo"}) {
					t.Fatalf("alpha paired with %v; the old removal undid a new pairing", got)
				}
			})
		}
	}
}
