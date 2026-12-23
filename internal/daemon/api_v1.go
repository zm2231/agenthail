package daemon

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/apitime"
	"github.com/zm2231/agenthail/internal/buildinfo"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/httpdrain"
	"github.com/zm2231/agenthail/internal/notify"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/sse"
)

type apiDeviceTokenContextKey struct{}

type apiHostPrincipalContextKey struct{}

type apiDashboardBearerContextKey struct{}

// dashboardBearer reports whether the request presented the local dashboard
// token, which only this machine's CLI holds.
func dashboardBearer(ctx context.Context) bool {
	bearer, _ := ctx.Value(apiDashboardBearerContextKey{}).(bool)
	return bearer
}

type apiHostPrincipal struct {
	host     bool
	hostID   string
	hostName string
}

// catalogMirror reports whether the request comes from a paired host, which
// mirrors every catalog row rather than the session list.
func catalogMirror(ctx context.Context) bool {
	principal, _ := ctx.Value(apiHostPrincipalContextKey{}).(apiHostPrincipal)
	return principal.host
}

// requestingHost is the host a paired host's token was issued to, and whether
// the request came from a paired host at all.
func requestingHost(ctx context.Context) (string, bool) {
	principal, _ := ctx.Value(apiHostPrincipalContextKey{}).(apiHostPrincipal)
	return principal.hostID, principal.host
}

// boundHost is the paired host a host-only request speaks for. Every
// host-only path refuses a device token that names no host with the same fix.
func (d *Daemon) boundHost(ctx context.Context) (string, error) {
	principal, device := ctx.Value(apiHostPrincipalContextKey{}).(apiHostPrincipal)
	if principal.host && principal.hostID != "" {
		return principal.hostID, nil
	}
	if !device {
		return "", actionFailed(http.StatusForbidden, "forbidden", "Only a paired host can make this request.")
	}
	return "", actionFailed(http.StatusForbidden, hosts.UnprovenCode, hosts.Unproven(d.hostIdentity().Name))
}

func (d *Daemon) hostOnly(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if _, err := d.boundHost(r.Context()); err != nil {
			writeActionResult(w, actionResult{}, err)
			return
		}
		next(w, r)
	}
}

// requestingHostName is the device name a paired host registered with, its
// host name at pairing time.
func requestingHostName(ctx context.Context) string {
	principal, _ := ctx.Value(apiHostPrincipalContextKey{}).(apiHostPrincipal)
	return principal.hostName
}

const (
	apiProtocolVersion  = 2
	apiProtocolMinimum  = 1
	pairingLifetime     = 5 * time.Minute
	apiRequestBodyLimit = 140 << 10
	apiErrorBodyLimit   = 8 << 10
)

type apiVersionResponse struct {
	Protocol          int                `json:"protocol"`
	MinimumProtocol   int                `json:"minimumProtocol"`
	MaximumProtocol   int                `json:"maximumProtocol"`
	MinimumFederation int                `json:"minimumFederation"`
	MaximumFederation int                `json:"maximumFederation"`
	Authentication    string             `json:"authentication"`
	EventTransport    string             `json:"eventTransport"`
	PushRelayURL      string             `json:"pushRelayUrl"`
	HostID            string             `json:"hostId"`
	HostName          string             `json:"hostName"`
	Simulators        *bool              `json:"simulators,omitempty"`
	SigningKeys       []hosts.SigningKey `json:"signingKeys,omitempty"`
	buildinfo.Identity
}

func (d *Daemon) registerAPIV1(mux *http.ServeMux, dashboard *dashboardServer) {
	d.registerVoiceAPI(mux, dashboard)
	d.registerHostAPI(mux, dashboard)
	d.registerNetworkAPI(mux, dashboard)
	d.registerSigninAPI(mux, dashboard)
	d.registerPermissionsAPI(mux, dashboard)
	d.registerWebPushAPI(mux, dashboard)
	d.registerMoveAPI(mux, dashboard)
	d.registerCoordinatorRelaysAPI(mux, dashboard)
	d.registerDecisionsAPI(mux, dashboard)
	d.registerUIAPI(mux, dashboard)
	d.registerLedgerRoutes(mux, dashboard)
	d.registerScopeAPI(mux, dashboard)
	d.registerExtensionRoutes(mux, dashboard)
	mux.HandleFunc("POST /api/v1/web-session", d.apiV1Guard(dashboard, "read", d.apiWebSessionHandler(dashboard)))
	d.registerSimulatorRoutes(mux, dashboard)
	d.registerGitHubReadRoutes(mux, dashboard)
	mux.HandleFunc(daemonapi.MCPClaimPath, d.apiV1Guard(dashboard, "control", d.apiMCPClaimHandler))
	mux.HandleFunc("/api/v1/version", d.apiV1Guard(dashboard, "read", d.apiVersionHandler))
	mux.HandleFunc("/api/v1/snapshot", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(func(w http.ResponseWriter, r *http.Request) { d.dashboardStateCached(dashboard, w, r) })))
	mux.HandleFunc("POST /api/v1/projects/{id}/brief", d.apiV1Guard(dashboard, "control", d.apiProjectBriefHandler))
	mux.HandleFunc(projectTilesPath, d.apiV1Guard(dashboard, "control", d.projectTilesHandler))
	mux.HandleFunc("/api/v1/projects/activity", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(func(w http.ResponseWriter, r *http.Request) { d.projectActivityHandler(dashboard, w, r) })))
	mux.HandleFunc("/api/v1/events", d.apiV1Guard(dashboard, "read", d.recordDeviceStream("events", d.apiEventsHandler)))
	mux.HandleFunc(hostTasksPath, d.apiV1Guard(dashboard, "read", d.hostOnly(d.apiHostTasksHandler)))
	mux.HandleFunc("/api/v1/catalog-events", d.apiV1Guard(dashboard, "read", d.recordDeviceStream("catalog-events", d.apiCatalogStreamHandler)))
	mux.HandleFunc("/api/v1/session", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("id", d.dashboardSessionHandler))))
	mux.HandleFunc("/api/v1/session-metadata", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("id", d.dashboardSessionMetadataHandler))))
	mux.HandleFunc("/api/v1/session-commands", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("id", d.sessionCommandsHandler))))
	mux.HandleFunc("/api/v1/session-stream", d.apiV1Guard(dashboard, "read", d.recordDeviceStream("session-stream", d.hostRouted("id", d.apiSessionStreamHandler))))
	mux.HandleFunc("/api/v1/session-attachment", d.apiV1Guard(dashboard, "read", d.hostRouted("sessionId", d.apiSessionAttachmentHandler)))
	mux.HandleFunc("/api/v1/session-view", d.apiV1Guard(dashboard, "read", d.hostRouted("sessionId", d.apiSessionViewHandler)))
	mux.HandleFunc("/api/v1/session-view/call", d.apiV1Guard(dashboard, "read", d.hostRouted("sessionId", d.apiSessionViewCallHandler)))
	mux.HandleFunc("/api/v1/session-view/pin", d.apiV1Guard(dashboard, "control", d.hostRouted("sessionId", d.apiSessionViewPinHandler)))
	mux.HandleFunc("/api/v1/uploads", d.apiV1Guard(dashboard, "control", d.hostRouted("sessionId", d.apiUploadHandler)))
	mux.HandleFunc("/api/v1/session-stream-body", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("id", d.sessionStreamBodyHandler))))
	mux.HandleFunc("/api/v1/search", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.dashboardSearchHandler)))
	mux.HandleFunc("/api/v1/models", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("id", d.dashboardModelsHandler))))
	mux.HandleFunc("/api/v1/claude/permission-request", d.apiV1Guard(dashboard, "control", d.claudePermissionRequestHandler))
	mux.HandleFunc("/api/v1/requests", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("sessionId", d.requestsHandler))))
	mux.HandleFunc("/api/v1/asks", d.apiV1Guard(dashboard, "control", d.asksHandler))
	mux.HandleFunc("/api/v1/session-options", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("id", d.sessionOptionsHandler))))
	mux.HandleFunc("/api/v1/session-settings", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("id", d.sessionSettingsHandler))))
	mux.HandleFunc("/api/v1/session-options/claude-usage", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("id", d.claudeRootUsageHandler))))
	mux.HandleFunc("/api/v1/session-options/claude-pick", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("id", d.claudeRootPickHandler))))
	mux.HandleFunc("/api/v1/session-options/codex-usage", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("id", d.codexUsageHandler))))
	mux.HandleFunc("/api/v1/usage", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.usageHandler)))
	mux.HandleFunc("/api/v1/relays", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("", d.apiRelaysHandler))))
	mux.HandleFunc("/api/v1/queue", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("sessionId", d.mobileQueueHandler))))
	mux.HandleFunc("/api/v1/triggers", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.apiTriggersHandler)))
	mux.HandleFunc("/api/v1/inbox", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("sessionId", d.inboxHandler))))
	mux.HandleFunc("/api/v1/turn-judgments", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("sessionId", d.turnJudgmentsHandler))))
	mux.HandleFunc("/api/v1/history", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("sessionId", d.dashboardHistoryHandler))))
	mux.HandleFunc("/api/v1/prompts", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("sessionId", d.promptsHandler))))
	mux.HandleFunc("/api/v1/session-files", d.apiV1Guard(dashboard, "read", apiV1JSONHandler(d.hostRouted("id", d.sessionFilesHandler))))
	mux.HandleFunc("/api/v1/actions", d.apiV1Guard(dashboard, "control", d.actionsHTTPHandler(actionFormatAPIv1)))
	mux.HandleFunc("/api/v1/settings", d.apiV1GuardBy(dashboard, dashboardSettingsScope, apiV1JSONHandler(d.dashboardSettingsHandler)))
	mux.HandleFunc("/api/v1/agents", d.apiV1GuardBy(dashboard, agentRolesScope, apiV1JSONHandler(d.agentRolesHandler)))
	mux.HandleFunc(daemonapi.IdentitySettingsPath, d.apiV1Guard(dashboard, "settings", apiV1JSONHandler(d.identitySettingsHandler)))
	mux.HandleFunc("/api/v1/notification-preferences", d.apiV1Guard(dashboard, "control", apiV1JSONHandler(d.notificationPreferencesHandler)))
	mux.HandleFunc("/api/v1/proxies/prefer", d.proxyPreferGuard(dashboard))
	mux.HandleFunc(claudePoolAccountsPath, d.apiV1Guard(dashboard, "control", d.hostOnly(apiV1JSONHandler(d.claudePoolAccountsHandler))))
	mux.HandleFunc("/api/v1/claude/compact-settings", d.apiV1Guard(dashboard, "settings", apiV1JSONHandler(d.claudeCompactSettingsHandler)))
	mux.HandleFunc("/api/v1/claude/remote-control", d.apiV1Guard(dashboard, "settings", apiV1JSONHandler(d.claudeRemoteControlHandler)))
	mux.HandleFunc("/api/v1/pairings", d.apiV1Guard(dashboard, "settings", d.apiPairingsHandler))
	mux.HandleFunc("/api/v1/devices", d.apiV1Guard(dashboard, "settings", d.apiDevicesHandler))
	mux.HandleFunc("/api/v1/dashboard/login-links", d.apiV1Guard(dashboard, "settings", d.apiLoginLinksHandler))
	mux.HandleFunc("/api/v1/device", d.apiDeviceSelfHandler)
	mux.HandleFunc("/api/v1/device/push", d.apiDevicePushHandler)
	mux.HandleFunc("/api/v1/device/push-receipts", d.apiDevicePushReceiptsHandler)
	mux.HandleFunc("/api/v1/device/connection-drops", d.apiDeviceConnectionDropsHandler)
	mux.HandleFunc("/api/v1/pair", d.apiPairHandler)
}

func (d *Daemon) apiV1Guard(dashboard *dashboardServer, scope string, next http.HandlerFunc) http.HandlerFunc {
	return d.apiV1GuardBy(dashboard, func(*http.Request) string { return scope }, next)
}

// scopeOf may read the body; it must leave r.Body readable for next.
func (d *Daemon) apiV1GuardBy(dashboard *dashboardServer, scopeOf func(*http.Request) string, next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		scope := scopeOf(r)
		cookieAuthorized := dashboard.authorized(r)
		bearerAuthorized := false
		if token := bearerToken(r); token != "" {
			if constantTokenEqual(token, dashboard.token) {
				bearerAuthorized = true
				r = r.WithContext(context.WithValue(r.Context(), apiDashboardBearerContextKey{}, true))
			} else if device, err := d.Registry.AuthenticateDevice(token, scope); err == nil {
				bearerAuthorized = true
				ctx := context.WithValue(r.Context(), apiDeviceTokenContextKey{}, token)
				ctx = context.WithValue(ctx, actionPrincipalContextKey{}, device.ID)
				ctx = context.WithValue(ctx, apiHostPrincipalContextKey{}, apiHostPrincipal{host: device.IsHost(), hostID: device.HostID, hostName: device.Name})
				r = r.WithContext(ctx)
			} else if errors.Is(err, registry.ErrDeviceScope) && !cookieAuthorized {
				writeMissingScope(w, scope)
				return
			}
		}
		if !cookieAuthorized && !bearerAuthorized {
			var result webSessionResult
			r, result = d.authorizeWebSession(dashboard, r, scope)
			switch result {
			case webSessionAllowed:
				cookieAuthorized = true
			case webSessionForbidden:
				writeAPIError(w, http.StatusForbidden, "forbidden", "This web session does not hold the "+scope+" scope.")
				return
			default:
				writeAPIError(w, http.StatusUnauthorized, "unauthorized", "A valid Agenthail device token is required.")
				return
			}
		}
		if cookieAuthorized && !bearerAuthorized && r.Method != http.MethodGet && r.Method != http.MethodHead && !sameOrigin(r) {
			writeAPIError(w, http.StatusForbidden, "cross_origin", "Cross-origin dashboard requests are not allowed.")
			return
		}
		next(w, r)
	}
}

// Changing the default Claude account is part of starting a session, which
// control already allows.
func dashboardSettingsScope(r *http.Request) string {
	if r.Method != http.MethodPost {
		return "settings"
	}
	var request struct {
		Action string `json:"action"`
	}
	peekJSONBody(r, &request)
	if request.Action == "claude-default-root" {
		return "control"
	}
	return "settings"
}

// Reading the roles is control; changing one stays settings, because a role
// decides which person-only actions an agent may take.
func agentRolesScope(r *http.Request) string {
	if r.Method == http.MethodGet {
		return "control"
	}
	return "settings"
}

func writeMissingScope(w http.ResponseWriter, scope string) {
	writeAPIError(w, http.StatusForbidden, "missing_scope", "This device's token does not hold the "+scope+" scope.")
}

func peekJSONBody(r *http.Request, value any) {
	if r.Body == nil {
		return
	}
	data, err := io.ReadAll(io.LimitReader(r.Body, apiRequestBodyLimit+1))
	r.Body.Close()
	r.Body = io.NopCloser(bytes.NewReader(data))
	if err != nil || len(data) > apiRequestBodyLimit {
		return
	}
	_ = json.Unmarshal(data, value)
}

func (d *Daemon) apiVersionHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET for this endpoint.")
		return
	}
	identity := d.hostIdentity()
	keys, err := d.Registry.HostKeys()
	if err != nil {
		d.log.Printf("read host signing keys: %s", err)
	}
	writeDashboardJSON(w, http.StatusOK, apiVersionResponse{SigningKeys: keys, Protocol: apiProtocolVersion, MinimumProtocol: apiProtocolMinimum, MaximumProtocol: apiProtocolVersion, MinimumFederation: hosts.FederationVersion, MaximumFederation: hosts.FederationVersion, Authentication: "bearer", EventTransport: "sse", PushRelayURL: notify.PushRelayURL(), HostID: identity.ID, HostName: identity.Name, Simulators: d.knownSimulators(), Identity: d.build})
}

func (d *Daemon) apiEventsHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET for this endpoint.")
		return
	}
	d.streamEvents(w, r, nil)
}

func (d *Daemon) streamEvents(w http.ResponseWriter, r *http.Request, keep func(apiEvent) bool) {
	write := func(event apiEvent) {
		if keep == nil || keep(event) {
			writeSSEEvent(w, event)
		}
	}
	flusher, ok := w.(http.Flusher)
	if !ok {
		writeAPIError(w, http.StatusInternalServerError, "stream_unavailable", "Streaming is unavailable.")
		return
	}
	after, _ := sse.Cursor(r)
	backlog, follower, reset := d.events.subscribe(after)
	defer follower.Cancel()
	httpdrain.Stream(r.Context())
	sse.Open(w)
	if reset {
		writeStreamReset(w)
	} else {
		for _, event := range backlog {
			write(event)
		}
	}
	flusher.Flush()
	authorized := func() bool { return d.apiEventStreamAuthorized(r) }
	sse.Follow(r.Context(), w, follower.Wake, func(_ struct{}, open bool) bool {
		if !open || !authorized() {
			return false
		}
		events, gap := follower.read()
		if gap {
			writeStreamReset(w)
		}
		for _, event := range events {
			write(event)
		}
		return sse.Flush(w) == nil
	}, authorized)
}

func writeStreamReset(w http.ResponseWriter) {
	writeSSEEvent(w, apiEvent{Type: "stream.reset", Timestamp: time.Now().UTC(), Data: json.RawMessage(`{"reason":"cursor_expired"}`)})
}

func (d *Daemon) apiEventStreamAuthorized(r *http.Request) bool {
	token, _ := r.Context().Value(apiDeviceTokenContextKey{}).(string)
	if token == "" {
		return true
	}
	_, err := d.Registry.AuthenticateDevice(token, "read")
	return err == nil
}

func (d *Daemon) apiPairingsHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method == http.MethodGet {
		status, err := d.Registry.PairingStatus(r.URL.Query().Get("id"))
		if errors.Is(err, registry.ErrPairingInvalid) {
			writeAPIError(w, http.StatusNotFound, "pairing_not_found", "No pairing has that id.")
			return
		}
		if err != nil {
			writeAPIError(w, http.StatusInternalServerError, "pairing_status_failed", err.Error())
			return
		}
		writeDashboardJSON(w, http.StatusOK, status)
		return
	}
	if r.Method == http.MethodDelete {
		status, err := d.Registry.CancelDevicePairing(r.URL.Query().Get("id"))
		switch {
		case errors.Is(err, registry.ErrPairingInvalid):
			writeAPIError(w, http.StatusNotFound, "pairing_not_found", "No pairing has that id.")
		case errors.Is(err, registry.ErrPairingUsed):
			writeAPIError(w, http.StatusConflict, "pairing_used", "A device already used this pairing code. Remove it from the paired devices to disconnect it.")
		case err != nil:
			writeAPIError(w, http.StatusInternalServerError, "pairing_cancel_failed", err.Error())
		default:
			writeDashboardJSON(w, http.StatusOK, status)
		}
		return
	}
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST to create a pairing, GET with an id to read one, or DELETE with an id to cancel one.")
		return
	}
	defer r.Body.Close()
	var request struct {
		Name   string   `json:"name"`
		Scopes []string `json:"scopes"`
		QR     bool     `json:"qr"`
	}
	if err := decodeAPIV1JSON(w, r, &request, true); err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "The pairing request is invalid.")
		return
	}
	endpoint, err := pairingEndpoint(r)
	if err != nil {
		writeAPIError(w, http.StatusConflict, "remote_access_required", err.Error())
		return
	}
	pairing, err := d.Registry.IssuePairingCode(request.Name, request.Scopes, pairingLifetime)
	if err != nil {
		writeAPIError(w, http.StatusBadRequest, "pairing_failed", err.Error())
		return
	}
	identity := d.hostIdentity()
	values := url.Values{}
	values.Set("endpoint", endpoint)
	values.Set("secret", pairing.Secret)
	values.Set("host", identity.ID)
	values.Set("name", identity.Name)
	for _, scope := range pairing.Scopes {
		values.Add("scope", scope)
	}
	pairingURL := "agenthail://pair?" + values.Encode()
	response := map[string]any{"id": pairing.ID, "expiresAt": pairing.ExpiresAt, "pairingURL": pairingURL, "endpoint": endpoint, "secret": pairing.Secret, "scopes": pairing.Scopes}
	if request.QR {
		image, err := dashconfig.RemoteAccessQR(pairingURL)
		if err != nil {
			writeAPIError(w, http.StatusInternalServerError, "pairing_qr_failed", err.Error())
			return
		}
		response["qr"] = "data:image/png;base64," + base64.StdEncoding.EncodeToString(image)
	}
	writeDashboardJSON(w, http.StatusCreated, response)
}

func (d *Daemon) apiPairHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST to complete pairing.")
		return
	}
	defer r.Body.Close()
	var request struct {
		Secret string `json:"secret"`
		Name   string `json:"name"`
		HostID string `json:"hostId"`
	}
	if err := decodeAPIV1JSON(w, r, &request, false); err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "The pairing request is invalid.")
		return
	}
	if strings.TrimSpace(request.HostID) != "" {
		d.federation.lifecycle.Lock()
		defer d.federation.lifecycle.Unlock()
	}
	device, token, err := d.Registry.CompleteDevicePairing(request.Secret, request.Name, request.HostID)
	if errors.Is(err, registry.ErrPairingExpired) {
		writeAPIError(w, http.StatusGone, "pairing_expired", err.Error())
		return
	}
	if errors.Is(err, registry.ErrPairingCancelled) {
		writeAPIError(w, http.StatusGone, "pairing_cancelled", "This pairing code was cancelled. Show a new code on the computer and scan that one.")
		return
	}
	if err != nil {
		writeAPIError(w, http.StatusUnauthorized, "pairing_invalid", err.Error())
		return
	}
	d.publishEvent("device.paired", device.ID, device)
	if device.IsHost() && device.HostID != "" && !device.FromNetwork {
		d.markNetwork(device.HostID, registry.NetworkHost, device.Name, registry.NetworkJoined)
	}
	identity := d.hostIdentity()
	writeDashboardJSON(w, http.StatusCreated, map[string]any{"device": device, "token": token, "protocol": apiProtocolVersion, "host": map[string]string{"id": identity.ID, "name": identity.Name}})
}

func (d *Daemon) apiDevicesHandler(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		devices, err := d.Registry.ListDevices(r.URL.Query().Get("all") == "1")
		if err != nil {
			writeAPIError(w, http.StatusInternalServerError, "device_list_failed", err.Error())
			return
		}
		writeDashboardJSON(w, http.StatusOK, map[string]any{"devices": devices})
	case http.MethodDelete:
		defer r.Body.Close()
		var request struct {
			ID string `json:"id"`
		}
		if err := decodeAPIV1JSON(w, r, &request, false); err != nil || strings.TrimSpace(request.ID) == "" {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "A device id is required.")
			return
		}
		networkID := d.deviceNetworkID(request.ID)
		if err := d.Registry.RevokeDevice(request.ID); err != nil {
			writeAPIError(w, http.StatusNotFound, "device_not_found", err.Error())
			return
		}
		d.publishEvent("device.revoked", request.ID, map[string]string{"id": request.ID})
		if networkID != "" {
			d.markNetwork(registry.DeviceSubject(networkID), registry.NetworkDevice, "", registry.NetworkRemoved)
		}
		writeDashboardJSON(w, http.StatusOK, map[string]bool{"ok": true})
	default:
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET or DELETE for this endpoint.")
	}
}

func (d *Daemon) apiDevicePushHandler(w http.ResponseWriter, r *http.Request) {
	device, err := d.Registry.AuthenticateDevice(bearerToken(r), "read")
	if err != nil {
		writeAPIError(w, http.StatusUnauthorized, "device_unauthorized", "A paired device token is required.")
		return
	}
	switch r.Method {
	case http.MethodPut:
		defer r.Body.Close()
		var request struct {
			InstallationID string `json:"installationId"`
			Credential     string `json:"credential"`
		}
		if err := decodeAPIV1JSON(w, r, &request, false); err != nil {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "The push registration is invalid.")
			return
		}
		if err := d.Registry.SaveDevicePushTarget(device.ID, request.InstallationID, request.Credential); err != nil {
			writeAPIError(w, http.StatusBadRequest, "push_registration_failed", err.Error())
			return
		}
		d.publishEvent("device.push.updated", device.ID, map[string]any{"enabled": true})
		writeDashboardJSON(w, http.StatusOK, map[string]bool{"ok": true})
	case http.MethodDelete:
		if err := d.Registry.RemoveDevicePushTarget(device.ID); err != nil {
			writeAPIError(w, http.StatusInternalServerError, "push_remove_failed", err.Error())
			return
		}
		d.publishEvent("device.push.updated", device.ID, map[string]any{"enabled": false})
		writeDashboardJSON(w, http.StatusOK, map[string]bool{"ok": true})
	default:
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use PUT or DELETE for this endpoint.")
	}
}

func (d *Daemon) apiDeviceSelfHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodDelete && r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET to describe this device or DELETE to revoke it.")
		return
	}
	device, err := d.Registry.AuthenticateDevice(bearerToken(r), "read")
	if err != nil {
		writeAPIError(w, http.StatusUnauthorized, "device_unauthorized", "A paired device token is required.")
		return
	}
	if r.Method == http.MethodGet {
		writeDashboardJSON(w, http.StatusOK, map[string]any{"device": device})
		return
	}
	if err := d.Registry.RevokeDevice(device.ID); err != nil {
		writeAPIError(w, http.StatusInternalServerError, "device_revoke_failed", err.Error())
		return
	}
	d.publishEvent("device.revoked", device.ID, map[string]string{"id": device.ID})
	writeDashboardJSON(w, http.StatusOK, map[string]bool{"ok": true})
}

func bearerToken(r *http.Request) string {
	value := strings.TrimSpace(r.Header.Get("Authorization"))
	if len(value) < 8 || !strings.EqualFold(value[:7], "Bearer ") {
		return ""
	}
	return strings.TrimSpace(value[7:])
}

func constantTokenEqual(left, right string) bool {
	if len(left) != len(right) {
		return false
	}
	var difference byte
	for i := range left {
		difference |= left[i] ^ right[i]
	}
	return difference == 0
}

func writeSSEEvent(w io.Writer, event apiEvent) {
	payload, _ := apitime.Marshal(event)
	fmt.Fprintf(w, "id: %d\nevent: %s\ndata: %s\n\n", event.ID, event.Type, payload)
}

func writeAPIError(w http.ResponseWriter, status int, code, message string) {
	writeAPIErrorWith(w, status, code, message, nil)
}

func writeAPIErrorWith(w http.ResponseWriter, status int, code, message string, extra map[string]any) {
	body := map[string]any{"error": map[string]string{"code": code, "message": message}}
	for key, value := range extra {
		body[key] = value
	}
	writeDashboardJSON(w, status, body)
}

func decodeAPIV1JSON(w http.ResponseWriter, r *http.Request, value any, allowEmpty bool) error {
	r.Body = http.MaxBytesReader(w, r.Body, apiRequestBodyLimit)
	decoder := json.NewDecoder(r.Body)
	if err := decoder.Decode(value); err != nil {
		if allowEmpty && errors.Is(err, io.EOF) {
			return nil
		}
		return err
	}
	if err := decoder.Decode(&struct{}{}); !errors.Is(err, io.EOF) {
		if err == nil {
			return errors.New("multiple JSON values are not allowed")
		}
		return err
	}
	return nil
}

func apiV1JSONHandler(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		apiV1Respond(w, func(adapter http.ResponseWriter) { next(adapter, r) })
	}
}

func apiV1Respond(w http.ResponseWriter, run func(http.ResponseWriter)) {
	adapter := &apiV1ResponseWriter{target: w, header: make(http.Header)}
	run(adapter)
	if adapter.passthrough {
		return
	}
	if adapter.status == 0 {
		adapter.WriteHeader(http.StatusOK)
		return
	}
	message := strings.TrimSpace(adapter.body.String())
	if adapter.truncated {
		message += " (response truncated)"
	}
	if message == "" {
		message = http.StatusText(adapter.status)
	}
	writeAPIError(w, adapter.status, apiV1StatusCode(adapter.status), message)
}

type apiV1ResponseWriter struct {
	target      http.ResponseWriter
	header      http.Header
	status      int
	passthrough bool
	body        strings.Builder
	truncated   bool
}

func (w *apiV1ResponseWriter) Header() http.Header {
	return w.header
}

func (w *apiV1ResponseWriter) WriteHeader(status int) {
	if w.status != 0 {
		return
	}
	w.status = status
	if status < http.StatusBadRequest || strings.Contains(strings.ToLower(w.header.Get("Content-Type")), "application/json") {
		copyHTTPHeader(w.target.Header(), w.header)
		w.target.WriteHeader(status)
		w.passthrough = true
	}
}

func (w *apiV1ResponseWriter) Write(value []byte) (int, error) {
	written := len(value)
	if w.status == 0 {
		w.WriteHeader(http.StatusOK)
	}
	if w.passthrough {
		return w.target.Write(value)
	}
	remaining := apiErrorBodyLimit - w.body.Len()
	if remaining <= 0 {
		w.truncated = true
		return written, nil
	}
	if len(value) > remaining {
		value = value[:remaining]
		w.truncated = true
	}
	_, _ = w.body.Write(value)
	return written, nil
}

func copyHTTPHeader(target, source http.Header) {
	for key, values := range source {
		for _, value := range values {
			target.Add(key, value)
		}
	}
}

func apiV1StatusCode(status int) string {
	switch status {
	case http.StatusBadRequest:
		return "invalid_request"
	case http.StatusUnauthorized:
		return "unauthorized"
	case http.StatusForbidden:
		return "forbidden"
	case http.StatusNotFound:
		return "not_found"
	case http.StatusMethodNotAllowed:
		return "method_not_allowed"
	case http.StatusConflict:
		return "conflict"
	case http.StatusServiceUnavailable:
		return "service_unavailable"
	default:
		return "request_failed"
	}
}

func requestEndpoint(r *http.Request) string {
	scheme := strings.TrimSpace(r.Header.Get("X-Forwarded-Proto"))
	if scheme == "" {
		if r.TLS != nil {
			scheme = "https"
		} else {
			scheme = "http"
		}
	}
	host := strings.TrimSpace(r.Header.Get("X-Forwarded-Host"))
	if host == "" {
		host = r.Host
	}
	return scheme + "://" + host
}

func pairingEndpoint(r *http.Request) (string, error) {
	config, err := dashconfig.Load()
	if err != nil {
		return "", err
	}
	status := RemoteAccessStatusForConfig(config)
	if !status.Enabled || status.URL == "" {
		message := "Turn on remote access before pairing: run agenthail dashboard remote, or turn on Phone access in the Mac app's Settings > Devices."
		if status.Error != "" {
			message += " " + status.Error
		}
		return "", errors.New(message)
	}
	remote, err := url.Parse(status.URL)
	if err != nil || remote.Scheme != "https" || remote.Host == "" {
		return "", fmt.Errorf("the Tailscale pairing address is invalid")
	}
	incoming, err := url.Parse(requestEndpoint(r))
	if err != nil {
		return "", fmt.Errorf("parse pairing endpoint: %w", err)
	}
	incomingIP := net.ParseIP(incoming.Hostname())
	incomingIsLoopback := incoming.Hostname() == "localhost" || incomingIP != nil && incomingIP.IsLoopback()
	if !incomingIsLoopback && (incoming.Scheme != "https" || !strings.EqualFold(incoming.Host, remote.Host)) {
		return "", fmt.Errorf("pairing is only available through the configured Tailscale address")
	}
	remote.Path = ""
	remote.RawPath = ""
	remote.RawQuery = ""
	remote.Fragment = ""
	return strings.TrimRight(remote.String(), "/"), nil
}
