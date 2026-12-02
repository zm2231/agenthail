package daemon

import (
	"bytes"
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"math/big"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/peerproc"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type pairingRoute struct {
	path    string
	handler http.HandlerFunc
	writes  []string
}

func (d *Daemon) pairingRoutes() []pairingRoute {
	return []pairingRoute{
		{"/api/v1/pairings", d.apiPairingsHandler, []string{http.MethodPost, http.MethodDelete}},
		{"/api/v1/devices", d.apiDevicesHandler, []string{http.MethodDelete}},
		{"/api/v1/hosts", d.apiHostsHandler, []string{http.MethodPost, http.MethodDelete}},
		{"/api/v1/host", d.apiHostSelfHandler, []string{http.MethodPut}},
		{"/api/v1/host/signing-key", d.apiHostSigningKeyHandler, []string{http.MethodPost}},
		{"/api/v1/dashboard/login-links", d.apiLoginLinksHandler, []string{http.MethodPost}},
	}
}

func (route pairingRoute) changes(r *http.Request) bool {
	return slices.Contains(route.writes, r.Method)
}

func (d *Daemon) pairingRoute(path string) (pairingRoute, bool) {
	for _, route := range d.pairingRoutes() {
		if route.path == path {
			return route, true
		}
	}
	return pairingRoute{}, false
}

// personPairing serves a pairing change over the dashboard API only to the
// person: a paired device, the dashboard in a browser, or a paired host
// vouching for its own person. The dashboard token does not count.
func (d *Daemon) personPairing(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		route, _ := d.pairingRoute(r.URL.Path)
		if route.changes(r) && !principalFromRequest(r).isThePerson() {
			writeAPIError(w, http.StatusForbidden, "person_only", pairingWrite.rule)
			return
		}
		next(w, r)
	}
}

type pairingChange struct {
	Method string          `json:"method"`
	Path   string          `json:"path"`
	Query  string          `json:"query,omitempty"`
	Body   json.RawMessage `json:"body,omitempty"`
	// Code makes each ask from outside every agent session its own, so a
	// second caller sending the same request cannot share the first's ask.
	Code string `json:"code,omitempty"`
	// ClaimHash is the sha256 of the secret only the asking caller holds,
	// which reads the answer: the result can carry a pairing link.
	ClaimHash string `json:"claimHash,omitempty"`
}

// localPairingHandler serves a pairing route on the local socket. A change
// from the signed Agenthail app runs as the person's; any other caller asks
// the person and the change runs only once they allow it.
func (d *Daemon) localPairingHandler(w http.ResponseWriter, r *http.Request) {
	route, found := d.pairingRoute(r.URL.Path)
	if !found {
		writeAPIError(w, http.StatusNotFound, "not_found", "No pairing route "+r.URL.Path+".")
		return
	}
	peer, ok := localPeer(w, r)
	if !ok {
		return
	}
	if !route.changes(r) {
		route.handler(w, r)
		return
	}
	if d.fromPersonApp(r) {
		route.handler(w, localPersonRequest(r))
		return
	}
	switch session := d.agentProcessSession(r.Context(), peer.PID); session {
	case "":
		if !d.pairFirstDevice(w, r, route) {
			d.askToPair(w, r, surface.PersonSessionID, peer)
		}
	case unnamedSession:
		d.refuseUnnamed(w, r, pairingWrite)
	default:
		d.askToPair(w, r, session, peer)
	}
}

func localPeer(w http.ResponseWriter, r *http.Request) (peerproc.Peer, bool) {
	peer, ok := r.Context().Value(mcpPeerKey{}).(peerproc.Peer)
	if !ok || peer.PID == 0 || peer.UID != os.Getuid() {
		writeAPIError(w, http.StatusForbidden, "person_only", "Agenthail could not name the process calling it.")
		return peerproc.Peer{}, false
	}
	return peer, true
}

// localPersonRequest marks a request the signed app made as the person's. A
// pairing link names the address it was asked at, so the request is made
// loopback's, as the person's own browser on this machine is.
func localPersonRequest(r *http.Request) *http.Request {
	return loopbackRequest(r.WithContext(context.WithValue(r.Context(), localPersonContextKey{}, true)))
}

func loopbackRequest(r *http.Request) *http.Request {
	r.Host = "localhost"
	r.Header.Del("X-Forwarded-Host")
	r.Header.Del("X-Forwarded-Proto")
	return r
}

// pairFirstDevice serves, once in a host's life, the change that pairs its
// first device: until something is paired, nobody could answer an ask. A
// host already paired with another routes its asks there instead.
func (d *Daemon) pairFirstDevice(w http.ResponseWriter, r *http.Request, route pairingRoute) bool {
	if !firstDeviceChange(r) {
		return false
	}
	d.firstDeviceMu.Lock()
	defer d.firstDeviceMu.Unlock()
	claimed, err := d.Registry.ClaimFirstDevice(time.Now())
	if err != nil {
		d.log.Printf("first device: %s", err)
		return false
	}
	if !claimed {
		return false
	}
	recorder := newActionRecorder()
	route.handler(recorder, loopbackRequest(r))
	reply := recorder.reply()
	if reply.Status < http.StatusOK || reply.Status >= http.StatusMultipleChoices {
		if err := d.Registry.ReleaseFirstDevice(); err != nil {
			d.log.Printf("first device: release: %s", err)
		}
	} else {
		host := d.hostIdentity().Name
		d.log.Printf("first device: %s %s served without asking on host %s", r.Method, r.URL.Path, host)
		d.tellPerson(r.Context(), "First device paired directly", samePersonMessage("The first device on "+host+" was paired directly, without asking, because nothing was paired here yet. If you did not pair it, remove it with agenthail devices."), "", "pairing.first_device")
	}
	reply.write(w)
	return true
}

func firstDeviceChange(r *http.Request) bool {
	if r.Method != http.MethodPost {
		return false
	}
	switch r.URL.Path {
	case "/api/v1/pairings", "/api/v1/dashboard/login-links", "/api/v1/hosts":
		return true
	}
	return false
}

func (d *Daemon) askToPair(w http.ResponseWriter, r *http.Request, sessionID string, peer peerproc.Peer) {
	body, err := io.ReadAll(io.LimitReader(r.Body, apiRequestBodyLimit))
	if err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "The request body could not be read.")
		return
	}
	request := pairingChange{Method: r.Method, Path: r.URL.Path, Query: r.URL.RawQuery}
	if len(bytes.TrimSpace(body)) > 0 {
		var canonical any
		if err := json.Unmarshal(body, &canonical); err != nil {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "The request body is not JSON.")
			return
		}
		if request.Body, err = json.Marshal(canonical); err != nil {
			writeAPIError(w, http.StatusInternalServerError, "internal_error", err.Error())
			return
		}
	}
	description, err := d.describePairing(request)
	if err != nil {
		writeActionResult(w, actionResult{}, err)
		return
	}
	outside := sessionID == surface.PersonSessionID
	var claim string
	if outside {
		if request.Code, err = matchCode(); err == nil {
			claim, err = randomHex(32)
		}
		sum := sha256.Sum256([]byte(claim))
		request.ClaimHash = hex.EncodeToString(sum[:])
		if err != nil {
			writeAPIError(w, http.StatusInternalServerError, "internal_error", err.Error())
			return
		}
		description = fmt.Sprintf("Code %s: %s. Asked by %s, outside every agent session", request.Code, description, callerProgram(peer))
	} else if _, err := d.awaitLocalSession(r.Context(), sessionID); err != nil {
		writeAPIError(w, http.StatusServiceUnavailable, "session_unknown", "Agenthail has not recorded the session this command runs in, so it cannot ask the person for it. Try again in a moment.")
		return
	}
	payload, err := json.Marshal(request)
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "internal_error", err.Error())
		return
	}
	ask, err := d.raiseApproval(sessionID, daemonapi.PersonActionPairing, payload, description, "")
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "registry_error", err.Error())
		return
	}
	if !outside {
		writeDashboardJSON(w, http.StatusAccepted, map[string]any{"askId": ask.ID, "description": description})
		return
	}
	writeDashboardJSON(w, http.StatusAccepted, map[string]any{"askId": ask.ID, "description": description, "code": request.Code, "claim": claim})
}

func callerProgram(peer peerproc.Peer) string {
	if path, err := peerproc.Executable(peer.PID); err == nil && strings.TrimSpace(path) != "" {
		return filepath.Base(path) + " (" + path + ")"
	}
	return "a command"
}

func matchCode() (string, error) {
	n, err := rand.Int(rand.Reader, big.NewInt(10000))
	if err != nil {
		return "", err
	}
	return fmt.Sprintf("%04d", n.Int64()), nil
}

func randomHex(size int) (string, error) {
	raw := make([]byte, size)
	if _, err := rand.Read(raw); err != nil {
		return "", err
	}
	return hex.EncodeToString(raw), nil
}

// The person reads this, not the agent's words, so an agent cannot label one
// pairing change as another. A change it cannot word cannot be asked for.
func (d *Daemon) describePairing(request pairingChange) (string, error) {
	var body struct {
		Name       string   `json:"name"`
		Scopes     []string `json:"scopes"`
		ID         string   `json:"id"`
		PairingURL string   `json:"pairingUrl"`
		Address    string   `json:"address"`
		Host       string   `json:"host"`
		Revoke     bool     `json:"revoke"`
		Remote     bool     `json:"remote"`
	}
	if len(request.Body) > 0 {
		if err := json.Unmarshal(request.Body, &body); err != nil {
			return "", invalidRequest("the request body does not fit " + request.Path + ": " + err.Error())
		}
	}
	query, err := url.ParseQuery(request.Query)
	if err != nil {
		return "", invalidRequest("the query is invalid: " + err.Error())
	}
	scopes := strings.Join(body.Scopes, ", ")
	switch request.Method + " " + request.Path {
	case "POST /api/v1/pairings":
		if slices.Contains(body.Scopes, registry.HostScope) {
			return fmt.Sprintf("Create a link that pairs another host with this one, with the scopes %s", scopes), nil
		}
		return fmt.Sprintf("Create a code that pairs a device named %q with this host, with the scopes %s", strings.TrimSpace(body.Name), scopes), nil
	case "DELETE /api/v1/pairings":
		return "Cancel pairing code " + query.Get("id"), nil
	case "DELETE /api/v1/devices":
		return "Remove the paired device " + d.deviceLabel(body.ID) + " from this host", nil
	case "POST /api/v1/hosts":
		link, err := hosts.ParsePairingLink(body.PairingURL)
		if err != nil {
			return "", invalidRequest(err.Error())
		}
		where := link.Endpoint
		if endpoint, err := url.Parse(link.Endpoint); err == nil && endpoint.Host != "" {
			where = endpoint.Host
		}
		description := "Pair this host with the host at " + where
		if address := strings.TrimSpace(body.Address); address != "" {
			description += ", reached at " + address
		}
		if name := strings.TrimSpace(body.Name); name != "" {
			description += fmt.Sprintf(", named %q here", name)
		}
		return description, nil
	case "DELETE /api/v1/hosts":
		return "Remove the paired host " + strings.TrimSpace(body.Host) + " and its sessions from this host", nil
	case "PUT /api/v1/host":
		return fmt.Sprintf("Rename this host to %q", strings.TrimSpace(body.Name)), nil
	case "POST /api/v1/host/signing-key":
		if body.Revoke {
			return "Replace this host's signing key and revoke the old one, so paired hosts stop accepting handovers it signed", nil
		}
		return "Replace this host's signing key", nil
	case "POST /api/v1/dashboard/login-links":
		if body.Remote {
			return "Create a one-time link that signs a browser in to this host's dashboard over remote access", nil
		}
		return "Create a one-time link that signs a browser in to this host's dashboard", nil
	}
	return "", invalidRequest(request.Method + " " + request.Path + " cannot be asked for.")
}

func (d *Daemon) deviceLabel(id string) string {
	id = strings.TrimSpace(id)
	devices, err := d.Registry.ListDevices(true)
	if err != nil {
		return id
	}
	for _, device := range devices {
		if device.ID == id && strings.TrimSpace(device.Name) != "" {
			return fmt.Sprintf("%q (%s)", device.Name, id)
		}
	}
	return id
}

// runPairingApproval runs the stored request as the person who allowed it,
// against the same handler the person's own terminal reaches.
func (d *Daemon) runPairingApproval(ctx context.Context, p principal, payload []byte) actionReply {
	var request pairingChange
	if err := json.Unmarshal(payload, &request); err != nil {
		return actionReply{Status: http.StatusInternalServerError, Body: []byte(err.Error())}
	}
	route, found := d.pairingRoute(request.Path)
	if !found {
		return actionReply{Status: http.StatusBadRequest, Body: []byte("no pairing route " + request.Path)}
	}
	target := request.Path
	if request.Query != "" {
		target += "?" + request.Query
	}
	httpRequest, err := http.NewRequestWithContext(p.context(ctx), request.Method, target, bytes.NewReader(request.Body))
	if err != nil {
		return actionReply{Status: http.StatusInternalServerError, Body: []byte(err.Error())}
	}
	httpRequest.Host = "localhost"
	recorder := newActionRecorder()
	route.handler(recorder, httpRequest)
	return recorder.reply()
}

// pairingResult hands the asker a link it was allowed to make whole, where a
// clipped body would cut it.
func pairingResult(reply actionReply) (string, bool) {
	var made struct {
		PairingURL string    `json:"pairingURL"`
		URL        string    `json:"url"`
		ExpiresAt  time.Time `json:"expiresAt"`
	}
	if json.Unmarshal(reply.Body, &made) != nil {
		return "", false
	}
	link := made.PairingURL
	if link == "" {
		link = made.URL
	}
	if link == "" {
		return "", false
	}
	return fmt.Sprintf("%s (works until %s)", link, made.ExpiresAt.Local().Format(time.Kitchen)), true
}
