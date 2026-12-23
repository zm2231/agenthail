package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
)

const (
	networkSyncInterval  = 30 * time.Second
	networkRetryMin      = time.Minute
	networkRetryMax      = 30 * time.Minute
	networkRequestWindow = 20 * time.Second
)

var networkHostScopes = []string{"read", "control", registry.HostScope}

type networkState struct {
	mu       sync.Mutex
	fill     sync.Mutex
	paired   map[string][]string
	attempts map[string]networkAttempt
	removals sync.WaitGroup
	fillWake chan struct{}
	retryMin time.Duration
	// endpoint and addressOf stand in for Tailscale in tests.
	endpoint   func() (string, error)
	addressOf  func(host string) (string, error)
	beforePair func()
	committing func()
	removing   func()
}

type networkAttempt struct {
	next  time.Time
	delay time.Duration
}

type networkView struct {
	Self    string                   `json:"self"`
	Members []registry.NetworkMember `json:"members"`
	Paired  []string                 `json:"paired"`
}

type networkInvite struct {
	Kind    string                   `json:"kind"`
	Subject string                   `json:"subject"`
	Name    string                   `json:"name"`
	Scopes  []string                 `json:"scopes,omitempty"`
	Members []registry.NetworkMember `json:"members"`
}

type networkIntroduction struct {
	Host       networkHostAddress `json:"host"`
	PairingURL string             `json:"pairingUrl"`
}

type networkHostAddress struct {
	ID       string `json:"id"`
	Name     string `json:"name"`
	Endpoint string `json:"endpoint"`
	Address  string `json:"address"`
}

func (d *Daemon) registerNetworkAPI(mux *http.ServeMux, dashboard *dashboardServer) {
	mux.HandleFunc("/api/v1/network", d.removedHostAnswer(d.apiV1Guard(dashboard, "read", d.apiNetworkHandler)))
	mux.HandleFunc("/api/v1/network/invite", d.apiV1Guard(dashboard, "read", d.hostOnly(d.apiNetworkInviteHandler)))
	mux.HandleFunc("/api/v1/network/offer", d.apiV1Guard(dashboard, "read", d.hostOnly(d.apiNetworkOfferHandler)))
	mux.HandleFunc("/api/v1/network/introduce", d.apiV1Guard(dashboard, "read", d.apiNetworkIntroduceHandler))
}

// removedHostAnswer tells a computer whose token was signed out because the
// network removed it that it was removed, and nothing else.
func (d *Daemon) removedHostAnswer(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		hostID, revoked := d.Registry.RevokedHostToken(bearerToken(r))
		if !revoked || r.Method != http.MethodPost {
			next(w, r)
			return
		}
		member, found, err := d.Registry.NetworkMember(hostID)
		if err != nil || !found || member.Active() {
			next(w, r)
			return
		}
		writeDashboardJSON(w, http.StatusOK, networkView{Self: d.hostIdentity().ID, Members: []registry.NetworkMember{member}, Paired: []string{}})
	}
}

func (d *Daemon) seedNetwork() {
	if err := d.Registry.SeedNetwork(d.hostIdentity(), time.Now()); err != nil {
		d.log.Printf("network: %s", err)
	}
}

func (d *Daemon) localNetworkView() (networkView, error) {
	members, err := d.Registry.NetworkMembers()
	if err != nil {
		return networkView{}, err
	}
	paired, err := d.Registry.ListHosts()
	if err != nil {
		return networkView{}, err
	}
	view := networkView{Self: d.hostIdentity().ID, Members: members, Paired: []string{}}
	for _, host := range paired {
		view.Paired = append(view.Paired, host.ID)
	}
	return view, nil
}

func (d *Daemon) apiNetworkHandler(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
	case http.MethodPost:
		if _, err := d.boundHost(r.Context()); err != nil {
			writeActionResult(w, actionResult{}, err)
			return
		}
		var request struct {
			Members []registry.NetworkMember `json:"members"`
		}
		if err := decodeAPIV1JSON(w, r, &request, false); err != nil {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "A member list is required.")
			return
		}
		if err := d.mergeNetwork(request.Members); err != nil {
			writeAPIError(w, http.StatusBadRequest, "invalid_network", err.Error())
			return
		}
	default:
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET to read the network, or POST to merge a paired computer's copy.")
		return
	}
	view, err := d.localNetworkView()
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "network_failed", err.Error())
		return
	}
	writeDashboardJSON(w, http.StatusOK, view)
}

func (d *Daemon) mergeNetwork(members []registry.NetworkMember) error {
	taken, err := d.Registry.MergeNetworkMembers(members)
	if err != nil {
		return err
	}
	if len(taken) > 0 {
		d.applyNetwork(taken)
		d.wakeNetwork()
	}
	return nil
}

func (d *Daemon) markNetwork(subject, kind, name, state string) {
	member, err := d.Registry.MarkNetworkMember(subject, kind, name, state, d.hostIdentity().ID, time.Now())
	if err != nil {
		d.log.Printf("network %s: %s", subject, err)
		return
	}
	d.applyNetwork([]registry.NetworkMember{member})
	d.wakeNetwork()
}

func (d *Daemon) applyNetwork(changed []registry.NetworkMember) {
	self := d.hostIdentity().ID
	for _, member := range changed {
		if member.Active() {
			continue
		}
		switch member.Kind {
		case registry.NetworkHost:
			subject := member.Subject
			d.network.removals.Go(func() {
				if d.network.removing != nil {
					d.network.removing()
				}
				if subject == self {
					d.leaveNetwork()
					return
				}
				d.dropNetworkHost(subject)
			})
		case registry.NetworkDevice:
			id, _ := registry.NetworkDeviceID(member.Subject)
			revoked, err := d.Registry.RevokeNetworkDevice(id)
			if err != nil {
				d.log.Printf("network device %s: %s", id, err)
			}
			for _, device := range revoked {
				d.publishEvent("device.revoked", device, map[string]string{"id": device})
			}
		}
	}
}

func (d *Daemon) dropNetworkHost(hostID string) {
	d.federation.lifecycle.Lock()
	if d.networkActive(hostID) {
		d.federation.lifecycle.Unlock()
		return
	}
	after, err := d.unpairHostLocked(hostID)
	if err != nil {
		d.log.Printf("network: removing %s: %s", hostID, err)
	}
	revoked, err := d.Registry.RevokeHostDevices(hostID)
	d.federation.lifecycle.Unlock()
	if err != nil {
		d.log.Printf("network: signing out %s: %s", hostID, err)
	}
	if after != nil {
		after()
	}
	for _, device := range revoked {
		d.publishEvent("device.revoked", device, map[string]string{"id": device})
	}
}

// leaveNetwork runs when another member removed this computer: every
// pairing goes, without marking those computers removed for the others.
func (d *Daemon) leaveNetwork() {
	d.federation.lifecycle.Lock()
	if d.networkActive(d.hostIdentity().ID) {
		d.federation.lifecycle.Unlock()
		return
	}
	paired, err := d.Registry.ListHosts()
	if err != nil {
		d.federation.lifecycle.Unlock()
		d.log.Printf("network: leaving: %s", err)
		return
	}
	var cleanups []func()
	var revoked []string
	for _, record := range paired {
		after, err := d.unpairHostLocked(record.ID)
		if err != nil {
			d.log.Printf("network: removing %s: %s", record.Name, err)
		}
		if after != nil {
			cleanups = append(cleanups, after)
		}
		ids, err := d.Registry.RevokeHostDevices(record.ID)
		if err != nil {
			d.log.Printf("network: signing out %s: %s", record.Name, err)
		}
		revoked = append(revoked, ids...)
	}
	d.federation.lifecycle.Unlock()
	for _, after := range cleanups {
		after()
	}
	for _, device := range revoked {
		d.publishEvent("device.revoked", device, map[string]string{"id": device})
	}
}

func (d *Daemon) wakeNetwork() {
	d.federation.mu.Lock()
	defer d.federation.mu.Unlock()
	for _, host := range d.federation.hosts {
		select {
		case host.networkWake <- struct{}{}:
		default:
		}
	}
}

func (d *Daemon) runHostNetworkSync(ctx context.Context, host *pairedHost) {
	ticker := time.NewTicker(d.federation.networkSyncEvery)
	defer ticker.Stop()
	ticked := false
	for {
		if state, _ := host.status(); state == hostStateConnected || state == hostStateUnauthorized {
			d.syncNetworkHost(ctx, host)
		}
		if ticked {
			d.applyRecordedRemovals(host.record.ID)
		}
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			ticked = true
		case <-host.networkWake:
			ticked = false
		}
	}
}

// applyRecordedRemovals must run on the ticker only: a drop that fails
// attaches the host again, which restarts the loop that calls this.
func (d *Daemon) applyRecordedRemovals(hostID string) {
	for _, subject := range []string{hostID, d.hostIdentity().ID} {
		member, found, err := d.Registry.NetworkMember(subject)
		if err != nil {
			d.log.Printf("network member %s: %s", subject, err)
			continue
		}
		if found && !member.Active() {
			d.applyNetwork([]registry.NetworkMember{member})
		}
	}
}

func (d *Daemon) syncNetworkHost(ctx context.Context, host *pairedHost) {
	view, err := d.localNetworkView()
	if err != nil {
		d.log.Printf("network sync with %s: %s", host.record.Name, err)
		return
	}
	var remote networkView
	send, members := networkCall, view.Members
	if state, _ := host.status(); state == hostStateUnauthorized {
		send, members = removedNetworkCall, []registry.NetworkMember{}
	}
	if err := send(ctx, host.client, "/api/v1/network", map[string]any{"members": members}, &remote); err != nil {
		var status hosts.StatusError
		if !errors.As(err, &status) || status.Code != "unknown_route" {
			d.log.Printf("network sync with %s: %s", host.record.Name, err)
		}
		return
	}
	if remote.Self != host.record.ID {
		d.log.Printf("network sync with %s: it answered as %s", host.record.Name, remote.Self)
		return
	}
	if err := d.mergeNetwork(remote.Members); err != nil {
		d.log.Printf("network sync with %s: %s", host.record.Name, err)
		return
	}
	if state, _ := host.status(); state != hostStateConnected {
		return
	}
	d.network.mu.Lock()
	if d.network.paired == nil {
		d.network.paired = map[string][]string{}
	}
	d.network.paired[host.record.ID] = remote.Paired
	wake := d.network.fillWake
	d.network.mu.Unlock()
	select {
	case wake <- struct{}{}:
	default:
	}
}

// runNetworkFill pairs with missing members outside every host's loops:
// pairing takes federation.lifecycle, which a removal holds while it waits
// for the removed host's loops to end.
func (d *Daemon) runNetworkFill(ctx context.Context, wake <-chan struct{}) {
	for {
		select {
		case <-ctx.Done():
			return
		case <-wake:
			d.fillNetwork(ctx)
		}
	}
}

func removedNetworkCall(ctx context.Context, client *hosts.Client, _ string, request, answer any) error {
	payload, err := json.Marshal(request)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(ctx, networkRequestWindow)
	defer cancel()
	response, err := client.PostNetwork(ctx, payload)
	if err != nil {
		return err
	}
	body, err := hosts.ReadResponse(response)
	if err != nil {
		return err
	}
	return json.Unmarshal(body, answer)
}

func networkCall(ctx context.Context, client *hosts.Client, path string, request, answer any) error {
	payload, err := json.Marshal(request)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(ctx, networkRequestWindow)
	defer cancel()
	response, err := client.Do(ctx, http.MethodPost, path, nil, payload, http.Header{"Content-Type": {"application/json"}})
	if err != nil {
		return err
	}
	body, err := hosts.ReadResponse(response)
	if err != nil {
		return err
	}
	return json.Unmarshal(body, answer)
}

// fillNetwork pairs this computer with every member it is not yet paired
// with, through a computer that is, and gives each computer it is paired with
// a way back when that computer lacks one.
func (d *Daemon) fillNetwork(ctx context.Context) {
	if !d.network.fill.TryLock() {
		return
	}
	defer d.network.fill.Unlock()
	self := d.hostIdentity()
	members, err := d.Registry.NetworkMembers()
	if err != nil {
		return
	}
	pairedHosts, err := d.Registry.ListHosts()
	if err != nil {
		return
	}
	paired := map[string]registry.PairedHost{}
	for _, host := range pairedHosts {
		paired[host.ID] = host
	}
	d.network.mu.Lock()
	theirs := map[string][]string{}
	for id, list := range d.network.paired {
		theirs[id] = slices.Clone(list)
	}
	d.network.mu.Unlock()
	active := map[string]bool{}
	var removed []registry.NetworkMember
	for _, member := range members {
		if member.Kind != registry.NetworkHost {
			continue
		}
		if member.Active() {
			active[member.Subject] = true
			continue
		}
		if _, ok := paired[member.Subject]; ok || member.Subject == self.ID {
			removed = append(removed, member)
		}
	}
	if len(removed) > 0 {
		d.applyNetwork(removed)
	}
	if !active[self.ID] {
		return
	}
	for id, list := range theirs {
		host, ok := d.connectedHost(id)
		if !ok || !active[id] || slices.Contains(list, self.ID) || !d.networkDue("offer:"+id) {
			continue
		}
		d.networkTried("offer:"+id, d.offerReturnPairing(ctx, host))
	}
	for _, member := range members {
		if member.Kind != registry.NetworkHost || !member.Active() || member.Subject == self.ID {
			continue
		}
		if _, ok := paired[member.Subject]; ok || !d.networkDue("join:"+member.Subject) {
			continue
		}
		err := errors.New("no paired computer is paired with it yet")
		for id, list := range theirs {
			host, ok := d.connectedHost(id)
			if !ok || !slices.Contains(list, member.Subject) {
				continue
			}
			if err = d.joinThrough(ctx, host, member); err == nil {
				break
			}
		}
		d.networkTried("join:"+member.Subject, err)
	}
}

func (d *Daemon) connectedHost(id string) (*pairedHost, bool) {
	d.federation.mu.Lock()
	host, ok := d.federation.hosts[id]
	d.federation.mu.Unlock()
	if !ok {
		return nil, false
	}
	state, _ := host.status()
	return host, state == hostStateConnected
}

func (d *Daemon) networkDue(key string) bool {
	d.network.mu.Lock()
	defer d.network.mu.Unlock()
	attempt, ok := d.network.attempts[key]
	return !ok || !time.Now().Before(attempt.next)
}

func (d *Daemon) networkTried(key string, err error) {
	d.network.mu.Lock()
	defer d.network.mu.Unlock()
	if d.network.attempts == nil {
		d.network.attempts = map[string]networkAttempt{}
	}
	if err == nil {
		delete(d.network.attempts, key)
		return
	}
	attempt := d.network.attempts[key]
	floor := networkRetryMin
	if d.network.retryMin > 0 {
		floor = d.network.retryMin
	}
	attempt.delay = min(max(attempt.delay*2, floor), networkRetryMax)
	attempt.next = time.Now().Add(attempt.delay)
	d.network.attempts[key] = attempt
	d.log.Printf("network %s: %s", key, err)
}

func (d *Daemon) offerReturnPairing(ctx context.Context, host *pairedHost) error {
	identity := d.hostIdentity()
	pairing, err := d.Registry.CreateNetworkPairing(identity.Name, networkHostScopes, pairingLifetime, host.record.ID)
	if err != nil {
		return err
	}
	endpoint, err := d.networkEndpoint(nil)
	if err != nil {
		_, _ = d.Registry.CancelDevicePairing(pairing.ID)
		return err
	}
	var answer map[string]any
	if err := networkCall(ctx, host.client, "/api/v1/network/offer", map[string]string{"pairingUrl": pairingLink(endpoint, pairing, identity)}, &answer); err != nil {
		_, _ = d.Registry.CancelDevicePairing(pairing.ID)
		return err
	}
	return nil
}

func (d *Daemon) joinThrough(ctx context.Context, host *pairedHost, member registry.NetworkMember) error {
	var introduction networkIntroduction
	if err := networkCall(ctx, host.client, "/api/v1/network/introduce", map[string]string{"host": member.Subject}, &introduction); err != nil {
		return err
	}
	if introduction.Host.ID != member.Subject {
		return fmt.Errorf("%s introduced %s instead", host.record.Name, introduction.Host.ID)
	}
	link, err := hosts.ParsePairingLink(introduction.PairingURL)
	if err != nil {
		return err
	}
	return d.pairNetworkHost(ctx, link, introduction.Host.Address, member.Subject)
}

// pairNetworkHost pairs with a member through a link made for this computer,
// and keeps the pairing only if the link's computer is that member.
func (d *Daemon) pairNetworkHost(ctx context.Context, link hosts.PairingLink, address, hostID string) error {
	if err := hosts.CheckTailnetAddress(address); err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(ctx, hostPairTimeout)
	defer cancel()
	identity := d.hostIdentity()
	token, version, err := hosts.Pair(ctx, link, address, identity.Name, identity.ID, hosts.ClientOptions{RootCAs: d.federation.rootCAs, HostID: hostID})
	if err != nil {
		return err
	}
	if d.network.beforePair != nil {
		d.network.beforePair()
	}
	d.federation.lifecycle.Lock()
	if existing, err := d.Registry.Host(hostID); err == nil && existing.ID == hostID {
		d.federation.lifecycle.Unlock()
		d.discardPairing("", existing.Name, token, link.Endpoint, address)
		return nil
	}
	if !d.networkActive(identity.ID) || !d.networkActive(hostID) {
		d.federation.lifecycle.Unlock()
		return errors.New(d.discardPairing("left the network while pairing", version.HostName, token, link.Endpoint, address))
	}
	if d.network.committing != nil {
		d.network.committing()
	}
	record, err := d.Registry.AddHost(registry.PairedHost{ID: version.HostID, Name: d.freeHostName(version.HostName, version.HostID), Endpoint: link.Endpoint, Address: address, Token: token})
	if err != nil {
		d.federation.lifecycle.Unlock()
		return errors.New(d.discardPairing(err.Error(), version.HostName, token, link.Endpoint, address))
	}
	if err := d.attachHostLocked(record); err != nil {
		_, _ = d.Registry.RemoveHost(record.ID)
		d.federation.lifecycle.Unlock()
		return errors.New(d.discardPairing(err.Error(), version.HostName, token, link.Endpoint, address))
	}
	d.federation.lifecycle.Unlock()
	d.publishEvent("host.paired", record.ID, map[string]any{"id": record.ID, "name": record.Name})
	return nil
}

func (d *Daemon) apiNetworkOfferHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST to offer a pairing.")
		return
	}
	caller, err := d.boundHost(r.Context())
	if err != nil {
		writeActionResult(w, actionResult{}, err)
		return
	}
	var request struct {
		PairingURL string `json:"pairingUrl"`
	}
	if err := decodeAPIV1JSON(w, r, &request, false); err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "A pairing link is required.")
		return
	}
	if !d.networkActive(caller) {
		writeAPIError(w, http.StatusForbidden, "not_a_member", "That computer is not a member of this computer's network.")
		return
	}
	if existing, err := d.Registry.Host(caller); err == nil && existing.ID == caller {
		writeDashboardJSON(w, http.StatusOK, map[string]any{"ok": true, "paired": false})
		return
	}
	link, err := hosts.ParsePairingLink(request.PairingURL)
	if err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_pairing_link", err.Error())
		return
	}
	endpoint, _ := url.Parse(link.Endpoint)
	addressOf := tailnetAddress
	if d.network.addressOf != nil {
		addressOf = d.network.addressOf
	}
	address, err := addressOf(endpoint.Hostname())
	if err != nil {
		writeAPIError(w, http.StatusBadGateway, "address_unknown", err.Error())
		return
	}
	if err := d.pairNetworkHost(r.Context(), link, address, caller); err != nil {
		writeAPIError(w, http.StatusBadGateway, "pairing_failed", err.Error())
		return
	}
	writeDashboardJSON(w, http.StatusOK, map[string]any{"ok": true, "paired": true})
}

func (d *Daemon) networkActive(subject string) bool {
	member, found, err := d.Registry.NetworkMember(subject)
	return err == nil && found && member.Active()
}

// apiNetworkIntroduceHandler gets a paired computer to make a pairing link
// for the caller, a member computer or device, which then pairs with it
// directly. This is the one request that passes a member's request on to a
// third computer: it carries only the link back, never an action.
func (d *Daemon) apiNetworkIntroduceHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST to be introduced to a computer.")
		return
	}
	var request struct {
		Host string `json:"host"`
	}
	if err := decodeAPIV1JSON(w, r, &request, false); err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "A computer to be introduced to is required.")
		return
	}
	invite, err := d.networkInviteFor(r)
	if err != nil {
		writeActionResult(w, actionResult{}, err)
		return
	}
	record, err := d.Registry.Host(strings.TrimSpace(request.Host))
	if err != nil || !d.networkActive(record.ID) || record.ID == invite.Subject {
		writeAPIError(w, http.StatusNotFound, "not_a_member", "This computer is not paired with that member of its network.")
		return
	}
	host, connected := d.connectedHost(record.ID)
	if !connected {
		writeAPIError(w, http.StatusServiceUnavailable, "host_unreachable", record.Name+" can't be reached from "+d.hostIdentity().Name+" right now.")
		return
	}
	members, err := d.Registry.NetworkMembers()
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "network_failed", err.Error())
		return
	}
	invite.Members = members
	var answer struct {
		PairingURL string `json:"pairingUrl"`
	}
	if err := networkCall(r.Context(), host.client, "/api/v1/network/invite", invite, &answer); err != nil {
		writeAPIError(w, http.StatusBadGateway, "introduction_failed", record.Name+" would not make a pairing link: "+err.Error())
		return
	}
	writeDashboardJSON(w, http.StatusOK, networkIntroduction{Host: networkHostAddress{ID: record.ID, Name: record.Name, Endpoint: record.Endpoint, Address: record.Address}, PairingURL: answer.PairingURL})
}

func (d *Daemon) networkInviteFor(r *http.Request) (networkInvite, error) {
	principal, isDevice := r.Context().Value(apiHostPrincipalContextKey{}).(apiHostPrincipal)
	if isDevice && principal.host {
		if principal.hostID == "" || !d.networkActive(principal.hostID) {
			return networkInvite{}, actionFailed(http.StatusForbidden, "not_a_member", "That computer is not a member of this computer's network.")
		}
		return networkInvite{Kind: registry.NetworkHost, Subject: principal.hostID, Name: principal.hostName}, nil
	}
	deviceID, _ := r.Context().Value(actionPrincipalContextKey{}).(string)
	token, _ := r.Context().Value(apiDeviceTokenContextKey{}).(string)
	if !isDevice || token == "" || deviceID == "" {
		return networkInvite{}, actionFailed(http.StatusForbidden, "forbidden", "Only a paired device or computer joins the rest of the network.")
	}
	device, err := d.Registry.AuthenticateDevice(token, "read")
	if err != nil || device.ID != deviceID || device.Browser {
		return networkInvite{}, actionFailed(http.StatusForbidden, "forbidden", "Only a paired device or computer joins the rest of the network.")
	}
	networkID, err := d.Registry.EnsureDeviceNetworkID(device.ID)
	if err != nil {
		return networkInvite{}, actionFailed(http.StatusForbidden, "forbidden", err.Error())
	}
	subject := registry.DeviceSubject(networkID)
	member, added, err := d.Registry.JoinNetworkIfNew(subject, registry.NetworkDevice, device.Name, d.hostIdentity().ID, time.Now())
	if err != nil {
		return networkInvite{}, err
	}
	if !member.Active() {
		return networkInvite{}, actionFailed(http.StatusForbidden, "removed", "This device was removed from the network.")
	}
	if added {
		d.wakeNetwork()
	}
	scopes := slices.DeleteFunc(slices.Clone(device.Scopes), func(scope string) bool { return scope == registry.HostScope })
	return networkInvite{Kind: registry.NetworkDevice, Subject: subject, Name: device.Name, Scopes: scopes}, nil
}

func (d *Daemon) apiNetworkInviteHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST to ask for a pairing link.")
		return
	}
	caller, err := d.boundHost(r.Context())
	if err != nil {
		writeActionResult(w, actionResult{}, err)
		return
	}
	var invite networkInvite
	if err := decodeAPIV1JSON(w, r, &invite, false); err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "The invitation is invalid.")
		return
	}
	if err := d.mergeNetwork(invite.Members); err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_network", err.Error())
		return
	}
	if !d.networkActive(caller) {
		writeAPIError(w, http.StatusForbidden, "not_a_member", "The asking computer is not a member of this computer's network.")
		return
	}
	member, found, err := d.Registry.NetworkMember(invite.Subject)
	if err != nil || !found || !member.Active() || member.Kind != invite.Kind || invite.Subject == d.hostIdentity().ID {
		writeAPIError(w, http.StatusForbidden, "not_a_member", "That is not a member of this computer's network.")
		return
	}
	scopes := networkHostScopes
	if invite.Kind == registry.NetworkDevice {
		scopes = slices.DeleteFunc(slices.Clone(invite.Scopes), func(scope string) bool { return scope == registry.HostScope })
		if len(scopes) == 0 {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "A device joins with at least one scope.")
			return
		}
	}
	endpoint, err := d.networkEndpoint(r)
	if err != nil {
		writeAPIError(w, http.StatusConflict, "remote_access_required", err.Error())
		return
	}
	pairing, err := d.Registry.CreateNetworkPairing(invite.Name, scopes, pairingLifetime, invite.Subject)
	if err != nil {
		writeAPIError(w, http.StatusBadRequest, "pairing_failed", err.Error())
		return
	}
	writeDashboardJSON(w, http.StatusCreated, map[string]any{"pairingUrl": pairingLink(endpoint, pairing, d.hostIdentity())})
}

func pairingLink(endpoint string, pairing registry.DevicePairing, identity registry.HostIdentity) string {
	values := url.Values{}
	values.Set("endpoint", endpoint)
	values.Set("secret", pairing.Secret)
	values.Set("host", identity.ID)
	values.Set("name", identity.Name)
	for _, scope := range pairing.Scopes {
		values.Add("scope", scope)
	}
	return "agenthail://pair?" + values.Encode()
}

func (d *Daemon) networkEndpoint(r *http.Request) (string, error) {
	if d.network.endpoint != nil {
		return d.network.endpoint()
	}
	if r == nil {
		r = &http.Request{Host: "localhost", URL: &url.URL{Scheme: "http", Host: "localhost"}, Header: http.Header{}}
	}
	return pairingEndpoint(r)
}

func (d *Daemon) deviceNetworkID(deviceID string) string {
	devices, err := d.Registry.ListDevices(false)
	if err != nil {
		return ""
	}
	for _, device := range devices {
		if device.ID == deviceID {
			return device.NetworkID
		}
	}
	return ""
}

func (d *Daemon) freeHostName(name, hostID string) string {
	name = strings.ToLower(strings.TrimSpace(name))
	taken := name == d.hostIdentity().Name
	if held, err := d.Registry.Host(name); err == nil && held.ID != hostID {
		taken = true
	}
	if !taken || !registry.ValidHostID(hostID) {
		return name
	}
	suffix := "-" + hostID[1:7]
	return strings.TrimRight(name[:min(len(name), 63-len(suffix))], ".-") + suffix
}
