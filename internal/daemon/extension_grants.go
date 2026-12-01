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
func (d *Daemon) askPersonToGrant(sessionID, kind, id, mountName string, key *proxyacct.KeyRef) error {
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
	if kind == "key" {
		title = "Name a key for " + ext.Manifest.Label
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
	claimed, err := d.Registry.ClaimAsk(ask.ID, registry.AskAnswer{Answers: map[string]string{ask.Questions[0].Question: choice}}, registry.AskToPerson, p.actor(), time.Now())
	if err != nil {
		d.log.Printf("extensions: close answered request %s: %s", ask.ID, err)
		said := "Agenthail couldn't record your answer, so nothing changed; try again."
		if choice == extensionGrantYes {
			said = "It was approved, but Agenthail couldn't close the request; it may still show as open."
		}
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", said)
	}
	if !claimed {
		return actionResult{}, staleRequest()
	}
	if choice == extensionGrantYes {
		if err := d.applyExtensionGrant(grant); err != nil {
			if releaseErr := d.Registry.ReleaseAsk(ask.ID); releaseErr != nil {
				d.log.Printf("extensions: reopen %s after a refused grant: %s", ask.ID, releaseErr)
			}
			return actionResult{}, conflict(err.Error())
		}
	}
	delete(grants, ask.ID)
	if err := g.write(grants); err != nil {
		d.log.Printf("extensions: forget answered grant %s: %s", ask.ID, err)
	}
	if err := d.Registry.RecordAskApplied(ask.ID, "applied", "", time.Now()); err != nil {
		d.log.Printf("extensions: record the answer to %s: %s", ask.ID, err)
	}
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
// what they were shown, so anything else is refused.
func (d *Daemon) applyExtensionGrant(grant extensionGrant) error {
	ext, err := d.onDisk(grant.ID)
	if err != nil {
		d.log.Printf("extensions: answer for %s: %s", grant.ID, err)
		return errors.New("This extension can't load any more or was removed since you were asked, so nothing changed")
	}
	switch grant.Kind {
	case "approve":
		if !reflect.DeepEqual(ext.Manifest, grant.Manifest) {
			return errors.New(ext.Manifest.Label + " asks for something different since you were asked, so nothing was approved")
		}
		if err := d.extensions.approvals.Grant(grant.ID, grant.Manifest); err != nil {
			d.log.Printf("extensions: approve %s: %s", grant.ID, err)
			return errors.New("Agenthail couldn't save the approval for " + ext.Manifest.Label + ", so nothing was approved")
		}
		return nil
	case "key":
		index := slices.IndexFunc(ext.Manifest.Mounts, func(mount extension.Mount) bool { return mount.Name == grant.Mount })
		if index < 0 || ext.Manifest.Mounts[index].Upstream != grant.Upstream {
			return errors.New(ext.Manifest.Label + " changed where it sends the key since you were asked, so no key was named")
		}
		mount := ext.Manifest.Mounts[index]
		if granted, err := d.extensions.approvals.Granted(grant.ID); err == nil {
			if _, approved := granted.MountApproved(mount); !approved {
				return errors.New("Approve " + ext.Manifest.Label + "'s " + mount.MountName() + " first; no key was named")
			}
		}
		if err := d.extensions.approvals.SetKey(grant.ID, mount, grant.Key); err != nil {
			d.log.Printf("extensions: key for %s %s: %s", grant.ID, mount.Name, err)
			return errors.New("Agenthail couldn't save the key for " + ext.Manifest.Label + ", so no key was named")
		}
		return nil
	}
	return errors.New("unknown grant " + grant.Kind)
}

func clipText(text string, limit int) string {
	runes := []rune(text)
	if len(runes) <= limit {
		return text
	}
	return string(runes[:limit-1]) + "…"
}
