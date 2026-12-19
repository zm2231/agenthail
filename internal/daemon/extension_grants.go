package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"net/http"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/atomicfile"
	"github.com/zm2231/agenthail/internal/extension"
	"github.com/zm2231/agenthail/internal/proxyacct"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	extensionGrantYes = "approve"
	extensionGrantNo  = "decline"
)

// An extensionGrant is what an agent asked the person to approve. It holds
// the manifest or upstream the person was shown, so an answer applies only
// to that and never to whatever the folder holds by then.
type extensionGrant struct {
	SessionID string             `json:"sessionId"`
	Kind      string             `json:"kind"`
	ID        string             `json:"id"`
	Manifest  extension.Manifest `json:"manifest,omitzero"`
	Mount     string             `json:"mount,omitempty"`
	Upstream  string             `json:"upstream,omitempty"`
	Key       *proxyacct.KeyRef  `json:"key,omitempty"`
	// Ledger keys, resolved when the person was asked.
	AddLedgers    []string `json:"addLedgers,omitempty"`
	RemoveLedgers []string `json:"removeLedgers,omitempty"`
}

type extensionGrants struct {
	path string
	mu   sync.Mutex
}

func (g *extensionGrants) read() (map[string]extensionGrant, error) {
	data, err := os.ReadFile(g.path)
	if errors.Is(err, fs.ErrNotExist) {
		return map[string]extensionGrant{}, nil
	}
	if err != nil {
		return nil, err
	}
	grants := map[string]extensionGrant{}
	return grants, json.Unmarshal(data, &grants)
}

func (g *extensionGrants) write(grants map[string]extensionGrant) error {
	data, err := json.MarshalIndent(grants, "", "  ")
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(g.path), 0o700); err != nil {
		return err
	}
	return atomicfile.Write(g.path, append(data, '\n'), 0o600)
}

// askPersonToGrant refuses an approve or key run from inside a session and
// raises an ask the person answers with one tap instead. The same request
// while its ask is open gets that ask back.
func (d *Daemon) askPersonToGrant(sessionID string, want extensionGrantRequest) error {
	kind, id, mountName, key := want.Kind, want.ID, want.Mount, want.Key
	session, err := d.Registry.Session(strings.TrimSpace(sessionID))
	if err != nil {
		return actionFailed(http.StatusForbidden, "ask_the_person", "Only the person approves extensions and names keys; ask them.")
	}
	ext, err := d.onDisk(id)
	if err != nil {
		return invalidRequest(err.Error())
	}
	grant := extensionGrant{SessionID: session.ID, Kind: kind, ID: id}
	var question, does string
	switch kind {
	case "approve":
		grant.Manifest = ext.Manifest
		waits := d.extensionWaitsFor(id)
		if waits == "" {
			return invalidRequest("extension " + id + " has nothing waiting for approval")
		}
		question = fmt.Sprintf("Approve %s? It asks to %s.", ext.Manifest.Label, waits)
		does = "Grant what " + ext.Manifest.Label + " asks for now"
	case "key":
		index := slices.IndexFunc(ext.Manifest.Mounts, func(mount extension.Mount) bool { return mount.Name == mountName })
		if index < 0 {
			return invalidRequest("extension " + id + " declares no mount " + mountName)
		}
		mount := ext.Manifest.Mounts[index]
		if key != nil {
			if err := key.Validate(); err != nil {
				return invalidRequest("the key " + err.Error())
			}
		}
		grant.Mount, grant.Upstream, grant.Key = mount.Name, mount.Upstream, key
		if key == nil {
			question = fmt.Sprintf("Forget the key %s uses for %s?", ext.Manifest.Label, mount.MountName())
		} else {
			question = fmt.Sprintf("Send %s to %s for %s's %s?", key.Describe(), mount.Upstream, ext.Manifest.Label, mount.MountName())
		}
		does = "Agenthail reads it when a request needs it"
	case "ledgers":
		change, err := d.extensionLedgerChange(ext, want.Add, want.Remove)
		if err != nil {
			return invalidRequest(err.Error())
		}
		grant.AddLedgers, grant.RemoveLedgers = change.add, change.remove
		question = change.question(ext.Manifest.Label)
		does = "Applies to " + ext.Manifest.Label + " only"
	}
	if len([]rune(question)) > registry.MaxAskQuestion {
		return actionFailed(http.StatusForbidden, "ask_the_person", "Only the person can do this, and it is too long to show in an ask; ask them to approve it in the Apps page or run the command from their own shell.")
	}
	g := d.extensions.grants
	g.mu.Lock()
	defer g.mu.Unlock()
	grants, err := g.read()
	if err != nil {
		return err
	}
	for askID, held := range grants {
		if !reflect.DeepEqual(held, grant) {
			continue
		}
		if ask, found, err := d.Registry.Ask(askID); err == nil && found && ask.State == registry.AskOpen {
			return actionFailed(http.StatusForbidden, "ask_the_person", "Only the person can do this. They were already asked ("+askID+").")
		}
	}
	title := "Approve " + ext.Manifest.Label
	switch kind {
	case "key":
		title = "Name a key for " + ext.Manifest.Label
	case "ledgers":
		title = "Choose the projects " + ext.Manifest.Label + " reaches"
	}
	ask, err := d.Registry.RaiseAsk(registry.Ask{SessionID: session.ID, Origin: registry.AskOriginExtensionGrant, Title: clipText(title, registry.MaxAskTitle), Questions: []registry.AskQuestion{{
		Question:    question,
		Options:     []registry.AskOption{{ID: extensionGrantYes, Label: "Approve", Does: clipText(does, registry.MaxAskDoes)}, {ID: extensionGrantNo, Label: "Decline"}},
		Recommended: extensionGrantNo,
	}}, RoutedTo: registry.AskToPerson}, time.Now())
	if err != nil {
		return err
	}
	grants[ask.ID] = grant
	if err := g.write(grants); err != nil {
		return err
	}
	d.announceAsk(ask)
	if err := d.Registry.MarkAskAnnounced(ask.ID, time.Now()); err != nil {
		d.log.Printf("extensions: mark %s told: %s", ask.ID, err)
	}
	d.publishAsk(session.ID)
	return actionFailed(http.StatusForbidden, "ask_the_person", "Only the person can do this. They were asked on their devices ("+ask.ID+"); it applies when they approve.")
}

func (d *Daemon) openApprovalAsks() map[string]extensionApprovalAsk {
	asks := map[string]extensionApprovalAsk{}
	g := d.extensions.grants
	g.mu.Lock()
	grants, err := g.read()
	g.mu.Unlock()
	if err != nil {
		return asks
	}
	oldest := map[string]time.Time{}
	for _, askID := range slices.Sorted(maps.Keys(grants)) {
		grant := grants[askID]
		if grant.Kind != extensionGrantYes {
			continue
		}
		ask, found, err := d.Registry.Ask(askID)
		if err != nil || !found || ask.State != registry.AskOpen {
			continue
		}
		if at, held := oldest[grant.ID]; held && !ask.CreatedAt.Before(at) {
			continue
		}
		oldest[grant.ID] = ask.CreatedAt
		asks[grant.ID] = extensionApprovalAsk{ID: askID, SessionID: grant.SessionID}
	}
	return asks
}

// No session answers for the person here, not even one that may act for
// them elsewhere: the session asking could otherwise approve its own request.
func answeredByThePerson(p principal, by string) bool {
	return p.Kind != principalSession && by == registry.AskToPerson
}

func (d *Daemon) answerExtensionGrant(ctx context.Context, ask registry.Ask, response surface.Response, p principal, by string) (actionResult, error) {
	if !answeredByThePerson(p, by) {
		return actionResult{}, actionFailed(http.StatusForbidden, "forbidden", "only the person approves extensions")
	}
	if len(response.Choices) != 1 || (response.Choices[0] != extensionGrantYes && response.Choices[0] != extensionGrantNo) {
		return actionResult{}, invalidRequest("choose approve or decline")
	}
	choice := response.Choices[0]
	g := d.extensions.grants
	g.mu.Lock()
	defer g.mu.Unlock()
	grants, err := g.read()
	if err != nil {
		d.log.Printf("extensions: read the pending requests: %s", err)
		return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", "Agenthail couldn't read this request, so nothing changed; try again.")
	}
	grant, ok := grants[ask.ID]
	if !ok {
		return actionResult{}, staleRequest()
	}
	var mount extension.Mount
	var label string
	if choice == extensionGrantYes {
		if mount, label, err = d.checkExtensionGrant(grant); err != nil {
			return actionResult{}, conflict(err.Error())
		}
	}
	claimed, err := d.Registry.ClaimAsk(ask.ID, registry.AskAnswer{Answers: map[string]string{ask.Questions[0].Question: choice}}, registry.AskToPerson, p.actor(), time.Now())
	if err != nil {
		d.log.Printf("extensions: close answered request %s: %s", ask.ID, err)
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", "Agenthail couldn't record your answer, so nothing changed; try again.")
	}
	if !claimed {
		return actionResult{}, staleRequest()
	}
	if choice == extensionGrantYes {
		if err := d.writeExtensionGrant(grant, mount); err != nil {
			d.log.Printf("extensions: save %s for %s: %s", grant.Kind, grant.ID, err)
			said := "Agenthail couldn't save the approval for " + label + ", so nothing was approved."
			if grant.Kind == "key" {
				said = "Agenthail couldn't save the key for " + label + ", so no key was named."
			}
			if releaseErr := d.Registry.ReleaseAsk(ask.ID); releaseErr != nil {
				d.log.Printf("extensions: reopen %s: %s", ask.ID, releaseErr)
				said += " It shows as answered until Agenthail restarts and asks again."
			} else {
				said += " Try again."
			}
			return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", said)
		}
	}
	d.finishExtensionGrant(grants, ask.ID)
	d.sendWithdraws()
	d.publishAsk(ask.SessionID)
	outcome := "declined"
	if choice == extensionGrantYes {
		outcome = "approved"
		d.background.start(func(ctx context.Context) {
			if err := d.syncExtensionMounts(); err != nil {
				d.log.Printf("extensions: sync mounts after %s: %s", ask.ID, err)
			}
			if grant.Kind == "approve" {
				if err := d.reloadExtensions(ctx); err != nil && !errors.Is(err, errExtensionHostDown) {
					d.log.Printf("extensions: reload after %s: %s", ask.ID, err)
				}
			}
		})
	}
	return actionOK(map[string]any{"ok": true, "result": map[string]any{"requestId": ask.ID, "outcome": outcome}}), nil
}

// The folder may have changed since the ask was raised; the person approved
// what they were shown, so anything else is refused, before the ask is
// claimed, so the ask stays open to be declined.
func (d *Daemon) checkExtensionGrant(grant extensionGrant) (extension.Mount, string, error) {
	ext, err := d.onDisk(grant.ID)
	if err != nil {
		d.log.Printf("extensions: answer for %s: %s", grant.ID, err)
		return extension.Mount{}, "", errors.New("This extension can't load any more or was removed since you were asked, so nothing changed")
	}
	label := ext.Manifest.Label
	switch grant.Kind {
	case "approve":
		if !reflect.DeepEqual(ext.Manifest, grant.Manifest) {
			return extension.Mount{}, label, errors.New(label + " asks for something different since you were asked, so nothing was approved")
		}
		return extension.Mount{}, label, nil
	case "key":
		index := slices.IndexFunc(ext.Manifest.Mounts, func(mount extension.Mount) bool { return mount.Name == grant.Mount })
		if index < 0 || ext.Manifest.Mounts[index].Upstream != grant.Upstream {
			return extension.Mount{}, label, errors.New(label + " changed where it sends the key since you were asked, so no key was named")
		}
		mount := ext.Manifest.Mounts[index]
		granted, err := d.extensions.approvals.Granted(grant.ID)
		if err != nil {
			d.log.Printf("extensions: read approvals for %s: %s", grant.ID, err)
			return extension.Mount{}, label, errors.New("Agenthail couldn't read what " + label + " is approved for, so no key was named")
		}
		if _, approved := granted.MountApproved(mount); !approved {
			return extension.Mount{}, label, errors.New("Approve " + label + "'s " + mount.MountName() + " first; no key was named")
		}
		return mount, label, nil
	case "ledgers":
		granted, err := d.extensions.approvals.Granted(grant.ID)
		if err != nil {
			d.log.Printf("extensions: read approvals for %s: %s", grant.ID, err)
			return extension.Mount{}, label, errors.New("Agenthail couldn't read what " + label + " is approved for, so nothing changed")
		}
		if !slices.Contains(ext.Manifest.Capabilities, extension.LedgerCapability) || !slices.Contains(granted.Capabilities, extension.LedgerCapability) {
			return extension.Mount{}, label, errors.New("Approve " + label + "'s ledger access first; nothing changed")
		}
		return extension.Mount{}, label, nil
	}
	return extension.Mount{}, label, errors.New("unknown grant " + grant.Kind)
}

func (d *Daemon) writeExtensionGrant(grant extensionGrant, mount extension.Mount) error {
	switch grant.Kind {
	case "key":
		return d.extensions.approvals.SetKey(grant.ID, mount, grant.Key)
	case "ledgers":
		_, err := d.extensions.approvals.SetLedgers(grant.ID, grant.AddLedgers, grant.RemoveLedgers)
		return err
	}
	return d.extensions.approvals.Grant(grant.ID, grant.Manifest)
}

func (d *Daemon) extensionGrantInEffect(grant extensionGrant) (bool, error) {
	granted, err := d.extensions.approvals.Granted(grant.ID)
	if err != nil {
		return false, err
	}
	switch grant.Kind {
	case "key":
		held, ok := granted.Mounts[grant.Mount]
		return ok && held.Upstream == grant.Upstream && reflect.DeepEqual(held.Key, grant.Key), nil
	case "ledgers":
		for _, key := range grant.AddLedgers {
			if !granted.ReachesLedger(key) {
				return false, nil
			}
		}
		return !slices.ContainsFunc(grant.RemoveLedgers, granted.ReachesLedger), nil
	}
	if !slices.Equal(granted.Capabilities, slices.Sorted(slices.Values(grant.Manifest.Capabilities))) || len(granted.Mounts) != len(grant.Manifest.Mounts) {
		return false, nil
	}
	for _, mount := range grant.Manifest.Mounts {
		if _, ok := granted.MountApproved(mount); !ok {
			return false, nil
		}
	}
	return true, nil
}

// finishExtensionGrant forgets a settled grant and records its ask applied;
// the caller holds the grants lock.
func (d *Daemon) finishExtensionGrant(grants map[string]extensionGrant, askID string) {
	delete(grants, askID)
	if err := d.extensions.grants.write(grants); err != nil {
		d.log.Printf("extensions: forget answered grant %s: %s", askID, err)
	}
	if err := d.Registry.RecordAskApplied(askID, "applied", "", time.Now()); err != nil {
		d.log.Printf("extensions: record the answer to %s: %s", askID, err)
	}
}

// settleExtensionGrants finishes each grant ask a stopped daemon left
// answered but not applied: a decline, or an approval already saved, is
// recorded; an approval that was not saved reopens its ask. An open ask the
// person already granted another way, in the Apps page or with agenthail
// extensions, is closed as approved by them.
func (d *Daemon) settleExtensionGrants() {
	if d.extensions == nil {
		return
	}
	g := d.extensions.grants
	g.mu.Lock()
	defer g.mu.Unlock()
	grants, err := g.read()
	if err != nil {
		d.log.Printf("extensions: read grants: %s", err)
		return
	}
	finished := false
	defer func() {
		if finished {
			d.sendWithdraws()
		}
	}()
	for _, askID := range slices.Sorted(maps.Keys(grants)) {
		ask, found, err := d.Registry.Ask(askID)
		if err != nil || !found || len(ask.Questions) == 0 {
			continue
		}
		if ask.State == registry.AskOpen {
			if d.closeGrantInEffect(grants, ask) {
				finished = true
			}
			continue
		}
		if ask.State != registry.AskAnswered || !ask.AppliedAt.IsZero() {
			continue
		}
		applied := ask.Answer.Answers[ask.Questions[0].Question] != extensionGrantYes
		if !applied {
			if applied, err = d.extensionGrantInEffect(grants[askID]); err != nil {
				d.log.Printf("extensions: read approvals for %s: %s", askID, err)
				continue
			}
		}
		if applied {
			d.finishExtensionGrant(grants, askID)
			finished = true
			continue
		}
		if err := d.Registry.ReleaseAsk(askID); err != nil {
			d.log.Printf("extensions: reopen %s: %s", askID, err)
			continue
		}
		d.publishAsk(ask.SessionID)
	}
}

func (d *Daemon) closeGrantInEffect(grants map[string]extensionGrant, ask registry.Ask) bool {
	grant := grants[ask.ID]
	if grant.Kind == "" {
		return false
	}
	inEffect, err := d.extensionGrantInEffect(grant)
	if err != nil {
		d.log.Printf("extensions: read approvals for %s: %s", ask.ID, err)
		return false
	}
	if !inEffect {
		return false
	}
	claimed, err := d.Registry.ClaimAsk(ask.ID, registry.AskAnswer{Answers: map[string]string{ask.Questions[0].Question: extensionGrantYes}}, registry.AskToPerson, "granted outside the ask", time.Now())
	if err != nil {
		d.log.Printf("extensions: close granted request %s: %s", ask.ID, err)
		return false
	}
	if !claimed {
		return false
	}
	d.finishExtensionGrant(grants, ask.ID)
	d.publishAsk(ask.SessionID)
	return true
}

func clipText(text string, limit int) string {
	runes := []rune(text)
	if len(runes) <= limit {
		return text
	}
	return string(runes[:limit-1]) + "…"
}
