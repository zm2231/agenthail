package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/views"
)

const viewCallBodyLimit = 64 << 10

type viewRead func(ctx context.Context, caller *mcpCaller, args json.RawMessage) (*mcp.CallToolResult, *mcpRefusal, error)

func viewReadTool[In any](d *Daemon, tool string, run func(context.Context, *mcpCaller, In) (any, error)) viewRead {
	return func(ctx context.Context, caller *mcpCaller, args json.RawMessage) (*mcp.CallToolResult, *mcpRefusal, error) {
		var input In
		if len(bytes.TrimSpace(args)) > 0 {
			decoder := json.NewDecoder(bytes.NewReader(args))
			decoder.DisallowUnknownFields()
			if err := decoder.Decode(&input); err != nil {
				return nil, refuse("invalid", tool+" arguments: "+err.Error()), nil
			}
		}
		return callMCPTool(d, ctx, caller, tool, nil, input, run)
	}
}

func (d *Daemon) viewReadTools() map[string]viewRead {
	return map[string]viewRead{
		"agenthail_whoami":      viewReadTool(d, "agenthail_whoami", d.mcpWhoami),
		"agenthail_sessions":    viewReadTool(d, "agenthail_sessions", d.mcpSessions),
		"agenthail_read":        viewReadTool(d, "agenthail_read", d.mcpRead),
		"agenthail_history":     viewReadTool(d, "agenthail_history", d.mcpHistory),
		"agenthail_projects":    viewReadTool(d, "agenthail_projects", d.mcpProjects),
		"agenthail_requests":    viewReadTool(d, "agenthail_requests", d.mcpRequests),
		"agenthail_ledger_read": viewReadTool(d, "agenthail_ledger_read", d.mcpLedgerRead),
	}
}

func (d *Daemon) apiSessionViewHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET for this endpoint.")
		return
	}
	sessionID, name := strings.TrimSpace(r.URL.Query().Get("sessionId")), strings.TrimSpace(r.URL.Query().Get("name"))
	if sessionID == "" {
		writeAPIError(w, http.StatusBadRequest, "view_query_invalid", "sessionId is required.")
		return
	}
	if name == "" {
		all, err := d.views.List(sessionID)
		if err != nil {
			writeAPIError(w, http.StatusInternalServerError, "views_unreadable", "Reading this session's views failed.")
			return
		}
		writeDashboardJSON(w, http.StatusOK, map[string]any{"views": all})
		return
	}
	view, html, err := d.views.Get(sessionID, name)
	if errors.Is(err, views.ErrNotFound) {
		writeAPIError(w, http.StatusNotFound, "view_not_found", "This session has no view named "+name+".")
		return
	}
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "view_unreadable", "Reading the view failed.")
		return
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Content-Security-Policy", "sandbox allow-scripts")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("X-Agenthail-View-Title", strconv.Quote(view.Title))
	w.Header().Set("X-Agenthail-View-Version", strconv.Itoa(view.Version))
	w.Header().Set("X-Agenthail-View-Height", strconv.Itoa(view.Height))
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(html)
}

type viewCall struct {
	Op        string          `json:"op"`
	Tool      string          `json:"tool,omitempty"`
	Args      json.RawMessage `json:"args,omitempty"`
	Extension string          `json:"extension,omitempty"`
	Source    string          `json:"source,omitempty"`
	State     json.RawMessage `json:"state,omitempty"`
}

func (d *Daemon) apiSessionViewCallHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST for this endpoint.")
		return
	}
	sessionID, name := strings.TrimSpace(r.URL.Query().Get("sessionId")), strings.TrimSpace(r.URL.Query().Get("name"))
	if _, _, err := d.views.Get(sessionID, name); err != nil {
		writeAPIError(w, http.StatusNotFound, "view_not_found", "This session has no view named "+name+".")
		return
	}
	var call viewCall
	decoder := json.NewDecoder(http.MaxBytesReader(w, r.Body, viewCallBodyLimit))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&call); err != nil {
		writeAPIError(w, http.StatusBadRequest, "view_call_invalid", "The call is not valid JSON: "+err.Error())
		return
	}
	switch call.Op {
	case "read":
		d.viewReadCall(w, r, sessionID, call)
	case "source":
		d.viewSourceCall(w, r, call)
	case "state":
		d.viewStateCall(w, sessionID, name)
	case "setState":
		d.viewSetStateCall(w, sessionID, name, call.State)
	default:
		writeAPIError(w, http.StatusBadRequest, "view_call_invalid", "op is read, source, state or setState.")
	}
}

func (d *Daemon) viewReadCall(w http.ResponseWriter, r *http.Request, sessionID string, call viewCall) {
	run, ok := d.viewReadTools()[call.Tool]
	if !ok {
		writeAPIError(w, http.StatusForbidden, "not_for_views", "A view reads with agenthail_whoami, agenthail_sessions, agenthail_read, agenthail_history, agenthail_projects, agenthail_requests or agenthail_ledger_read; "+call.Tool+" is not one of them.")
		return
	}
	record, err := d.Registry.Caller(sessionID)
	if err != nil {
		writeAPIError(w, http.StatusNotFound, "session_not_found", "The view's session was not found.")
		return
	}
	caller, err := d.agentCaller(record)
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "caller_unavailable", "Reading the session's permissions failed.")
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 20*time.Second)
	defer cancel()
	result, refusal, err := run(ctx, caller, call.Args)
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "view_call_failed", err.Error())
		return
	}
	if refusal != nil {
		writeAPIErrorWith(w, http.StatusUnprocessableEntity, refusal.Code, refusal.Message, map[string]any{"detail": refusal.Detail})
		return
	}
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(http.StatusOK)
	if raw, ok := result.StructuredContent.(json.RawMessage); ok {
		_, _ = w.Write(raw)
		return
	}
	_ = json.NewEncoder(w).Encode(result.StructuredContent)
}

func (d *Daemon) viewSourceCall(w http.ResponseWriter, r *http.Request, call viewCall) {
	if call.Extension == "" || call.Source == "" {
		writeAPIError(w, http.StatusBadRequest, "view_call_invalid", "A source read names its extension and source.")
		return
	}
	if d.extensions == nil {
		writeAPIError(w, http.StatusForbidden, "not_shared_with_views", "Extension "+call.Extension+" does not share a source named "+call.Source+" with views.")
		return
	}
	d.readExtensionSources(w, r.Context(), call.Extension, call.Source, true)
}

func (d *Daemon) viewStateCall(w http.ResponseWriter, sessionID, name string) {
	state, err := d.views.State(sessionID, name)
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "view_state_unreadable", "Reading the view's state failed.")
		return
	}
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(state)
}

func (d *Daemon) viewSetStateCall(w http.ResponseWriter, sessionID, name string, state json.RawMessage) {
	if len(state) == 0 {
		state = json.RawMessage("null")
	}
	err := d.views.SetState(sessionID, name, state)
	switch {
	case errors.Is(err, views.ErrStateTooLarge), errors.Is(err, views.ErrStateInvalid):
		writeAPIError(w, http.StatusBadRequest, "view_state_invalid", err.Error()+".")
	case errors.Is(err, views.ErrNotFound):
		writeAPIError(w, http.StatusNotFound, "view_not_found", "This session has no view named "+name+".")
	case err != nil:
		writeAPIError(w, http.StatusInternalServerError, "view_state_unwritable", "Saving the view's state failed.")
	default:
		writeDashboardJSON(w, http.StatusOK, map[string]any{"saved": true})
	}
}
