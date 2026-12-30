package daemon

import (
	"context"
	"errors"
	"net/http"
	"slices"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/nodehost"
	"github.com/zm2231/agenthail/internal/projectresolve"
)

const (
	pluginWaitLimit = 40 * time.Second
	pluginRetry     = 2 * time.Second
	pluginAbsent    = time.Minute
)

// Plugins run in the extension host. followPlugins tells it the projects
// here, whose folders may hold plugins, and takes from it what plugins change
// of each project's ledger: at once when something moves there, and otherwise
// about every 20 seconds, for projects and names that changed here. While the
// host is away the last steps stand.
func (d *Daemon) followPlugins(ctx context.Context) {
	after := 0
	var told error
	for ctx.Err() == nil {
		seq, err := d.takePluginSteps(ctx, after)
		pause := time.Duration(0)
		var hostErr *nodehost.Error
		switch {
		case err == nil:
			after = seq
		case errors.As(err, &hostErr) && hostErr.Code == "unknown_method":
			pause = pluginAbsent
		default:
			after, pause = 0, pluginRetry
			if hostErr != nil && (told == nil || told.Error() != err.Error()) {
				d.log.Printf("plugins: %s", err)
			}
		}
		told = err
		select {
		case <-ctx.Done():
		case <-time.After(pause):
		}
	}
}

func (d *Daemon) takePluginSteps(ctx context.Context, after int) (int, error) {
	client := d.extensions.host.Client()
	waiting, cancel := context.WithTimeout(ctx, pluginWaitLimit)
	defer cancel()
	var moved struct {
		Seq int `json:"seq"`
	}
	if err := client.Call(waiting, "pluginsWait", map[string]any{"after": after}, &moved); err != nil {
		return 0, err
	}
	keys, err := projectresolve.NewLedgerKeys(d.Registry)
	if err != nil {
		return 0, err
	}
	added, err := keys.Added()
	if err != nil {
		return 0, err
	}
	if err := client.Call(waiting, "pluginProjects", map[string]any{"projects": added}, nil); err != nil {
		return 0, err
	}
	type project struct {
		Project string        `json:"project"`
		Steps   []ledger.Step `json:"steps"`
	}
	// Every ledger here, whether or not its project was added: what applies everywhere applies to each.
	ledgers, err := d.ledgerStore().ProjectKeys()
	if err != nil {
		return 0, err
	}
	for _, one := range added {
		ledgers = append(ledgers, one.ID)
	}
	slices.Sort(ledgers)
	asked := []project{}
	for _, key := range slices.Compact(ledgers) {
		if board, err := d.ledgerStore().Board(key); err == nil {
			asked = append(asked, project{Project: key, Steps: board.Steps()})
		}
	}
	var answer struct {
		Seq   int                      `json:"seq"`
		Steps map[string][]ledger.Step `json:"steps"`
	}
	if err := client.Call(waiting, "ledgerSteps", map[string]any{"projects": asked}, &answer); err != nil {
		return 0, err
	}
	d.ledgerStore().SetSteps(answer.Steps)
	return answer.Seq, nil
}

type pluginRequest struct {
	Action string `json:"action"`
	Plugin string `json:"plugin"`
	// Project is a project's ledger key: where a switch applies, or whose
	// folder holds the plugin being allowed. Empty is everywhere.
	Project string `json:"project"`
	// On is null to leave a switch to what applies everywhere.
	On *bool `json:"on"`
}

func pluginPlace(project string) string {
	if project == "" {
		return ""
	}
	return "project:" + project
}

var pluginWrite = personOnlyWrite{title: "Plugin change refused", tried: "tried to allow a plugin or turn one on or off", rule: "Which plugins run is the person's to decide", event: "plugins.refused"}

// A plugin is code that runs as the person, so agents, who can read the
// dashboard's token, only list them.
func (d *Daemon) localPluginsHandler(w http.ResponseWriter, r *http.Request) {
	if d.fromThePerson(w, r, pluginWrite) {
		d.servePlugins(w, r)
	}
}

func (d *Daemon) servePlugins(w http.ResponseWriter, r *http.Request) {
	if d.extensions == nil {
		writeAPIError(w, http.StatusServiceUnavailable, "unavailable", "Plugins do not run on this computer.")
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), extensionActionLimit)
	defer cancel()
	client := d.extensions.host.Client()
	if r.Method == http.MethodGet {
		var view map[string]any
		if err := client.Call(ctx, "plugins", nil, &view); err != nil {
			writeExtensionError(w, err)
			return
		}
		writeDashboardJSON(w, http.StatusOK, view)
		return
	}
	var req pluginRequest
	if !decodeLedgerWrite(w, r, &req) {
		return
	}
	var err error
	switch {
	case req.Plugin == "":
		writeAPIError(w, http.StatusBadRequest, "invalid", "Name the plugin.")
		return
	case req.Action == "switch":
		err = client.Call(ctx, "pluginSwitch", map[string]any{"plugin": req.Plugin, "place": pluginPlace(req.Project), "on": req.On}, nil)
	case req.Action == "allow" && req.Project != "" && req.On != nil:
		err = client.Call(ctx, "pluginAllow", map[string]any{"plugin": req.Plugin, "home": pluginPlace(req.Project), "on": *req.On}, nil)
	default:
		writeAPIError(w, http.StatusBadRequest, "invalid", "The actions are switch, and allow for a project's plugin.")
		return
	}
	if err != nil {
		writeExtensionError(w, err)
		return
	}
	writeDashboardJSON(w, http.StatusOK, map[string]bool{"ok": true})
}
