package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"slices"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/broadcast"
	"github.com/zm2231/agenthail/internal/extension"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/proxyacct"
)

// An extension records what happens elsewhere; it never stands in for the
// agent that holds an item or the reviewer that settles it.
var extensionLedgerActions = []ledger.WorkAction{
	ledger.WorkAdd, ledger.WorkComment, ledger.WorkEdit,
	ledger.WorkBlock, ledger.WorkUnblock, ledger.WorkPark, ledger.WorkUnpark,
	ledger.WorkClose, ledger.WorkReopen,
}

var extensionLedgerCapabilities = []string{"ledger.read", "ledger.write"}

func extensionCallerCapabilities(held []string) []string {
	if slices.Contains(held, extension.LedgerCapability) {
		return append(slices.Clone(held), extensionLedgerCapabilities...)
	}
	return held
}

// extensionLedgerKey is the ledger an extension names, which the person must
// have granted it; an extension is in no project, so it always names one.
func (d *Daemon) extensionLedgerKey(caller *mcpCaller, selector string) (string, error) {
	selector = strings.TrimSpace(selector)
	if selector == "" {
		return "", refuse("invalid", "An extension names the project whose ledger it works on.")
	}
	named, err := broadcast.FindProject(d.Registry, selector)
	if err != nil {
		return "", refuse("not_found", err.Error()+"; agenthail_projects lists the projects.")
	}
	key, err := d.projectLedgerKey(named)
	if err != nil {
		return "", err
	}
	if key == "" {
		return "", refuse("not_found", named.DisplayName+" has no ledger.")
	}
	grant, err := d.extensions.approvals.Granted(caller.extension)
	if err != nil {
		return "", err
	}
	if !grant.ReachesLedger(key) {
		return "", refuse("capability_missing", "The person has not let this extension reach "+named.DisplayName+"'s ledger; they grant it with agenthail extensions ledgers "+caller.extension+" +"+named.ID+".")
	}
	return key, nil
}

func extensionLedgerWriteRefusal(op string, request map[string]any) error {
	if op != "work" {
		return refuse("capability_missing", "An extension writes only work items: op work.")
	}
	action, _ := request["action"].(string)
	if !slices.Contains(extensionLedgerActions, ledger.WorkAction(action)) {
		names := make([]string, len(extensionLedgerActions))
		for i, allowed := range extensionLedgerActions {
			names[i] = string(allowed)
		}
		return refuse("capability_missing", "An extension may "+strings.Join(names, ", ")+"; "+action+" belongs to the session that holds the item or the person.")
	}
	for _, key := range []string{"asLead", "forSession", "handoff", "takeover", "proof", "brief", "submits", "utteranceId", "clauseId"} {
		if _, set := request[key]; set {
			return refuse("capability_missing", "An extension cannot set "+key+".")
		}
	}
	change, _ := request["change"].(map[string]any)
	for key := range change {
		if !slices.Contains([]string{"text", "description", "addLabels", "removeLabels"}, key) {
			return refuse("capability_missing", "An extension edits only an item's text, description and labels, not "+key+".")
		}
	}
	return nil
}

type extensionGrantRequest struct {
	Kind, ID, Mount string
	Key             *proxyacct.KeyRef
	Add, Remove     []string
}

type extensionLedgerChange struct {
	add, remove           []string
	addNames, removeNames []string
}

func (c extensionLedgerChange) question(label string) string {
	switch {
	case len(c.add) > 0 && len(c.remove) > 0:
		return fmt.Sprintf("Let %s read and update the work in %s, and stop it reaching %s?", label, strings.Join(c.addNames, ", "), strings.Join(c.removeNames, ", "))
	case len(c.add) > 0:
		return fmt.Sprintf("Let %s read and update the work in %s?", label, strings.Join(c.addNames, ", "))
	}
	return fmt.Sprintf("Stop %s reaching the work in %s?", label, strings.Join(c.removeNames, ", "))
}

// extensionLedgerChange resolves the projects named to their ledgers, which
// is what a grant holds, so a project renamed later keeps its grant.
func (d *Daemon) extensionLedgerChange(ext extension.Extension, add, remove []string) (extensionLedgerChange, error) {
	if !slices.Contains(ext.Manifest.Capabilities, extension.LedgerCapability) {
		return extensionLedgerChange{}, fmt.Errorf("extension %s does not declare the %s capability", ext.ID, extension.LedgerCapability)
	}
	if len(add)+len(remove) == 0 {
		return extensionLedgerChange{}, errors.New("name a project to add (+<project>) or remove (-<project>)")
	}
	var change extensionLedgerChange
	resolve := func(selector string) (string, string, error) {
		named, err := broadcast.FindProject(d.Registry, strings.TrimSpace(selector))
		if err != nil {
			return "", "", err
		}
		key, err := d.projectLedgerKey(named)
		if err != nil {
			return "", "", err
		}
		if key == "" {
			return "", "", errors.New(named.DisplayName + " has no ledger")
		}
		return key, named.DisplayName, nil
	}
	for _, selector := range add {
		key, name, err := resolve(selector)
		if err != nil {
			return extensionLedgerChange{}, err
		}
		change.add, change.addNames = append(change.add, key), append(change.addNames, name)
	}
	for _, selector := range remove {
		key, name, err := resolve(selector)
		if err != nil {
			return extensionLedgerChange{}, err
		}
		change.remove, change.removeNames = append(change.remove, key), append(change.removeNames, name)
	}
	return change, nil
}

func (d *Daemon) setExtensionLedgers(id string, add, remove []string) error {
	ext, err := d.onDisk(id)
	if err != nil {
		return err
	}
	change, err := d.extensionLedgerChange(ext, add, remove)
	if err != nil {
		return err
	}
	_, err = d.extensions.approvals.SetLedgers(id, change.add, change.remove)
	return err
}

// Not through the event hub: every extension holding read.all reads that,
// granted the ledger or not.
func (d *Daemon) pumpExtensionLedgerChanges(ctx context.Context) {
	hub := d.ledgerChanges()
	id, wake, cancel := hub.subscribe("")
	defer cancel()
	pending := map[string]string{}
	retry := time.NewTimer(time.Hour)
	retry.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-wake:
			for _, change := range hub.take(id) {
				pending[change.ProjectKey] = change.Version
			}
		case <-retry.C:
		}
		for _, key := range slices.Sorted(maps.Keys(pending)) {
			if err := d.deliverExtensionLedgerChange(ctx, ledgerChange{ProjectKey: key, Version: pending[key]}); err != nil {
				retry.Reset(time.Second)
				break
			}
			delete(pending, key)
		}
	}
}

func (d *Daemon) deliverExtensionLedgerChange(ctx context.Context, change ledgerChange) error {
	r := d.extensions
	r.mu.Lock()
	up := r.up && !r.reloading
	var candidates []string
	for id, loaded := range r.loaded {
		if loaded.host.State == "loaded" && loaded.host.Events && slices.Contains(loaded.held, extension.LedgerCapability) {
			candidates = append(candidates, id)
		}
	}
	r.mu.Unlock()
	if !up {
		return errExtensionHostDown
	}
	release := r.approvals.Hold()
	defer release()
	var to []string
	for _, id := range candidates {
		grant, err := r.approvals.Granted(id)
		if err != nil {
			return err
		}
		if grant.ReachesLedger(change.ProjectKey) {
			to = append(to, id)
		}
	}
	if len(to) == 0 {
		return nil
	}
	data, err := json.Marshal(change)
	if err != nil {
		return err
	}
	slices.Sort(to)
	event := apiEvent{Type: "ledger.changed", Timestamp: time.Now().UTC(), EntityID: change.ProjectKey, Data: data}
	callCtx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	return r.host.Client().Call(callCtx, "events", map[string]any{"events": []apiEvent{event}, "to": to}, nil)
}
