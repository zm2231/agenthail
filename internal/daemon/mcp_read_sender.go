package daemon

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/agentroles"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/targets"
)

const senderReadWindow = 72 * time.Hour

// mcpReadSender admits a read refused as out of scope when the session it
// names, here or on a paired host, sent the caller a message of its own in
// the last senderReadWindow and the caller's role holds sender-read. The
// delivery record on the caller's host proves the message for either.
func (d *Daemon) mcpReadSender(ctx context.Context, caller *mcpCaller, ref string, refused error) (*surface.Session, *targets.Remote, string, error) {
	var refusal *mcpRefusal
	if !errors.As(refused, &refusal) || refusal.Code != "out_of_scope" || refusal.Detail["rule"] != "not_visible" {
		return nil, nil, "", refused
	}
	var session *surface.Session
	var remote *targets.Remote
	sender := refusal.target
	if _, rawID, qualified := hosts.Split(sender); qualified {
		_, found, err := d.mcpTargets(caller).Resolve(ctx, strings.TrimSpace(ref))
		if err != nil || found == nil || found.ID != refusal.target {
			return nil, nil, "", refused
		}
		remote, sender = found, rawID
	} else {
		owner, err := d.Registry.SessionHost(sender)
		if err != nil {
			return nil, nil, "", err
		}
		archived, err := d.Registry.SessionArchived(sender)
		if err != nil {
			return nil, nil, "", err
		}
		if owner != "" || archived {
			return nil, nil, "", refused
		}
		if session, err = d.Registry.Session(sender); err != nil {
			return nil, nil, "", refused
		}
	}
	if _, agenthail := surface.AgenthailSender(sender, ""); agenthail {
		return nil, nil, "", refused
	}
	messaged, err := d.Registry.DeliveredFromSince(sender, caller.session.ID, time.Now().Add(-senderReadWindow))
	if err != nil {
		return nil, nil, "", err
	}
	if !messaged {
		unsent := *refusal
		unsent.Message = strings.TrimSuffix(refusal.Message, ".") + ", and has not messaged you in the last 72 hours."
		return nil, nil, "", &unsent
	}
	notice, err := roleGate(caller, agentroles.SenderRead, fmt.Sprintf("Read %s, which messaged it", ref), fmt.Sprintf("%s messaged you, but your role does not read the sessions that message it; a lead role does (sender-read).", ref))
	if err != nil {
		return nil, nil, "", err
	}
	if err := d.Registry.RecordHistory(registry.HistoryEntry{Kind: "mcp", SessionID: refusal.target, SourceSessionID: caller.session.ID, Message: "agenthail_read rule=sender", Result: "ok"}); err != nil {
		d.log.Printf("mcp: audit agenthail_read: %s", err)
	}
	return session, remote, notice, nil
}
