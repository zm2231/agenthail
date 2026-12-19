package registry

import (
	"crypto/rand"
	"crypto/sha256"
	"database/sql"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/google/uuid"
)

const deviceTokenPrefix = "ahd_"

var (
	ErrPairingInvalid   = errors.New("pairing code is invalid")
	ErrPairingExpired   = errors.New("pairing code has expired")
	ErrPairingCancelled = errors.New("pairing code was cancelled")
	ErrPairingUsed      = errors.New("pairing code was already used")
	ErrDeviceDenied     = errors.New("device token is invalid or revoked")
	ErrDeviceScope      = errors.New("device token lacks the required scope")
)

type Device struct {
	ID     string   `json:"id"`
	Name   string   `json:"name"`
	Scopes []string `json:"scopes"`
	// HostID is the paired host a host-scoped token belongs to. A forwarded
	// sender is trusted only as a session of this host.
	HostID      string `json:"hostId,omitempty"`
	CreatedAt   string `json:"createdAt"`
	LastSeenAt  string `json:"lastSeenAt,omitempty"`
	RevokedAt   string `json:"revokedAt,omitempty"`
	PushEnabled bool   `json:"pushEnabled"`
	// Browser marks a browser signed in with a dashboard login link. It is
	// forgotten after BrowserIdleLimit without use; native devices never are.
	Browser bool `json:"browser"`
	// NetworkID is shared by this device's copies on every member of the
	// network, so removing it on one member signs it out on all.
	NetworkID   string `json:"networkId,omitempty"`
	FromNetwork bool   `json:"-"`
}

const BrowserIdleLimit = 30 * 24 * time.Hour

type DevicePairing struct {
	ID        string    `json:"id"`
	Secret    string    `json:"secret"`
	Scopes    []string  `json:"scopes"`
	ExpiresAt time.Time `json:"expiresAt"`
}

type DevicePairingStatus struct {
	ID        string    `json:"id"`
	State     string    `json:"state"`
	ExpiresAt time.Time `json:"expiresAt"`
	Device    *Device   `json:"device,omitempty"`
}

const (
	PairingPending   = "pending"
	PairingPaired    = "paired"
	PairingExpired   = "expired"
	PairingCancelled = "cancelled"
)

const phoneCodeKind = "phone-code"

type DevicePushTarget struct {
	DeviceID       string `json:"deviceId"`
	InstallationID string `json:"installationId"`
	Credential     string `json:"-"`
	Enabled        bool   `json:"enabled"`
	UpdatedAt      string `json:"updatedAt"`
}

// CreateDevicePairing replaces no other code. A code a phone scans comes from
// IssuePairingCode, so that a newer one ends it.
func (r *Registry) CreateDevicePairing(name string, scopes []string, ttl time.Duration) (DevicePairing, error) {
	return r.createDevicePairing(name, scopes, ttl, "", "")
}

// IssuePairingCode cancels the phone codes still pending with the same
// scopes. Host invites never replace each other: several may be out at once.
func (r *Registry) IssuePairingCode(name string, scopes []string, ttl time.Duration) (DevicePairing, error) {
	normalized, err := normalizeDeviceScopes(scopes)
	if err != nil {
		return DevicePairing{}, err
	}
	kind := phoneCodeKind
	if deviceScopesInclude(normalized, HostScope) {
		kind = ""
	}
	return r.createDevicePairing(name, normalized, ttl, kind, "")
}

func (r *Registry) createDevicePairing(name string, scopes []string, ttl time.Duration, kind, networkSubject string) (DevicePairing, error) {
	name = strings.TrimSpace(name)
	if len(name) > 120 {
		return DevicePairing{}, fmt.Errorf("device name must be at most 120 characters")
	}
	if ttl <= 0 || ttl > 15*time.Minute {
		return DevicePairing{}, fmt.Errorf("pairing lifetime must be between 1ns and 15m")
	}
	scopes, err := normalizeDeviceScopes(scopes)
	if err != nil {
		return DevicePairing{}, err
	}
	now := time.Now().UTC()
	if err := r.pruneDevicePairings(now); err != nil {
		return DevicePairing{}, fmt.Errorf("prune device pairings: %w", err)
	}
	if err := r.pruneIdleBrowsers(now); err != nil {
		return DevicePairing{}, fmt.Errorf("prune idle browsers: %w", err)
	}
	secret, err := randomDeviceSecret(32)
	if err != nil {
		return DevicePairing{}, err
	}
	pairing := DevicePairing{ID: uuid.NewString(), Secret: secret, Scopes: scopes, ExpiresAt: now.Add(ttl)}
	tx, err := r.db.Begin()
	if err != nil {
		return DevicePairing{}, err
	}
	defer tx.Rollback()
	if kind != "" {
		if _, err := tx.Exec(`UPDATE device_pairings SET cancelled_at=? WHERE kind=? AND scopes=? AND consumed_at='' AND cancelled_at=''`, formatTimestamp(now), kind, strings.Join(scopes, ",")); err != nil {
			return DevicePairing{}, fmt.Errorf("cancel replaced pairing codes: %w", err)
		}
	}
	if _, err := tx.Exec(`INSERT INTO device_pairings (id,secret_hash,requested_name,scopes,expires_at,kind,network_subject) VALUES (?,?,?,?,?,?,?)`, pairing.ID, hashDeviceSecret(secret), name, strings.Join(scopes, ","), formatTimestamp(pairing.ExpiresAt), kind, networkSubject); err != nil {
		return DevicePairing{}, fmt.Errorf("store device pairing: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return DevicePairing{}, err
	}
	return pairing, nil
}

func (r *Registry) CancelDevicePairing(id string) (DevicePairingStatus, error) {
	id = strings.TrimSpace(id)
	if _, err := r.db.Exec(`UPDATE device_pairings SET cancelled_at=? WHERE id=? AND consumed_at='' AND cancelled_at=''`, formatTimestamp(time.Now()), id); err != nil {
		return DevicePairingStatus{}, err
	}
	status, err := r.pairingStatus(r.db, id)
	if err != nil {
		return DevicePairingStatus{}, err
	}
	if status.State == PairingPaired {
		return status, ErrPairingUsed
	}
	return status, nil
}

func (r *Registry) pruneDevicePairings(now time.Time) error {
	cutoff := formatTimestamp(now.Add(-24 * time.Hour))
	_, err := r.db.Exec(`DELETE FROM device_pairings
		WHERE (consumed_at<>'' AND datetime(consumed_at)<datetime(?))
		   OR (datetime(expires_at)<datetime(?) AND datetime(created_at)<datetime(?))`, cutoff, formatTimestamp(now), cutoff)
	return err
}

// BrowserScopes are the scopes of a dashboard login link: a browser signed in
// with one can do everything the dashboard offers.
var BrowserScopes = []string{"control", "read", "settings"}

func (r *Registry) CompleteDevicePairing(secret, name, hostID string) (Device, string, error) {
	return r.completeDevicePairing(secret, name, hostID, false)
}

// CompleteBrowserPairing redeems a dashboard login link for a browser token. It
// refuses pairings made for anything else, such as another host.
func (r *Registry) CompleteBrowserPairing(secret string) (Device, string, error) {
	return r.completeDevicePairing(secret, "", "", true)
}

func (r *Registry) completeDevicePairing(secret, name, hostID string, browser bool) (Device, string, error) {
	secret = strings.TrimSpace(secret)
	if secret == "" {
		return Device{}, "", ErrPairingInvalid
	}
	tx, err := r.db.Begin()
	if err != nil {
		return Device{}, "", err
	}
	defer tx.Rollback()
	var pairingID, requestedName, storedScopes, expiresAt, consumedAt, cancelledAt, networkSubject string
	err = tx.QueryRow(`SELECT id,requested_name,scopes,expires_at,consumed_at,cancelled_at,network_subject FROM device_pairings WHERE secret_hash=?`, hashDeviceSecret(secret)).Scan(&pairingID, &requestedName, &storedScopes, &expiresAt, &consumedAt, &cancelledAt, &networkSubject)
	if errors.Is(err, sql.ErrNoRows) || consumedAt != "" {
		return Device{}, "", ErrPairingInvalid
	}
	if err != nil {
		return Device{}, "", err
	}
	if cancelledAt != "" {
		return Device{}, "", ErrPairingCancelled
	}
	if browser && storedScopes != strings.Join(BrowserScopes, ",") {
		return Device{}, "", ErrPairingInvalid
	}
	expires, err := parseTimestamp(expiresAt)
	if err != nil || !time.Now().UTC().Before(expires) {
		return Device{}, "", ErrPairingExpired
	}
	name = strings.TrimSpace(name)
	if name == "" {
		name = requestedName
	}
	if name == "" {
		name = "Agenthail device"
	}
	if len(name) > 120 {
		return Device{}, "", fmt.Errorf("device name must be at most 120 characters")
	}
	scopes := splitDeviceScopes(storedScopes)
	if !deviceScopesInclude(scopes, HostScope) {
		hostID = ""
	} else if hostID = strings.TrimSpace(hostID); hostID != "" && !ValidHostID(hostID) {
		return Device{}, "", fmt.Errorf("pairing host id %q is not a host id", hostID)
	}
	networkID, forDevice := NetworkDeviceID(networkSubject)
	if !forDevice {
		networkID = ""
	}
	if networkSubject != "" && !forDevice && (browser || hostID != networkSubject) {
		return Device{}, "", ErrPairingInvalid
	}
	if browser && forDevice {
		return Device{}, "", ErrPairingInvalid
	}
	if networkSubject != "" {
		member, err := scanNetworkMember(tx.QueryRow(`SELECT `+networkMemberColumns+` FROM network_members WHERE subject=?`, networkSubject))
		if errors.Is(err, sql.ErrNoRows) || err == nil && !member.Active() {
			return Device{}, "", ErrPairingInvalid
		}
		if err != nil {
			return Device{}, "", err
		}
	}
	tokenSecret, err := randomDeviceSecret(32)
	if err != nil {
		return Device{}, "", err
	}
	token := deviceTokenPrefix + tokenSecret
	now := formatTimestamp(time.Now())
	device := Device{ID: uuid.NewString(), Name: name, Scopes: scopes, HostID: hostID, CreatedAt: now, Browser: browser, NetworkID: networkID, FromNetwork: networkSubject != ""}
	result, err := tx.Exec(`UPDATE device_pairings SET consumed_at=?, device_id=? WHERE id=? AND consumed_at='' AND cancelled_at=''`, now, device.ID, pairingID)
	if err != nil {
		return Device{}, "", err
	}
	if changed, _ := result.RowsAffected(); changed != 1 {
		return Device{}, "", ErrPairingInvalid
	}
	if _, err := tx.Exec(`INSERT INTO paired_devices (id,name,token_hash,scopes,host_id,created_at,browser,network_id) VALUES (?,?,?,?,?,?,?,?)`, device.ID, device.Name, hashDeviceSecret(token), strings.Join(scopes, ","), device.HostID, now, browser, networkID); err != nil {
		return Device{}, "", err
	}
	if err := tx.Commit(); err != nil {
		return Device{}, "", err
	}
	return device, token, nil
}

func (r *Registry) PairingStatus(id string) (DevicePairingStatus, error) {
	return r.pairingStatus(r.read, strings.TrimSpace(id))
}

func (r *Registry) pairingStatus(db queryer, id string) (DevicePairingStatus, error) {
	var consumedAt, cancelledAt, expiresAt string
	var deviceID, name, scopes, hostID, createdAt, lastSeenAt, revokedAt sql.NullString
	err := db.QueryRow(`SELECT p.consumed_at,p.cancelled_at,p.expires_at,d.id,d.name,d.scopes,d.host_id,d.created_at,d.last_seen_at,d.revoked_at
		FROM device_pairings p LEFT JOIN paired_devices d ON p.device_id<>'' AND d.id=p.device_id
		WHERE p.id=?`, id).Scan(&consumedAt, &cancelledAt, &expiresAt, &deviceID, &name, &scopes, &hostID, &createdAt, &lastSeenAt, &revokedAt)
	if errors.Is(err, sql.ErrNoRows) {
		return DevicePairingStatus{}, ErrPairingInvalid
	}
	if err != nil {
		return DevicePairingStatus{}, err
	}
	expires, err := parseTimestamp(expiresAt)
	if err != nil {
		return DevicePairingStatus{}, err
	}
	status := DevicePairingStatus{ID: id, State: PairingPending, ExpiresAt: expires}
	switch {
	case consumedAt != "":
		status.State = PairingPaired
		if deviceID.Valid {
			status.Device = &Device{ID: deviceID.String, Name: name.String, Scopes: splitDeviceScopes(scopes.String), HostID: hostID.String, CreatedAt: createdAt.String, LastSeenAt: lastSeenAt.String, RevokedAt: revokedAt.String}
		}
	case cancelledAt != "":
		status.State = PairingCancelled
	case !time.Now().UTC().Before(expires):
		status.State = PairingExpired
	}
	return status, nil
}

const deviceLastSeenResolution = time.Minute

func (r *Registry) AuthenticateDevice(token, requiredScope string) (Device, error) {
	if !strings.HasPrefix(token, deviceTokenPrefix) {
		return Device{}, ErrDeviceDenied
	}
	hash := hashDeviceSecret(token)
	// A stamp is taken before the row: a write that lands between the two
	// is then in the row.
	stamp, stamped := r.seen.pendingStamp(hash)
	var device Device
	var scopes string
	err := r.read.QueryRow(`SELECT id,name,scopes,host_id,created_at,last_seen_at,revoked_at,browser,network_id FROM paired_devices WHERE token_hash=?`, hash).Scan(&device.ID, &device.Name, &scopes, &device.HostID, &device.CreatedAt, &device.LastSeenAt, &device.RevokedAt, &device.Browser, &device.NetworkID)
	if errors.Is(err, sql.ErrNoRows) || device.RevokedAt != "" {
		return Device{}, ErrDeviceDenied
	}
	if err != nil {
		return Device{}, err
	}
	if stamped && laterTimestamp(stamp, device.LastSeenAt) {
		device.LastSeenAt = stamp
	}
	now := time.Now().UTC()
	if device.Browser && device.idleSince(now) >= BrowserIdleLimit {
		return Device{}, ErrDeviceDenied
	}
	device.Scopes = splitDeviceScopes(scopes)
	if requiredScope != "" && !deviceHasScope(device.Scopes, requiredScope) {
		return Device{}, ErrDeviceScope
	}
	// Each authenticated request would otherwise be a write; last-seen is
	// shown to the minute, so a recent stamp is left as is.
	if lastSeen, err := parseTimestamp(device.LastSeenAt); err == nil && now.Sub(lastSeen) < deviceLastSeenResolution {
		return device, nil
	}
	device.LastSeenAt = formatTimestamp(now)
	r.seen.stamp(hash, device.LastSeenAt)
	return device, nil
}

func (r *Registry) writeDeviceSeen(hash, stamp string) error {
	_, err := r.db.Exec(`UPDATE paired_devices SET last_seen_at=? WHERE token_hash=? AND revoked_at=''`, stamp, hash)
	return err
}

func laterTimestamp(a, b string) bool {
	at, err := parseTimestamp(a)
	if err != nil {
		return false
	}
	bt, err := parseTimestamp(b)
	return err != nil || at.After(bt)
}

func (device Device) idleSince(now time.Time) time.Duration {
	last := device.LastSeenAt
	if last == "" {
		last = device.CreatedAt
	}
	seen, err := parseTimestamp(last)
	if err != nil {
		return 0
	}
	return now.Sub(seen)
}

// pruneIdleBrowsers forgets browsers unused for BrowserIdleLimit. Revoking one
// stays available until then from the devices list.
func (r *Registry) pruneIdleBrowsers(now time.Time) error {
	cutoff := formatTimestamp(now.Add(-BrowserIdleLimit))
	_, err := r.db.Exec(`DELETE FROM paired_devices WHERE browser=1 AND datetime(CASE WHEN last_seen_at<>'' THEN last_seen_at ELSE created_at END)<datetime(?)`, cutoff)
	return err
}

func (r *Registry) ListDevices(includeRevoked bool) ([]Device, error) {
	if err := r.pruneIdleBrowsers(time.Now().UTC()); err != nil {
		return nil, fmt.Errorf("prune idle browsers: %w", err)
	}
	query := `SELECT d.id,d.name,d.scopes,d.host_id,d.created_at,d.last_seen_at,d.revoked_at,d.browser,d.network_id,
		EXISTS(SELECT 1 FROM device_push_targets p WHERE p.device_id=d.id AND p.enabled=1)
			OR EXISTS(SELECT 1 FROM browser_push_subscriptions b WHERE b.device_id=d.id)
		FROM paired_devices d`
	if !includeRevoked {
		query += ` WHERE d.revoked_at=''`
	}
	query += ` ORDER BY d.created_at DESC,d.id DESC`
	rows, err := r.read.Query(query)
	if err != nil {
		return nil, err
	}
	return appendRows([]Device{}, rows, func(row rowScanner) (Device, error) {
		var device Device
		var scopes string
		var pushEnabled int
		err := row.Scan(&device.ID, &device.Name, &scopes, &device.HostID, &device.CreatedAt, &device.LastSeenAt, &device.RevokedAt, &device.Browser, &device.NetworkID, &pushEnabled)
		device.Scopes = splitDeviceScopes(scopes)
		device.PushEnabled = pushEnabled != 0
		return device, err
	})
}

// RevokeDevice signs a device out. The row stays for the devices list; a
// browser's push subscription, a capability to reach it, goes at once.
func (r *Registry) RevokeDevice(id string) error {
	id = strings.TrimSpace(id)
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`UPDATE paired_devices SET revoked_at=? WHERE id=? AND revoked_at=''`, formatTimestamp(time.Now()), id)
	if err != nil {
		return err
	}
	if changed, _ := result.RowsAffected(); changed != 1 {
		return fmt.Errorf("active device not found")
	}
	if _, err := tx.Exec(`DELETE FROM browser_push_subscriptions WHERE device_id=?`, id); err != nil {
		return err
	}
	return tx.Commit()
}

func (r *Registry) SaveDevicePushTarget(deviceID, installationID, credential string) error {
	deviceID = strings.TrimSpace(deviceID)
	installationID = strings.TrimSpace(installationID)
	credential = strings.TrimSpace(credential)
	if deviceID == "" || installationID == "" || credential == "" {
		return fmt.Errorf("device id, installation id, and credential are required")
	}
	if len(installationID) > 160 || len(credential) > 256 {
		return fmt.Errorf("push registration is too large")
	}
	result, err := r.db.Exec(`INSERT INTO device_push_targets (device_id,installation_id,credential,enabled,updated_at)
		SELECT id,?,?,1,? FROM paired_devices WHERE id=? AND revoked_at=''
		ON CONFLICT(device_id) DO UPDATE SET installation_id=excluded.installation_id,credential=excluded.credential,enabled=1,updated_at=excluded.updated_at`, installationID, credential, formatTimestamp(time.Now()), deviceID)
	if err != nil {
		return err
	}
	if changed, _ := result.RowsAffected(); changed == 0 {
		return fmt.Errorf("active device not found")
	}
	return nil
}

func (r *Registry) RemoveDevicePushTarget(deviceID string) error {
	_, err := r.db.Exec(`DELETE FROM device_push_targets WHERE device_id=?`, strings.TrimSpace(deviceID))
	return err
}

func (r *Registry) DevicePushTargets() ([]DevicePushTarget, error) {
	rows, err := r.read.Query(`SELECT p.device_id,p.installation_id,p.credential,p.enabled,p.updated_at
		FROM device_push_targets p JOIN paired_devices d ON d.id=p.device_id
		WHERE p.enabled=1 AND d.revoked_at='' ORDER BY p.updated_at DESC`)
	if err != nil {
		return nil, err
	}
	return appendRows([]DevicePushTarget{}, rows, func(row rowScanner) (DevicePushTarget, error) {
		var target DevicePushTarget
		var enabled int
		err := row.Scan(&target.DeviceID, &target.InstallationID, &target.Credential, &enabled, &target.UpdatedAt)
		target.Enabled = enabled != 0
		return target, err
	})
}

func randomDeviceSecret(size int) (string, error) {
	raw := make([]byte, size)
	if _, err := rand.Read(raw); err != nil {
		return "", fmt.Errorf("generate device secret: %w", err)
	}
	return base64.RawURLEncoding.EncodeToString(raw), nil
}

func hashDeviceSecret(value string) string {
	sum := sha256.Sum256([]byte(value))
	return hex.EncodeToString(sum[:])
}

func normalizeDeviceScopes(scopes []string) ([]string, error) {
	if len(scopes) == 0 {
		scopes = []string{"read", "control"}
	}
	set := map[string]bool{}
	for _, scope := range scopes {
		scope = strings.TrimSpace(scope)
		if scope != "read" && scope != "control" && scope != "settings" && scope != HostScope {
			return nil, fmt.Errorf("unsupported device scope %q", scope)
		}
		set[scope] = true
	}
	result := make([]string, 0, len(set))
	for scope := range set {
		result = append(result, scope)
	}
	sort.Strings(result)
	return result, nil
}

func splitDeviceScopes(value string) []string {
	if value == "" {
		return []string{}
	}
	return strings.Split(value, ",")
}

// HostScope marks a token a paired Agenthail host uses to mirror this host's
// catalog. It grants nothing by itself; it only gives the catalog stream every
// row instead of the session list.
const HostScope = "host"

func (d Device) IsHost() bool {
	return deviceScopesInclude(d.Scopes, HostScope)
}

func deviceScopesInclude(scopes []string, scope string) bool {
	for _, item := range scopes {
		if item == scope {
			return true
		}
	}
	return false
}

func deviceHasScope(scopes []string, required string) bool {
	for _, scope := range scopes {
		if scope == required || scope == "settings" {
			return true
		}
	}
	return false
}

func (r *Registry) HasHostViewers() (bool, error) {
	var viewed bool
	err := r.read.QueryRow(`SELECT EXISTS(SELECT 1 FROM paired_devices WHERE revoked_at='' AND (','||scopes||',') LIKE ?)`, "%,"+HostScope+",%").Scan(&viewed)
	return viewed, err
}
