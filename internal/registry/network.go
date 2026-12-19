package registry

import (
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/google/uuid"
)

// The network is every computer paired with any of its members, and every
// device that joined through one. Each member keeps the whole list; two
// copies merge entry by entry, the later change winning, so members agree
// whatever order changes reach them in.
const (
	NetworkHost   = "host"
	NetworkDevice = "device"

	NetworkJoined  = "member"
	NetworkRemoved = "removed"

	networkDevicePrefix = "device:"
)

type NetworkMember struct {
	Subject   string `json:"subject"`
	Kind      string `json:"kind"`
	Name      string `json:"name,omitempty"`
	State     string `json:"state"`
	ChangedAt int64  `json:"changedAt"`
	ChangedBy string `json:"changedBy"`
}

func DeviceSubject(networkID string) string {
	return networkDevicePrefix + networkID
}

func NetworkDeviceID(subject string) (string, bool) {
	id, ok := strings.CutPrefix(subject, networkDevicePrefix)
	return id, ok && id != ""
}

func (m NetworkMember) Active() bool {
	return m.State == NetworkJoined
}

func (m NetworkMember) laterThan(other NetworkMember) bool {
	if m.ChangedAt != other.ChangedAt {
		return m.ChangedAt > other.ChangedAt
	}
	if m.ChangedBy != other.ChangedBy {
		return m.ChangedBy > other.ChangedBy
	}
	return m.State == NetworkRemoved && other.State != NetworkRemoved
}

func (m NetworkMember) validate() error {
	switch m.Kind {
	case NetworkHost:
		if !ValidHostID(m.Subject) {
			return fmt.Errorf("network member %q is not a host id", m.Subject)
		}
	case NetworkDevice:
		id, ok := NetworkDeviceID(m.Subject)
		if _, err := uuid.Parse(id); !ok || err != nil {
			return fmt.Errorf("network member %q is not a device", m.Subject)
		}
	default:
		return fmt.Errorf("network member %q has unknown kind %q", m.Subject, m.Kind)
	}
	if m.State != NetworkJoined && m.State != NetworkRemoved {
		return fmt.Errorf("network member %q has unknown state %q", m.Subject, m.State)
	}
	if !ValidHostID(m.ChangedBy) {
		return fmt.Errorf("network member %q was changed by %q, not a host", m.Subject, m.ChangedBy)
	}
	if m.ChangedAt <= 0 {
		return fmt.Errorf("network member %q has no change time", m.Subject)
	}
	if len(m.Name) > 120 {
		return fmt.Errorf("network member %q has a name over 120 characters", m.Subject)
	}
	return nil
}

func scanNetworkMember(row rowScanner) (NetworkMember, error) {
	var member NetworkMember
	err := row.Scan(&member.Subject, &member.Kind, &member.Name, &member.State, &member.ChangedAt, &member.ChangedBy)
	return member, err
}

const networkMemberColumns = `subject,kind,name,state,changed_at,changed_by`

func (r *Registry) NetworkMembers() ([]NetworkMember, error) {
	rows, err := r.read.Query(`SELECT ` + networkMemberColumns + ` FROM network_members ORDER BY kind, subject`)
	if err != nil {
		return nil, err
	}
	return appendRows([]NetworkMember{}, rows, scanNetworkMember)
}

func (r *Registry) NetworkMember(subject string) (NetworkMember, bool, error) {
	member, err := scanNetworkMember(r.read.QueryRow(`SELECT `+networkMemberColumns+` FROM network_members WHERE subject=?`, subject))
	if errors.Is(err, sql.ErrNoRows) {
		return NetworkMember{}, false, nil
	}
	return member, err == nil, err
}

func (r *Registry) MergeNetworkMembers(incoming []NetworkMember) ([]NetworkMember, error) {
	for _, member := range incoming {
		if err := member.validate(); err != nil {
			return nil, err
		}
	}
	tx, err := r.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	var taken []NetworkMember
	for _, member := range incoming {
		held, err := scanNetworkMember(tx.QueryRow(`SELECT `+networkMemberColumns+` FROM network_members WHERE subject=?`, member.Subject))
		switch {
		case errors.Is(err, sql.ErrNoRows):
		case err != nil:
			return nil, err
		case held.Kind != member.Kind:
			return nil, fmt.Errorf("network member %s is a %s here, not a %s", member.Subject, held.Kind, member.Kind)
		case !member.laterThan(held):
			continue
		}
		if err := writeNetworkMember(tx, member); err != nil {
			return nil, err
		}
		taken = append(taken, member)
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	return taken, nil
}

// MarkNetworkMember records a change made here. It is stamped later than the
// entry held, so it wins even against a clock that ran ahead elsewhere.
func (r *Registry) MarkNetworkMember(subject, kind, name, state, by string, now time.Time) (NetworkMember, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return NetworkMember{}, err
	}
	defer tx.Rollback()
	member := NetworkMember{Subject: subject, Kind: kind, Name: strings.TrimSpace(name), State: state, ChangedAt: now.UnixNano(), ChangedBy: by}
	held, err := scanNetworkMember(tx.QueryRow(`SELECT `+networkMemberColumns+` FROM network_members WHERE subject=?`, subject))
	switch {
	case errors.Is(err, sql.ErrNoRows):
	case err != nil:
		return NetworkMember{}, err
	default:
		if held.Kind != kind {
			return NetworkMember{}, fmt.Errorf("network member %s is a %s, not a %s", subject, held.Kind, kind)
		}
		if member.Name == "" {
			member.Name = held.Name
		}
		if held.State == state && held.Name == member.Name {
			return held, nil
		}
		member.ChangedAt = max(member.ChangedAt, held.ChangedAt+1)
	}
	if err := member.validate(); err != nil {
		return NetworkMember{}, err
	}
	if err := writeNetworkMember(tx, member); err != nil {
		return NetworkMember{}, err
	}
	return member, tx.Commit()
}

// JoinNetworkIfNew never overwrites an entry, so a removal recorded first wins.
func (r *Registry) JoinNetworkIfNew(subject, kind, name, by string, now time.Time) (NetworkMember, bool, error) {
	member := NetworkMember{Subject: subject, Kind: kind, Name: strings.TrimSpace(name), State: NetworkJoined, ChangedAt: now.UnixNano(), ChangedBy: by}
	if err := member.validate(); err != nil {
		return NetworkMember{}, false, err
	}
	tx, err := r.db.Begin()
	if err != nil {
		return NetworkMember{}, false, err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`INSERT INTO network_members (`+networkMemberColumns+`) VALUES (?,?,?,?,?,?) ON CONFLICT(subject) DO NOTHING`,
		member.Subject, member.Kind, member.Name, member.State, member.ChangedAt, member.ChangedBy)
	if err != nil {
		return NetworkMember{}, false, err
	}
	added, _ := result.RowsAffected()
	held, err := scanNetworkMember(tx.QueryRow(`SELECT `+networkMemberColumns+` FROM network_members WHERE subject=?`, subject))
	if err != nil {
		return NetworkMember{}, false, err
	}
	if held.Kind != kind {
		return NetworkMember{}, false, fmt.Errorf("network member %s is a %s, not a %s", subject, held.Kind, kind)
	}
	return held, added == 1, tx.Commit()
}

func writeNetworkMember(tx *sql.Tx, member NetworkMember) error {
	_, err := tx.Exec(`INSERT INTO network_members (`+networkMemberColumns+`) VALUES (?,?,?,?,?,?)
		ON CONFLICT(subject) DO UPDATE SET kind=excluded.kind, name=excluded.name, state=excluded.state, changed_at=excluded.changed_at, changed_by=excluded.changed_by`,
		member.Subject, member.Kind, member.Name, member.State, member.ChangedAt, member.ChangedBy)
	return err
}

// SeedNetwork makes this computer and every computer already paired with it
// members, unless the list already says otherwise about them. Computers that
// were paired before the network existed therefore form one.
func (r *Registry) SeedNetwork(self HostIdentity, now time.Time) error {
	paired, err := r.ListHosts()
	if err != nil {
		return err
	}
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	seed := []NetworkMember{{Subject: self.ID, Kind: NetworkHost, Name: self.Name, State: NetworkJoined, ChangedAt: now.UnixNano(), ChangedBy: self.ID}}
	for _, host := range paired {
		stamp := now.UnixNano()
		if created, err := parseTimestamp(host.CreatedAt); err == nil {
			stamp = created.UnixNano()
		}
		seed = append(seed, NetworkMember{Subject: host.ID, Kind: NetworkHost, Name: host.Name, State: NetworkJoined, ChangedAt: stamp, ChangedBy: self.ID})
	}
	for _, member := range seed {
		if _, err := tx.Exec(`INSERT INTO network_members (`+networkMemberColumns+`) VALUES (?,?,?,?,?,?) ON CONFLICT(subject) DO NOTHING`,
			member.Subject, member.Kind, member.Name, member.State, member.ChangedAt, member.ChangedBy); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (r *Registry) EnsureDeviceNetworkID(deviceID string) (string, error) {
	id := uuid.NewString()
	if _, err := r.db.Exec(`UPDATE paired_devices SET network_id=? WHERE id=? AND network_id='' AND revoked_at=''`, id, deviceID); err != nil {
		return "", err
	}
	var current, revoked string
	err := r.db.QueryRow(`SELECT network_id, revoked_at FROM paired_devices WHERE id=?`, deviceID).Scan(&current, &revoked)
	if errors.Is(err, sql.ErrNoRows) || revoked != "" {
		return "", ErrDeviceDenied
	}
	return current, err
}

func (r *Registry) RevokeNetworkDevice(networkID string) ([]string, error) {
	return r.revokeDevicesWhere(`network_id=?`, networkID)
}

func (r *Registry) RevokeHostDevices(hostID string) ([]string, error) {
	return r.revokeDevicesWhere(`host_id=?`, hostID)
}

func (r *Registry) revokeDevicesWhere(condition, value string) ([]string, error) {
	if strings.TrimSpace(value) == "" {
		return nil, nil
	}
	tx, err := r.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	rows, err := tx.Query(`SELECT id FROM paired_devices WHERE revoked_at='' AND `+condition, value)
	if err != nil {
		return nil, err
	}
	ids, err := appendRows([]string{}, rows, func(row rowScanner) (string, error) {
		var id string
		return id, row.Scan(&id)
	})
	if err != nil {
		return nil, err
	}
	stamp := formatTimestamp(time.Now())
	for _, id := range ids {
		if _, err := tx.Exec(`UPDATE paired_devices SET revoked_at=? WHERE id=?`, stamp, id); err != nil {
			return nil, err
		}
		if _, err := tx.Exec(`DELETE FROM browser_push_subscriptions WHERE device_id=?`, id); err != nil {
			return nil, err
		}
	}
	return ids, tx.Commit()
}

// CreateNetworkPairing makes a single-use pairing for one network member. A
// computer must redeem it as that computer; a device's copy here takes the
// network id it already has elsewhere.
func (r *Registry) CreateNetworkPairing(name string, scopes []string, ttl time.Duration, subject string) (DevicePairing, error) {
	if !ValidHostID(subject) {
		if _, ok := NetworkDeviceID(subject); !ok {
			return DevicePairing{}, fmt.Errorf("network pairing names no member")
		}
	}
	return r.createDevicePairing(name, scopes, ttl, "", subject)
}

// RevokedHostToken names the computer a signed-out host token belonged to, so
// a computer removed while it was away can still learn that it was removed.
func (r *Registry) RevokedHostToken(token string) (string, bool) {
	if !strings.HasPrefix(token, deviceTokenPrefix) {
		return "", false
	}
	var hostID, scopes, revokedAt string
	err := r.read.QueryRow(`SELECT host_id, scopes, revoked_at FROM paired_devices WHERE token_hash=?`, hashDeviceSecret(token)).Scan(&hostID, &scopes, &revokedAt)
	if err != nil || revokedAt == "" || hostID == "" || !deviceScopesInclude(splitDeviceScopes(scopes), HostScope) {
		return "", false
	}
	return hostID, true
}
