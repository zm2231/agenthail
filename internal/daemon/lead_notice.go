package daemon

import (
	"errors"

	"github.com/zm2231/agenthail/internal/deliverypolicy"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/sessiontools"
	"github.com/zm2231/agenthail/internal/surface"
)

type noticeRecipient struct {
	sessionID string
	role      string
}

func (d *Daemon) noticeRecipient(session surface.Session) (noticeRecipient, bool) {
	projectID, where := "", ""
	if project, err := d.sessionProject(session); err == nil && project != nil {
		projectID, where = project.ID, project.DisplayName
	}
	id, role, ok := d.coordinator().PromptHearer(session.ID, projectID, where)
	return noticeRecipient{sessionID: id, role: role}, ok
}

func (d *Daemon) oversees(sourceID string, session surface.Session) bool {
	projectID, where := "", ""
	if project, err := d.sessionProject(session); err == nil && project != nil {
		projectID, where = project.ID, project.DisplayName
	}
	return d.coordinator().Oversees(sourceID, session.ID, projectID, where)
}

func (d *Daemon) sendNotice(to noticeRecipient, message, key string) (bool, error) {
	if used, err := d.Registry.DeliveryKeyUsed(key); err != nil || used {
		return false, err
	}
	busy := string(deliverypolicy.Steer)
	sessionID := d.storedSessionID(to.sessionID)
	if owner, err := d.Registry.SessionHost(sessionID); err != nil {
		return false, err
	} else if owner != "" {
		_, err := d.Registry.QueueHostSend(registry.HostSend{SessionID: sessionID, Message: message, Key: key, SourceSessionID: surface.SystemSessionID, BusyDelivery: busy})
		return err == nil, err
	}
	_, err := d.Registry.QueueMessageWithOptions(sessionID, message, key, surface.SendOptions{SourceSessionID: surface.SystemSessionID, BusyDelivery: busy})
	if errors.Is(err, registry.ErrSessionArchived) {
		return false, nil
	}
	return err == nil, err
}

// storedSessionID names a session as the registry stores it, from the id
// publicSessionID shows: a paired host's session is stored by its bare id.
func (d *Daemon) storedSessionID(id string) string {
	host, raw, qualified := hosts.Split(id)
	if !qualified {
		return id
	}
	if d.isLocalHostRef(host) {
		return raw
	}
	if owner, err := d.Registry.SessionHost(raw); err == nil && owner == host {
		return raw
	}
	return id
}

func (d *Daemon) answerTarget(sessionID string) string {
	if alias, err := d.Registry.ReverseAlias(sessionID); err == nil && alias != "" {
		return "@" + alias
	}
	return sessionID
}

// Qualified for a hearer on a paired host: a bare @alias there is ambiguous
// once a session on that host has the same alias.
func (d *Daemon) noticeTarget(sessionID, hearerID string) string {
	target := d.answerTarget(sessionID)
	if d.hearsFromAnotherHost(hearerID) {
		return hosts.Qualify(d.hostIdentity().ID, target)
	}
	return target
}

func (d *Daemon) hearsFromAnotherHost(hearerID string) bool {
	owner, err := d.Registry.SessionHost(hearerID)
	return err == nil && owner != ""
}

func (d *Daemon) askAddress(sessionID, hearerID string) (string, bool) {
	return d.noticeTarget(sessionID, hearerID), d.hearsFromAnotherHost(hearerID) || d.usesMCP(hearerID)
}

func (d *Daemon) usesMCP(sessionID string) bool {
	session, err := d.Registry.Session(sessionID)
	if err != nil {
		return false
	}
	return sessiontools.Has(d.Registry, *session, func() (string, error) {
		if session.Cwd == "" {
			return "", nil
		}
		project, err := d.sessionProject(*session)
		if err != nil || project == nil {
			return "", err
		}
		return project.ID, nil
	})
}
