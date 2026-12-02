package daemon

import (
	"context"
	"crypto/sha256"
	"database/sql"
	_ "embed"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/coordinator"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/sessionstream"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/voice"
)

//go:embed voice_peer.js
var voicePeerScript string

func (d *Daemon) registerVoiceAPI(mux *http.ServeMux, dashboard *dashboardServer) {
	var provider voice.Provider
	if codex, ok := d.adapters().ForSurface(surface.KindCodex).(*codexsurface.Codex); ok {
		provider = &codexsurface.CodexVoice{Codex: codex}
	}
	s := voice.NewWithTargetsAndOperatorSourceAndStream(d.voiceStatePath(), provider, d.registerVoiceOperator, d.resolveVoiceTarget, coordinator.Sender{Service: d.coordinator()}, func(session *surface.Session, active bool) {
		d.setSessionSourceHold(session, active, "voice")
	}, daemonVoiceStreamProvider{daemon: d})
	s.SetLeads(voiceLeads{d: d})
	s.SetLog(d.log.Printf)
	s.SetBriefer(voiceBriefs{d: d})
	if dashboard.voice != nil {
		dashboard.voice.Close()
	}
	dashboard.voice = s
	if previous := d.voice.Swap(s); previous != nil {
		previous.Close()
	}
	mux.HandleFunc("/api/v1/voice", d.voiceBearerGuard(dashboard, voiceHandler(s)))
	mux.HandleFunc("/api/v1/voice/peer", d.voiceBearerGuard(dashboard, voicePeerHandler))
	mux.HandleFunc("/api/voice", dashboard.guard(dashboardVoiceHandler(s, dashboard.token)))
	mux.HandleFunc("/api/v1/voice/log", d.voiceBearerGuard(dashboard, voiceLogHandler(s)))
	mux.HandleFunc("/api/v1/voice/calls", d.voiceBearerGuard(dashboard, voiceCallsHandler(s)))
	mux.HandleFunc("/api/voice/log", dashboard.guard(voiceLogHandler(s)))
	mux.HandleFunc("/api/voice/calls", dashboard.guard(voiceCallsHandler(s)))
	mux.HandleFunc("/voice-peer.js", dashboard.guard(voicePeerScriptHandler))
}

type daemonVoiceStreamProvider struct {
	daemon *Daemon
}

func (p daemonVoiceStreamProvider) PrepareSessionStream(ctx context.Context, session *surface.Session) (sessionstream.Subscription, error) {
	if p.daemon == nil || session == nil {
		return sessionstream.Subscription{}, fmt.Errorf("voice session source is unavailable")
	}
	adapter, err := p.daemon.adapters().For(session)
	if err != nil {
		return sessionstream.Subscription{}, fmt.Errorf("voice session source: %w", err)
	}
	return p.daemon.sources.prepareStream(ctx, session, adapter)
}

// registerVoiceOperator registers the operator as its surface reports it
// now. A saved operator keeps the route and runtime kind it had when it was
// created, and those change as the runtimes that can carry it change.
func (d *Daemon) registerVoiceOperator(ctx context.Context, operator surface.Session) error {
	adapter := d.adapters().ForSurface(operator.Surface)
	if adapter == nil {
		return fmt.Errorf("%s voice orchestrator conversation has no configured adapter", operator.Surface)
	}
	live, err := adapter.Resolve(ctx, operator.ID)
	if err != nil {
		return fmt.Errorf("verify voice orchestrator conversation: %w", err)
	}
	if live == nil || live.ID != operator.ID {
		return fmt.Errorf("verify voice orchestrator conversation: live session did not retain exact identity %s", operator.ID)
	}
	stored, err := d.Registry.Session(operator.ID)
	switch {
	case errors.Is(err, sql.ErrNoRows):
		operator.Transport, operator.RuntimeKind = live.Transport, live.RuntimeKind
		if err := d.Registry.RecordObservedSession(operator); err != nil {
			return err
		}
	case err != nil:
		return err
	default:
		routed := *stored
		routed.Transport, routed.RuntimeKind = live.Transport, live.RuntimeKind
		if err := d.Registry.UpdateSession(routed, registry.LearnedSessionUpdate(*stored, routed)); err != nil {
			return err
		}
	}
	if err := d.Registry.RecordSessionOrigin(registry.SessionOrigin{SessionID: operator.ID, Via: registry.OriginVoice}); err != nil {
		return err
	}
	return d.claimVoiceAlias(operator)
}

const voiceAlias = registry.VoiceOperatorAlias

// claimVoiceAlias names the current operator @voice. It takes the name from
// an earlier operator, never from a session someone else named.
func (d *Daemon) claimVoiceAlias(operator surface.Session) error {
	owner, err := d.Registry.LookupAlias(voiceAlias)
	switch {
	case errors.Is(err, sql.ErrNoRows):
	case err != nil:
		return err
	case owner == operator.ID:
		return nil
	default:
		previous, err := d.Registry.Session(owner)
		if err != nil {
			return nil
		}
		origin, _, err := d.Registry.SessionOrigin(owner)
		if err != nil || origin.Via != registry.OriginVoice && previous.Cwd != operator.Cwd {
			return nil
		}
		if err := d.Registry.RemoveAlias(voiceAlias); err != nil {
			return err
		}
	}
	return d.Registry.SetAlias(voiceAlias, operator.ID)
}

// resolveVoiceTarget selects a registered session by alias or exact ID and
// refreshes it from its surface's live view of that exact ID. A surface whose
// sends wake a closed session takes the registered row when the session is
// not live, so the send wakes it.
func (d *Daemon) resolveVoiceTarget(ctx context.Context, requested string) (*voice.Target, error) {
	if d.Registry == nil {
		return nil, fmt.Errorf("session-bound voice requires the Agenthail registry")
	}
	host, routed, routeErr := d.routeSession(requested)
	if routeErr == nil && host != nil {
		return nil, fmt.Errorf("voice is not available for sessions on another host yet; %s is on host %s", requested, host.record.Name)
	}
	if routeErr != nil {
		routed = requested
	}
	id, err := d.Registry.ExactTarget("", routed)
	if err != nil {
		return nil, fmt.Errorf("resolve voice target %q by alias or exact session ID: %w", requested, err)
	}
	session, err := d.Registry.Session(id)
	if err != nil {
		return nil, fmt.Errorf("load voice target: %w", err)
	}
	adapter, err := d.adapters().For(session)
	if err != nil {
		return nil, err
	}
	alias, err := d.Registry.ReverseAlias(session.ID)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, fmt.Errorf("load voice target alias: %w", err)
	}
	resolved, err := adapter.Resolve(ctx, session.ID)
	if err == nil && resolved != nil && resolved.ID == session.ID {
		return &voice.Target{Session: resolved, Adapter: adapter, Alias: alias}, nil
	}
	if _, wakes := adapter.(surface.Waker); wakes {
		return &voice.Target{Session: session, Adapter: adapter, Alias: alias}, nil
	}
	if err == nil {
		err = fmt.Errorf("live session did not retain exact identity %s", session.ID)
	}
	return nil, fmt.Errorf("verify voice target: %w", err)
}

func (d *Daemon) voiceBearerGuard(dashboard *dashboardServer, next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		token := bearerToken(r)
		if token == "" {
			writeAPIError(w, 401, "device_required", "Voice requires a paired device token with control permission.")
			return
		}
		if !constantTokenEqual(token, dashboard.token) {
			if _, err := d.Registry.AuthenticateDevice(token, "control"); err != nil {
				writeAPIError(w, 401, "device_required", "Voice requires a paired device token with control permission.")
				return
			}
		}
		next(w, r)
	}
}

func voiceHandler(s *voice.Service) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		// The native client authenticates each request. No browser cookie or Codex credential enters the media page.
		token := bearerToken(r)
		if token == "" {
			writeAPIError(w, 401, "device_required", "Voice requires the paired native client's Bearer token.")
			return
		}
		voiceActionHandler(s, fmt.Sprintf("%x", sha256.Sum256([]byte(token))), w, r, true)
	}
}

func dashboardVoiceHandler(s *voice.Service, token string) http.HandlerFunc {
	owner := fmt.Sprintf("dashboard:%x", sha256.Sum256([]byte(token)))
	return func(w http.ResponseWriter, r *http.Request) {
		voiceActionHandler(s, owner, w, r, false)
	}
}

func voiceActionHandler(s *voice.Service, owner string, w http.ResponseWriter, r *http.Request, apiV1 bool) {
	switch r.Method {
	case http.MethodGet:
		writeDashboardJSON(w, http.StatusOK, s.View(owner))
	case http.MethodPost:
		var a voice.Action
		if apiV1 {
			if err := decodeAPIV1JSON(w, r, &a, true); err != nil {
				writeAPIError(w, http.StatusBadRequest, "invalid_request", "Invalid voice request.")
				return
			}
		} else if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 128<<10)).Decode(&a); err != nil {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "Invalid voice request.")
			return
		}
		ctx, cancel := context.WithTimeout(r.Context(), 25*time.Second)
		defer cancel()
		state, err := s.Apply(ctx, owner, a)
		if err != nil {
			writeDashboardJSON(w, http.StatusConflict, map[string]any{"error": map[string]string{"code": "voice_blocked", "message": err.Error()}, "state": state})
			return
		}
		writeDashboardJSON(w, http.StatusOK, state)
	default:
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET or POST.")
	}
}

// voiceLogHandler pages one call's log: GET ?attemptId=&after=&limit=.
func voiceLogHandler(s *voice.Service) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet {
			writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET.")
			return
		}
		query := r.URL.Query()
		after, err := strconv.ParseInt(query.Get("after"), 10, 64)
		if query.Get("after") == "" {
			after, err = 0, nil
		}
		limit, limitErr := strconv.Atoi(query.Get("limit"))
		if query.Get("limit") == "" {
			limit, limitErr = 0, nil
		}
		if err != nil || limitErr != nil || after < 0 || limit < 0 {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "after and limit must be whole numbers.")
			return
		}
		page, err := s.Log(query.Get("attemptId"), after, limit)
		if errors.Is(err, fs.ErrNotExist) {
			writeAPIError(w, http.StatusNotFound, "not_found", "This orchestrator conversation has no log for that call.")
			return
		}
		if err != nil {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", err.Error())
			return
		}
		w.Header().Set("Cache-Control", "no-store")
		writeDashboardJSON(w, http.StatusOK, page)
	}
}

// voiceCallsHandler lists the retained calls of the current orchestrator
// conversation, newest first.
func voiceCallsHandler(s *voice.Service) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet {
			writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET.")
			return
		}
		calls, err := s.Calls()
		if err != nil {
			writeAPIError(w, http.StatusInternalServerError, "voice_unavailable", err.Error())
			return
		}
		w.Header().Set("Cache-Control", "no-store")
		writeDashboardJSON(w, http.StatusOK, map[string]any{"calls": calls})
	}
}

func voicePeerScriptHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET.")
		return
	}
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Type", "application/javascript; charset=utf-8")
	w.Header().Set("Permissions-Policy", "microphone=(self), camera=()")
	_, _ = fmt.Fprint(w, voicePeerScript)
}

func voicePeerHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, 405, "method_not_allowed", "Use GET.")
		return
	}
	if bearerToken(r) == "" {
		writeAPIError(w, 401, "device_required", "The native voice client must authenticate this page.")
		return
	}
	hash := sha256.Sum256([]byte(voicePeerScript))
	w.Header().Set("Content-Security-Policy", "default-src 'none'; script-src 'sha256-"+base64.StdEncoding.EncodeToString(hash[:])+"'; media-src blob:; connect-src https: wss:; base-uri 'none'; frame-ancestors 'none'")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Permissions-Policy", "microphone=(self), camera=()")
	_, _ = fmt.Fprint(w, "<!doctype html><html><head><meta name=viewport content='width=device-width,initial-scale=1'></head><body><audio autoplay playsinline></audio><script>"+strings.ReplaceAll(voicePeerScript, "</script", "<\\/script")+"</script></body></html>")
}

// voiceBoundRefusal refuses the voice operator's tools in a turn a voice
// delegation started while its live call is bound to a session: a request
// worded for the operator on such a call is the session's work. Codex steers
// a delegation that arrives during a running turn into that turn, which keeps
// its own trigger, so those are not refused. trigger is nil when the call
// carries no Codex turn metadata.
func (d *Daemon) voiceBoundRefusal(caller *mcpCaller, tool string, trigger *string) *mcpRefusal {
	if caller.extension != "" || tool == "agenthail_whoami" || tool == "agenthail_capabilities" {
		return nil
	}
	service := d.voice.Load()
	if service == nil {
		return nil
	}
	target, bound := service.BoundTarget(caller.session.ID)
	if !bound {
		return nil
	}
	if trigger == nil {
		if _, logged := d.voiceGateOff.LoadOrStore(caller.session.ID, true); !logged {
			d.log.Printf("voice: %s calls tools without Codex turn metadata, so its tools are not refused in turns its session-bound call delegates", caller.session.ID)
		}
		return nil
	}
	if *trigger != "realtime" {
		return nil
	}
	return &mcpRefusal{Code: "voice_with_session", Message: "This voice call is with " + target + ", so what the person asks is for that session, not for you. Do not retry or work around this. Say only: " + voice.BoundRefusalLine, Detail: map[string]any{"target": target}}
}
