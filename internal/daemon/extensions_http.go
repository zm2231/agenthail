package daemon

import (
	"bytes"
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"io"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/extension"
	"github.com/zm2231/agenthail/internal/nodehost"
	"github.com/zm2231/agenthail/internal/proxyacct"
)

//go:embed extensions_sdk.js
var extensionSDK []byte

const (
	extensionActionBodyLimit = 1 << 20
	extensionPageLimit       = 8 << 20
	extensionPageCSP         = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'self'"
)

func (d *Daemon) registerExtensionRoutes(mux *http.ServeMux, dashboard *dashboardServer) {
	mux.HandleFunc("/api/v1/extensions", func(w http.ResponseWriter, r *http.Request) {
		scope := "read"
		if r.Method != http.MethodGet {
			scope = "settings"
		}
		d.apiV1Guard(dashboard, scope, d.localExtensionsOr(d.apiExtensionsHandler, d.remoteExtensionsList))(w, r)
	})
	mux.HandleFunc("/api/v1/plugins", func(w http.ResponseWriter, r *http.Request) {
		scope := "read"
		if r.Method != http.MethodGet {
			scope = "settings"
		}
		d.apiV1Guard(dashboard, scope, d.apiPluginsHandler)(w, r)
	})
	mux.HandleFunc("GET /api/v1/extensions/history", d.apiV1Guard(dashboard, "read", d.hostRouted("", d.apiExtensionHistoryHandler)))
	mux.HandleFunc("GET /api/v1/extensions/history/{rev}", d.apiV1Guard(dashboard, "read", d.hostRouted("", d.apiExtensionChangeHandler)))
	mux.HandleFunc("POST /api/v1/extensions/history/{rev}/undo", d.apiV1Guard(dashboard, "control", d.hostRouted("", d.apiExtensionUndoHandler)))
	mux.HandleFunc("POST /api/v1/extensions/build", d.apiV1Guard(dashboard, "control", limitExtensionBuild(d.hostRouted("", d.apiExtensionBuildHandler))))
	mux.HandleFunc("POST /api/v1/extensions/{id}/call", d.apiV1Guard(dashboard, "control", d.apiExtensionCallHandler))
}

func (d *Daemon) extensionPageHandler(w http.ResponseWriter, r *http.Request) {
	loaded, ok := d.extensions.find(r.PathValue("id"))
	if !ok {
		writeAPIError(w, http.StatusNotFound, "not_found", "No extension "+r.PathValue("id")+".")
		return
	}
	file, ok := loaded.ext.PagePath(r.PathValue("path"))
	if !ok {
		writeAPIError(w, http.StatusNotFound, "not_found", "The extension serves its page and files under assets/ only.")
		return
	}
	info, err := os.Stat(file)
	if err != nil || info.Size() > extensionPageLimit {
		writeAPIError(w, http.StatusNotFound, "not_found", "That file is missing or too large to serve.")
		return
	}
	data, err := os.ReadFile(file)
	if err != nil {
		writeAPIError(w, http.StatusNotFound, "not_found", "That file could not be read.")
		return
	}
	kind := mime.TypeByExtension(filepath.Ext(file))
	if kind == "" {
		kind = http.DetectContentType(data)
	}
	w.Header().Set("Content-Type", kind)
	w.Header().Set("Cache-Control", "no-store")
	http.ServeContent(w, r, filepath.Base(file), info.ModTime(), bytes.NewReader(data))
}

type extensionCallerInfo struct {
	Kind  string `json:"kind"`
	Actor string `json:"actor"`
}

func (d *Daemon) extensionActionHandler(w http.ResponseWriter, r *http.Request) {
	id, action := r.PathValue("id"), r.PathValue("action")
	loaded, ok := d.extensions.find(id)
	if !ok {
		writeAPIError(w, http.StatusNotFound, "not_found", "No extension "+id+".")
		return
	}
	if !slices.Contains(loaded.host.Actions, action) {
		writeAPIError(w, http.StatusNotFound, "not_found", "Extension "+id+" has no action "+action+".")
		return
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, extensionActionBodyLimit))
	if err != nil {
		writeAPIError(w, http.StatusRequestEntityTooLarge, "too_large", "The action input is larger than 1 MiB.")
		return
	}
	input := json.RawMessage("{}")
	if len(bytes.TrimSpace(body)) > 0 {
		if !json.Valid(body) {
			writeAPIError(w, http.StatusBadRequest, "invalid", "The action input must be JSON.")
			return
		}
		input = body
	}
	p := principalFromRequest(r)
	ctx, cancel := context.WithTimeout(r.Context(), extensionActionLimit)
	defer cancel()
	var reply struct {
		Result json.RawMessage `json:"result"`
	}
	err = d.extensions.host.Client().Call(ctx, "action", map[string]any{"id": id, "name": action, "input": input, "caller": extensionCallerInfo{Kind: string(p.Kind), Actor: p.actor()}}, &reply)
	if err != nil {
		writeExtensionError(w, err)
		return
	}
	if len(reply.Result) == 0 {
		reply.Result = json.RawMessage("null")
	}
	writeDashboardJSON(w, http.StatusOK, map[string]json.RawMessage{"result": reply.Result})
}

func writeExtensionError(w http.ResponseWriter, err error) {
	var hostErr *nodehost.Error
	var callErr *extensionCallError
	switch {
	case errors.As(err, &callErr):
		status := map[string]int{"not_found": http.StatusNotFound, "invalid": http.StatusBadRequest, "conflict": http.StatusConflict}[callErr.code]
		writeAPIError(w, status, callErr.code, callErr.message)
	case errors.Is(err, nodehost.ErrNotRunning):
		writeAPIError(w, http.StatusServiceUnavailable, "unavailable", errExtensionHostDown.Error())
	case errors.Is(err, context.DeadlineExceeded):
		writeAPIError(w, http.StatusGatewayTimeout, "timed_out", "The extension did not answer within 30 seconds.")
	case errors.As(err, &hostErr):
		status := http.StatusBadGateway
		switch hostErr.Code {
		case "not_found":
			status = http.StatusNotFound
		case "invalid":
			status = http.StatusBadRequest
		case "unavailable":
			status = http.StatusServiceUnavailable
		}
		writeAPIError(w, status, hostErr.Code, hostErr.Message)
	default:
		writeAPIError(w, http.StatusBadGateway, "failed", err.Error())
	}
}

func (d *Daemon) apiExtensionsHandler(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		writeDashboardJSON(w, http.StatusOK, d.extensionsView())
	case http.MethodPost:
		var request struct {
			Action    string            `json:"action"`
			ID        string            `json:"id"`
			Mount     string            `json:"mount"`
			Key       *proxyacct.KeyRef `json:"key"`
			Add       []string          `json:"add"`
			Remove    []string          `json:"remove"`
			SessionID string            `json:"sessionId"`
		}
		if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 16<<10)).Decode(&request); err != nil {
			writeAPIError(w, http.StatusBadRequest, "invalid", "Send {\"action\": \"reload\"}, {\"action\": \"approve\", \"id\": \"<extension>\"}, {\"action\": \"key\", \"id\": \"<extension>\", \"mount\": \"<mount>\", \"key\": {...}} or {\"action\": \"ledgers\", \"id\": \"<extension>\", \"add\": [\"<project>\"], \"remove\": [\"<project>\"]}.")
			return
		}
		if (request.Action == "approve" || request.Action == "key" || request.Action == "ledgers") && strings.TrimSpace(request.SessionID) != "" {
			writeActionResult(w, actionResult{}, d.askPersonToGrant(request.SessionID, extensionGrantRequest{Kind: request.Action, ID: request.ID, Mount: request.Mount, Key: request.Key, Add: request.Add, Remove: request.Remove}))
			return
		}
		switch request.Action {
		case "reload", "mounts":
		case "approve":
			if err := d.approveExtension(request.ID); err != nil {
				writeAPIError(w, http.StatusBadRequest, "invalid", err.Error())
				return
			}
		case "key":
			if err := d.setExtensionMountKey(request.ID, request.Mount, request.Key); err != nil {
				writeAPIError(w, http.StatusBadRequest, "invalid", err.Error())
				return
			}
		case "ledgers":
			if err := d.setExtensionLedgers(request.ID, request.Add, request.Remove); err != nil {
				writeAPIError(w, http.StatusBadRequest, "invalid", err.Error())
				return
			}
		case "install":
			if err := d.installExtension(r.Context(), request.ID); err != nil {
				writeActionResult(w, actionResult{}, err)
				return
			}
			writeDashboardJSON(w, http.StatusOK, d.extensionsView())
			return
		default:
			writeAPIError(w, http.StatusBadRequest, "invalid", "Unknown action "+request.Action+"; use reload, approve, key, ledgers or install.")
			return
		}
		if request.Action == "approve" || request.Action == "key" || request.Action == "ledgers" {
			d.settleExtensionGrants()
		}
		if err := d.syncExtensionMounts(); err != nil {
			d.log.Printf("extensions: %s: update the web apps: %s", request.Action, err)
			writeAPIError(w, http.StatusInternalServerError, "internal_error", "Agenthail couldn't update the extensions' web apps; it will try again.")
			return
		}
		if request.Action != "key" && request.Action != "mounts" && request.Action != "ledgers" {
			if err := d.reloadExtensions(r.Context()); err != nil {
				d.log.Printf("extensions: %s: reload: %s", request.Action, err)
				writeAPIError(w, http.StatusServiceUnavailable, "unavailable", "Extensions couldn't reload right now; try again in a moment.")
				return
			}
		}
		writeDashboardJSON(w, http.StatusOK, d.extensionsView())
	default:
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET or POST.")
	}
}

// onDisk reads the extension's manifest as it is now, so the person approves
// what they can read, not a cached copy.
func (d *Daemon) onDisk(id string) (extension.Extension, error) {
	if d.extensions == nil {
		return extension.Extension{}, errExtensionsOff
	}
	if !extension.ValidID(id) {
		return extension.Extension{}, errors.New("no extension " + id)
	}
	found, err := extension.Discover(extension.Workspace(d.extensions.home))
	if err != nil {
		return extension.Extension{}, err
	}
	for _, ext := range found {
		if ext.ID != id {
			continue
		}
		if ext.Err != nil {
			return extension.Extension{}, errors.New("extension " + id + " is not valid: " + ext.Err.Error())
		}
		return ext, nil
	}
	return extension.Extension{}, errors.New("no extension " + id + " in " + strings.TrimSuffix(extension.Workspace(d.extensions.home), "/"))
}

func (d *Daemon) approveExtension(id string) error {
	ext, err := d.onDisk(id)
	if err != nil {
		d.log.Printf("extensions: approve %s: %s", id, err)
		return errors.New("This extension can't load or was removed, so nothing was approved.")
	}
	if err := d.extensions.approvals.Grant(id, ext.Manifest); err != nil {
		d.log.Printf("extensions: approve %s: %s", id, err)
		return errors.New("Agenthail couldn't save the approval for " + ext.Manifest.Label + ", so nothing was approved.")
	}
	return nil
}

func (d *Daemon) setExtensionMountKey(id, name string, key *proxyacct.KeyRef) error {
	ext, err := d.onDisk(id)
	if err != nil {
		return err
	}
	index := slices.IndexFunc(ext.Manifest.Mounts, func(mount extension.Mount) bool { return mount.Name == name })
	if index < 0 {
		return errors.New("extension " + id + " declares no mount " + name)
	}
	if key != nil {
		if err := key.Validate(); err != nil {
			return errors.New("the key " + err.Error())
		}
	}
	return d.extensions.approvals.SetKey(id, ext.Manifest.Mounts[index], key)
}

func (d *Daemon) apiExtensionHistoryHandler(w http.ResponseWriter, r *http.Request) {
	history, err := d.extensionHistory()
	if err != nil {
		writeAPIError(w, http.StatusServiceUnavailable, "unavailable", err.Error())
		return
	}
	var ids []string
	if id := r.URL.Query().Get("id"); id != "" {
		if !extension.ValidID(id) {
			writeAPIError(w, http.StatusBadRequest, "invalid", "Not an extension id: "+id+".")
			return
		}
		ids = append(ids, id)
	}
	changes := []extension.Change{}
	if history != nil {
		limit := 50
		if n, err := strconv.Atoi(r.URL.Query().Get("limit")); err == nil && n > 0 && n <= 500 {
			limit = n
		}
		if changes, err = history.Log(limit, "HEAD", ids...); err != nil {
			writeAPIError(w, http.StatusInternalServerError, "internal_error", err.Error())
			return
		}
	}
	listed := make([]extensionChangeView, 0, len(changes))
	for _, change := range changes {
		listed = append(listed, d.extensionChangeView(history, change))
	}
	writeDashboardJSON(w, http.StatusOK, map[string]any{"changes": listed})
}

type extensionChangeView struct {
	extension.Change
	Checks []string `json:"checks,omitempty"`
}

func (d *Daemon) extensionChangeView(history *extension.History, change extension.Change) extensionChangeView {
	if change.Root {
		return extensionChangeView{Change: change}
	}
	return extensionChangeView{Change: change, Checks: d.extensionChecks(history, change)}
}

const extensionPatchLimit = 256 << 10

func (d *Daemon) apiExtensionChangeHandler(w http.ResponseWriter, r *http.Request) {
	history, err := d.extensionHistory()
	if err != nil {
		writeAPIError(w, http.StatusServiceUnavailable, "unavailable", err.Error())
		return
	}
	if history == nil {
		writeAPIError(w, http.StatusNotFound, "not_found", "There is no extensions folder.")
		return
	}
	rev := r.PathValue("rev")
	changes, err := history.Log(1, rev)
	if err != nil || len(changes) == 0 {
		writeAPIError(w, http.StatusNotFound, "not_found", "Unknown change "+rev+".")
		return
	}
	patch, truncated, err := history.Patch(changes[0].Rev, extensionPatchLimit)
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "internal_error", err.Error())
		return
	}
	writeDashboardJSON(w, http.StatusOK, map[string]any{"change": d.extensionChangeView(history, changes[0]), "patch": patch, "truncated": truncated})
}

func (d *Daemon) apiExtensionUndoHandler(w http.ResponseWriter, r *http.Request) {
	undone, err := d.undoExtensionChange(r.Context(), r.PathValue("rev"))
	if err != nil {
		writeActionResult(w, actionResult{}, err)
		return
	}
	writeDashboardJSON(w, http.StatusOK, map[string]any{"undone": undone.Reverted, "removed": undone.Removed})
}

func (d *Daemon) extensionSourcesHandler(w http.ResponseWriter, r *http.Request) {
	d.readExtensionSources(w, r.Context(), r.PathValue("id"), r.URL.Query().Get("name"), false)
}

func (d *Daemon) readExtensionSources(w http.ResponseWriter, ctx context.Context, id, name string, forViews bool) {
	notShared := func() {
		writeAPIError(w, http.StatusForbidden, "not_shared_with_views", "Extension "+id+" does not share a source named "+name+" with views; its server registers it with ah.source({name, views: true, ...}) to share it.")
	}
	loaded, ok := d.extensions.snapshot(id)
	if !ok {
		if forViews {
			notShared()
			return
		}
		writeAPIError(w, http.StatusNotFound, "not_found", "No extension "+id+".")
		return
	}
	if loaded.host.State != "loaded" {
		writeAPIError(w, http.StatusServiceUnavailable, "unavailable", "Extension "+id+" is "+loaded.host.State+"; its sources come back once it loads.")
		return
	}
	params := map[string]any{"id": id}
	if name != "" {
		params["name"] = name
	}
	if forViews {
		params["views"] = true
	}
	ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	var reply json.RawMessage
	if err := d.extensions.host.Client().Call(ctx, "sources", params, &reply); err != nil {
		if hostErr, ok := errors.AsType[*nodehost.Error](err); ok {
			switch {
			case forViews && (hostErr.Code == "not_shared" || hostErr.Code == "not_found"):
				notShared()
				return
			case hostErr.Code == "not_found":
				writeAPIError(w, http.StatusNotFound, "not_found", hostErr.Message)
				return
			}
		}
		writeAPIError(w, http.StatusServiceUnavailable, "unavailable", "The extension host did not answer: "+err.Error())
		return
	}
	w.Header().Set("Cache-Control", "no-store")
	writeDashboardJSON(w, http.StatusOK, reply)
}
