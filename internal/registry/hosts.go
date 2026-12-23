package registry

import (
	"crypto/rand"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"os"
	"regexp"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/surface"
)

var (
	hostNamePattern = regexp.MustCompile(`^[a-z0-9][a-z0-9.-]{0,62}$`)
	hostIDPattern   = regexp.MustCompile(`^h[0-9a-f]{12}$`)

	ErrHostNotFound = errors.New("host is not paired")
)

// SessionOwnedError reports that a session id already belongs to another host.
// The same conversation id on two hosts is a move or copy, which the move
// protocol owns; a mirror never takes over a row it does not own.
type SessionOwnedError struct {
	SessionID string
	HostID    string
}

func (e SessionOwnedError) Error() string {
	owner := e.HostID
	if owner == "" {
		owner = "this host"
	}
	return fmt.Sprintf("session %s is owned by %s", e.SessionID, owner)
}

type HostIdentity struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

type PairedHost struct {
	ID           string `json:"id"`
	Name         string `json:"name"`
	Endpoint     string `json:"endpoint"`
	Address      string `json:"address"`
	Token        string `json:"-"`
	State        string `json:"state"`
	LastError    string `json:"lastError,omitempty"`
	ConnectedAt  string `json:"connectedAt,omitempty"`
	CreatedAt    string `json:"createdAt"`
	CatalogEpoch string `json:"-"`
	CatalogSeq   uint64 `json:"-"`
}

// LastContact is when this host last answered, or when it was paired if it never has.
func (h PairedHost) LastContact() time.Time {
	if at, err := parseTimestamp(h.ConnectedAt); err == nil {
		return at
	}
	at, _ := parseTimestamp(h.CreatedAt)
	return at
}

func ValidHostName(name string) bool {
	return hostNamePattern.MatchString(name)
}

func ValidHostID(id string) bool {
	return hostIDPattern.MatchString(id)
}

func (r *Registry) HostIdentity() (HostIdentity, error) {
	var identity HostIdentity
	err := r.read.QueryRow(`SELECT host_id,name FROM host_identity WHERE id=1`).Scan(&identity.ID, &identity.Name)
	return identity, err
}

// ensureHostIdentity creates this daemon's host id once, when the registry is
// opened, so reading the identity never writes.
func ensureHostIdentity(tx *sql.Tx) error {
	var exists bool
	if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM host_identity WHERE id=1)`).Scan(&exists); err != nil || exists {
		return err
	}
	raw := make([]byte, 6)
	if _, err := rand.Read(raw); err != nil {
		return fmt.Errorf("generate host id: %w", err)
	}
	_, err := tx.Exec(`INSERT OR IGNORE INTO host_identity(id,host_id,name) VALUES(1,?,?)`, "h"+hex.EncodeToString(raw), defaultHostName())
	return err
}

func defaultHostName() string {
	hostname, _ := os.Hostname()
	hostname, _, _ = strings.Cut(strings.ToLower(strings.TrimSpace(hostname)), ".")
	hostname = strings.Trim(generatedAliasCharacters.ReplaceAllString(hostname, "-"), "-._")
	hostname = strings.ReplaceAll(hostname, "_", "-")
	if len(hostname) > 63 {
		hostname = hostname[:63]
	}
	if !ValidHostName(hostname) {
		return "host"
	}
	return hostname
}

func (r *Registry) SetHostName(name string) (HostIdentity, error) {
	name = strings.ToLower(strings.TrimSpace(name))
	if !ValidHostName(name) {
		return HostIdentity{}, fmt.Errorf("host name must be 1 to 63 lowercase letters, digits, dots or dashes")
	}
	identity, err := r.HostIdentity()
	if err != nil {
		return HostIdentity{}, err
	}
	var taken int
	if err := r.read.QueryRow(`SELECT COUNT(*) FROM hosts WHERE name=?`, name).Scan(&taken); err != nil {
		return HostIdentity{}, err
	}
	if taken > 0 {
		return HostIdentity{}, fmt.Errorf("host name %q is already used by a paired host", name)
	}
	if _, err := r.db.Exec(`UPDATE host_identity SET name=? WHERE id=1`, name); err != nil {
		return HostIdentity{}, err
	}
	identity.Name = name
	return identity, nil
}

func (r *Registry) AddHost(host PairedHost) (PairedHost, error) {
	host.Name = strings.ToLower(strings.TrimSpace(host.Name))
	if !ValidHostID(host.ID) {
		return PairedHost{}, fmt.Errorf("remote host id %q is invalid", host.ID)
	}
	if !ValidHostName(host.Name) {
		return PairedHost{}, fmt.Errorf("host name must be 1 to 63 lowercase letters, digits, dots or dashes")
	}
	if host.Endpoint == "" || host.Address == "" || host.Token == "" {
		return PairedHost{}, fmt.Errorf("host endpoint, address and token are required")
	}
	local, err := r.HostIdentity()
	if err != nil {
		return PairedHost{}, err
	}
	if host.ID == local.ID {
		return PairedHost{}, fmt.Errorf("cannot pair this daemon with itself")
	}
	if host.Name == local.Name {
		return PairedHost{}, fmt.Errorf("host name %q is this daemon's own name; choose another with --name", host.Name)
	}
	if host.State == "" {
		host.State = "connecting"
	}
	host.CreatedAt = formatTimestamp(time.Now())
	_, err = r.db.Exec(`INSERT INTO hosts(host_id,name,endpoint,address,token,state,created_at) VALUES(?,?,?,?,?,?,?)`, host.ID, host.Name, host.Endpoint, host.Address, host.Token, host.State, host.CreatedAt)
	if err != nil {
		if strings.Contains(err.Error(), "hosts.host_id") || strings.Contains(err.Error(), "PRIMARY KEY") {
			return PairedHost{}, fmt.Errorf("host %s is already paired", host.ID)
		}
		if strings.Contains(err.Error(), "hosts.name") || strings.Contains(err.Error(), "UNIQUE") {
			return PairedHost{}, fmt.Errorf("host name %q is already paired; choose another with --name", host.Name)
		}
		return PairedHost{}, err
	}
	return host, nil
}

// RepairHost moves an already-paired host onto a new pairing's token and
// returns the record it replaced. Rows keyed by the host id are untouched.
func (r *Registry) RepairHost(host PairedHost) (PairedHost, PairedHost, error) {
	if host.Endpoint == "" || host.Address == "" || host.Token == "" {
		return PairedHost{}, PairedHost{}, fmt.Errorf("host endpoint, address and token are required")
	}
	tx, err := r.db.Begin()
	if err != nil {
		return PairedHost{}, PairedHost{}, err
	}
	defer tx.Rollback()
	previous, err := scanPairedHost(tx.QueryRow(`SELECT `+pairedHostColumns+` FROM hosts WHERE host_id=?`, host.ID))
	if errors.Is(err, sql.ErrNoRows) {
		return PairedHost{}, PairedHost{}, fmt.Errorf("%w: %s", ErrHostNotFound, host.ID)
	}
	if err != nil {
		return PairedHost{}, PairedHost{}, err
	}
	if _, err := tx.Exec(`UPDATE hosts SET endpoint=?,address=?,token=?,state='connecting',last_error='' WHERE host_id=?`, host.Endpoint, host.Address, host.Token, host.ID); err != nil {
		return PairedHost{}, PairedHost{}, err
	}
	if err := tx.Commit(); err != nil {
		return PairedHost{}, PairedHost{}, err
	}
	repaired := previous
	repaired.Endpoint, repaired.Address, repaired.Token, repaired.State, repaired.LastError = host.Endpoint, host.Address, host.Token, "connecting", ""
	return repaired, previous, nil
}

const pairedHostColumns = `host_id,name,endpoint,address,token,state,last_error,last_contact_at,created_at,catalog_epoch,catalog_seq`

func scanPairedHost(row rowScanner) (PairedHost, error) {
	var host PairedHost
	var seq int64
	err := row.Scan(&host.ID, &host.Name, &host.Endpoint, &host.Address, &host.Token, &host.State, &host.LastError, &host.ConnectedAt, &host.CreatedAt, &host.CatalogEpoch, &seq)
	if seq > 0 {
		host.CatalogSeq = uint64(seq)
	}
	return host, err
}

func (r *Registry) ListHosts() ([]PairedHost, error) {
	rows, err := r.read.Query(`SELECT ` + pairedHostColumns + ` FROM hosts ORDER BY name`)
	if err != nil {
		return nil, err
	}
	return appendRows([]PairedHost{}, rows, scanPairedHost)
}

func (r *Registry) Host(ref string) (PairedHost, error) {
	ref = strings.ToLower(strings.TrimSpace(ref))
	host, err := scanPairedHost(r.read.QueryRow(`SELECT `+pairedHostColumns+` FROM hosts WHERE host_id=? OR name=? ORDER BY host_id=? DESC LIMIT 1`, ref, ref, ref))
	if errors.Is(err, sql.ErrNoRows) {
		return PairedHost{}, fmt.Errorf("%w: %s", ErrHostNotFound, ref)
	}
	return host, err
}

func (r *Registry) RemoveHost(hostID string) ([]CatalogEvent, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	if err := arrivingHostTx(tx, hostID); err != nil {
		return nil, err
	}
	result, err := tx.Exec(`DELETE FROM hosts WHERE host_id=?`, hostID)
	if err != nil {
		return nil, err
	}
	if changed, _ := result.RowsAffected(); changed == 0 {
		return nil, fmt.Errorf("%w: %s", ErrHostNotFound, hostID)
	}
	rows, err := tx.Query(`SELECT s.id,cs.projection_fingerprint FROM sessions s JOIN catalog_sessions cs ON cs.session_id=s.id WHERE s.host_id=?`, hostID)
	if err != nil {
		return nil, err
	}
	type removed struct{ id, entity string }
	cataloged, err := appendRows(nil, rows, func(row rowScanner) (removed, error) {
		var id, fingerprint string
		err := row.Scan(&id, &fingerprint)
		return removed{id: id, entity: projectionID(fingerprint, id)}, err
	})
	if err != nil {
		return nil, err
	}
	events := []CatalogEvent{}
	stamp := formatTimestamp(time.Now())
	for _, item := range cataloged {
		payload, _ := json.Marshal(map[string]string{"sessionId": item.entity, "reason": "host_removed"})
		event, created, err := appendCatalogEventTx(tx, CatalogEvent{DedupeKey: "session.removed:" + item.entity + ":" + stamp, Type: "session.removed", EntityID: item.entity, Payload: payload})
		if err != nil {
			return nil, err
		}
		if created {
			events = append(events, event)
		}
	}
	for _, statement := range []string{`DELETE FROM sessions WHERE host_id=?`, `DELETE FROM coordinators WHERE host_id=?`, `DELETE FROM host_held_actions WHERE host_id=?`, `DELETE FROM peer_host_keys WHERE host_id=?`} {
		if _, err := tx.Exec(statement, hostID); err != nil {
			return nil, err
		}
	}
	if err := syncDeliveryAsksTx(tx, time.Now()); err != nil {
		return nil, err
	}
	return events, tx.Commit()
}

func projectionID(fingerprint, fallback string) string {
	var projection struct {
		ID string `json:"id"`
	}
	if json.Unmarshal([]byte(fingerprint), &projection) == nil && projection.ID != "" {
		return projection.ID
	}
	return fallback
}

func (r *Registry) RecordHostContact(hostID, state, lastError string, contacted bool) error {
	if contacted {
		_, err := r.db.Exec(`UPDATE hosts SET state=?,last_error=?,last_contact_at=? WHERE host_id=?`, state, lastError, formatTimestamp(time.Now()), hostID)
		return err
	}
	_, err := r.db.Exec(`UPDATE hosts SET state=?,last_error=? WHERE host_id=?`, state, lastError, hostID)
	return err
}

func (r *Registry) RecordHostCatalogCursor(hostID, epoch string, seq uint64) error {
	_, err := r.db.Exec(`UPDATE hosts SET catalog_epoch=?,catalog_seq=? WHERE host_id=?`, epoch, int64(seq), hostID)
	return err
}

func (r *Registry) HostCatalogEpoch(hostID string) (string, error) {
	var epoch string
	err := r.read.QueryRow(`SELECT catalog_epoch FROM hosts WHERE host_id=?`, hostID).Scan(&epoch)
	return epoch, err
}

func (r *Registry) HostRetiredClock(hostID string) (*int64, error) {
	var clock int64
	if err := r.read.QueryRow(`SELECT catalog_retired_clock FROM hosts WHERE host_id=?`, hostID).Scan(&clock); err != nil {
		return nil, err
	}
	if clock < 0 {
		return nil, nil
	}
	return &clock, nil
}

func (r *Registry) RecordHostRetiredClock(hostID string, clock int64) error {
	_, err := r.db.Exec(`UPDATE hosts SET catalog_retired_clock=? WHERE host_id=?`, clock, hostID)
	return err
}

func (r *Registry) SessionHost(sessionID string) (string, error) {
	var hostID string
	err := r.read.QueryRow(`SELECT host_id FROM sessions WHERE id=?`, sessionID).Scan(&hostID)
	return hostID, err
}

type HostCatalogRow struct {
	Session           surface.Session
	EntityID          string
	Projection        json.RawMessage
	Project           json.RawMessage
	Checkout          json.RawMessage
	UnavailableReason string
	ObservedAt        time.Time
	RegisteredAt      time.Time
	// QueueCount is the owning host's own count. The stored projection's
	// queueCount adds the sends this daemon holds for the session.
	QueueCount int
}

func (r *Registry) ApplyHostCatalogRow(hostID string, row HostCatalogRow) (CatalogEvent, bool, error) {
	decoded, err := decodeHostCatalogRow(hostID, row)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	tx, err := r.db.Begin()
	if err != nil {
		return CatalogEvent{}, false, err
	}
	defer tx.Rollback()
	event, created, err := applyHostCatalogRowTx(tx, hostID, decoded)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	if created {
		if err := trimCatalogEventsAfterTx(tx, event.Seq); err != nil {
			return CatalogEvent{}, false, err
		}
	}
	return event, created, tx.Commit()
}

// HostCoordinators becomes the whole mirror of a host's coordinators. Each
// entry's project id is already as this host names it. A host read afresh
// mid-move drops its moving lead; MovedTo keeps it listed on its new host.
type HostCoordinators struct {
	Entries []CoordinatorEntry
	MovedTo map[string]string
}

// Refused is keyed by the row's index. Everything else was committed.
type HostCatalogBatchResult struct {
	Refused      map[int]error
	Coordinators error
}

type HostCatalogBatch struct {
	hostID       string
	rows         []decodedHostCatalogRow
	refused      map[int]error
	coordinators *HostCoordinators
}

// Decoding needs no lock, so it is done before a batch is applied. Nil
// coordinators leave the host's as they are.
func NewHostCatalogBatch(hostID string, rows []HostCatalogRow, coordinators *HostCoordinators) HostCatalogBatch {
	batch := HostCatalogBatch{hostID: hostID, rows: make([]decodedHostCatalogRow, len(rows)), refused: map[int]error{}, coordinators: coordinators}
	for index, row := range rows {
		decoded, err := decodeHostCatalogRow(hostID, row)
		if err != nil {
			batch.refused[index] = err
			continue
		}
		batch.rows[index] = decoded
	}
	return batch
}

func (r *Registry) ApplyHostCatalogBatch(batch HostCatalogBatch) (HostCatalogBatchResult, error) {
	result := HostCatalogBatchResult{Refused: maps.Clone(batch.refused)}
	tx, err := r.db.Begin()
	if err != nil {
		return HostCatalogBatchResult{}, err
	}
	defer tx.Rollback()
	if batch.coordinators != nil {
		result.Coordinators, err = attemptTx(tx, func() error {
			return replaceHostCoordinatorsTx(tx, batch.hostID, batch.coordinators.Entries, batch.coordinators.MovedTo)
		})
		if err != nil {
			return HostCatalogBatchResult{}, err
		}
	}
	latest := uint64(0)
	for index, row := range batch.rows {
		if result.Refused[index] != nil {
			continue
		}
		refused, err := attemptTx(tx, func() error {
			event, created, err := applyHostCatalogRowTx(tx, batch.hostID, row)
			if err == nil && created {
				latest = event.Seq
			}
			return err
		})
		if err != nil {
			return HostCatalogBatchResult{}, err
		}
		if refused != nil {
			result.Refused[index] = refused
		}
	}
	if latest > 0 {
		if err := trimCatalogEventsAfterTx(tx, latest); err != nil {
			return HostCatalogBatchResult{}, err
		}
	}
	return result, tx.Commit()
}

func attemptTx(tx *sql.Tx, write func() error) (failed, err error) {
	if _, err := tx.Exec(`SAVEPOINT attempt`); err != nil {
		return nil, err
	}
	if failed = write(); failed != nil {
		if _, err := tx.Exec(`ROLLBACK TO attempt`); err != nil {
			return failed, errors.Join(failed, err)
		}
	}
	_, err = tx.Exec(`RELEASE attempt`)
	return failed, err
}

type decodedHostCatalogRow struct {
	HostCatalogRow
	projection                                            map[string]any
	waitingOn, background, usageLimit, turnStop, settings []byte
}

func decodeHostCatalogRow(hostID string, row HostCatalogRow) (decodedHostCatalogRow, error) {
	if hostID == "" || row.Session.ID == "" || row.EntityID == "" {
		return decodedHostCatalogRow{}, fmt.Errorf("host catalog row requires host, session and entity ids")
	}
	if row.Session.RuntimeKind == "" {
		return decodedHostCatalogRow{}, fmt.Errorf("host catalog row %s: no runtime kind", row.Session.ID)
	}
	var projection map[string]any
	if err := json.Unmarshal(row.Projection, &projection); err != nil {
		return decodedHostCatalogRow{}, fmt.Errorf("host catalog projection must be a JSON object: %w", err)
	}
	// The host's projection is the only record of what its session waits on,
	// runs in the background, is limited by and was stopped by.
	var asked struct {
		WaitingOn       *surface.Waiting          `json:"waitingOn"`
		BackgroundTasks *surface.BackgroundTasks  `json:"backgroundTasks"`
		UsageLimit      *surface.UsageLimit       `json:"usageLimit"`
		TurnStop        *surface.TurnStop         `json:"turnStop"`
		Settings        *surface.ObservedSettings `json:"settings"`
	}
	if err := json.Unmarshal(row.Projection, &asked); err != nil {
		return decodedHostCatalogRow{}, fmt.Errorf("host catalog waiting state: %w", err)
	}
	waitingOn := []byte{}
	if asked.WaitingOn != nil {
		encoded, err := json.Marshal(asked.WaitingOn)
		if err != nil {
			return decodedHostCatalogRow{}, err
		}
		waitingOn = encoded
	}
	background, err := encodeCatalogBackground(asked.BackgroundTasks)
	if err != nil {
		return decodedHostCatalogRow{}, err
	}
	usageLimit, err := encodeCatalogUsageLimit(asked.UsageLimit)
	if err != nil {
		return decodedHostCatalogRow{}, err
	}
	turnStop, err := encodeCatalogTurnStop(asked.TurnStop)
	if err != nil {
		return decodedHostCatalogRow{}, err
	}
	settings, err := encodeCatalogSettings(asked.Settings)
	if err != nil {
		return decodedHostCatalogRow{}, err
	}
	if len(row.Project) == 0 {
		row.Project = json.RawMessage(`null`)
	}
	if len(row.Checkout) == 0 {
		row.Checkout = json.RawMessage(`{}`)
	}
	if row.ObservedAt.IsZero() {
		row.ObservedAt = time.Now().UTC()
	}
	return decodedHostCatalogRow{HostCatalogRow: row, projection: projection, waitingOn: waitingOn, background: background, usageLimit: usageLimit, turnStop: turnStop, settings: settings}, nil
}

// Process and transcript columns stay empty: they describe another machine.
// The caller trims the events once it has written its rows.
func applyHostCatalogRowTx(tx *sql.Tx, hostID string, row decodedHostCatalogRow) (CatalogEvent, bool, error) {
	projection := row.projection
	var paired int
	if err := tx.QueryRow(`SELECT COUNT(*) FROM hosts WHERE host_id=?`, hostID).Scan(&paired); err != nil {
		return CatalogEvent{}, false, err
	}
	if paired == 0 {
		return CatalogEvent{}, false, fmt.Errorf("host %s is not paired", hostID)
	}
	var owner string
	err := tx.QueryRow(`SELECT host_id FROM sessions WHERE id=?`, row.Session.ID).Scan(&owner)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return CatalogEvent{}, false, err
	}
	if err == nil && owner != hostID {
		return CatalogEvent{}, false, SessionOwnedError{SessionID: row.Session.ID, HostID: owner}
	}
	session := row.Session
	staysRetired, err := catalogRowStaysRetiredTx(tx, session)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	lastActiveMS := int64(0)
	if !session.LastActive.IsZero() {
		lastActiveMS = session.LastActive.UnixMilli()
	}
	parentID, rootID, depth, nickname, role := subagentValues(session)
	registered := ""
	if !row.RegisteredAt.IsZero() {
		registered = formatRegisteredAt(row.RegisteredAt)
	}
	if _, err := tx.Exec(`INSERT INTO sessions(id,host_id,surface,name,cwd,status,ended,source,transport,runtime_kind,configured_model,last_active_ms,parent_session_id,root_session_id,subagent_depth,agent_nickname,agent_role,registered_at,updated_at)
		VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,COALESCE(NULLIF(?,''),datetime('now')),datetime('now'))
		ON CONFLICT(id) DO UPDATE SET surface=excluded.surface,name=excluded.name,cwd=excluded.cwd,status=excluded.status,ended=excluded.ended,source=excluded.source,
		transport=excluded.transport,runtime_kind=excluded.runtime_kind,configured_model=excluded.configured_model,last_active_ms=excluded.last_active_ms,parent_session_id=excluded.parent_session_id,
		root_session_id=excluded.root_session_id,subagent_depth=excluded.subagent_depth,agent_nickname=excluded.agent_nickname,agent_role=excluded.agent_role,
		registered_at=CASE WHEN ?='' THEN sessions.registered_at ELSE excluded.registered_at END,updated_at=datetime('now')`,
		session.ID, hostID, string(session.Surface), session.Name, session.Cwd, string(session.Status), b2i(sessionEnded(session)), session.Source, session.Transport, string(session.RuntimeKind), session.ConfiguredModel, lastActiveMS, parentID, rootID, depth, nickname, role, registered, registered); err != nil {
		return CatalogEvent{}, false, err
	}
	prior, err := readCatalogSessionPrior(tx, session.ID)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	held, err := queueCountTx(tx, session.ID)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	projection["queueCount"] = row.QueueCount + held
	encoded, err := json.Marshal(projection)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	fingerprint := string(encoded)
	var priorHostCount int
	if prior.found {
		if err := tx.QueryRow(`SELECT host_queue_count FROM catalog_sessions WHERE session_id=?`, session.ID).Scan(&priorHostCount); err != nil {
			return CatalogEvent{}, false, err
		}
	}
	if prior.found && SameProjection(prior.fingerprint, fingerprint) && prior.unavailable == row.UnavailableReason {
		if priorHostCount != row.QueueCount {
			if _, err := tx.Exec(`UPDATE catalog_sessions SET host_queue_count=? WHERE session_id=?`, row.QueueCount, session.ID); err != nil {
				return CatalogEvent{}, false, err
			}
		}
		return CatalogEvent{}, false, nil
	}
	generation, err := nextProjectionGenerationTx(tx)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	observedAt := row.ObservedAt.UTC()
	if _, err := tx.Exec(`INSERT INTO catalog_sessions(session_id,host_project,checkout,unavailable_reason,observed_at,projection_fingerprint,projection_generation,discovery_failures,host_queue_count,waiting_on,background_tasks,usage_limit,turn_stop,settings)
		VALUES(?,?,?,?,?,?,?,0,?,?,?,?,?,?) ON CONFLICT(session_id) DO UPDATE SET host_project=excluded.host_project,checkout=excluded.checkout,
		unavailable_reason=excluded.unavailable_reason,observed_at=excluded.observed_at,misses=0,retired=CASE WHEN ? THEN catalog_sessions.retired ELSE 0 END,projection_fingerprint=excluded.projection_fingerprint,
		projection_generation=excluded.projection_generation,discovery_failures=0,host_queue_count=excluded.host_queue_count,waiting_on=excluded.waiting_on,background_tasks=excluded.background_tasks,usage_limit=excluded.usage_limit,turn_stop=excluded.turn_stop,settings=excluded.settings`,
		session.ID, []byte(row.Project), []byte(row.Checkout), row.UnavailableReason, formatTimestamp(observedAt), fingerprint, generation, row.QueueCount, row.waitingOn, row.background, row.usageLimit, row.turnStop, row.settings, staysRetired); err != nil {
		return CatalogEvent{}, false, err
	}
	changes, known := prior.changesFrom(fingerprint, row.Project, row.Checkout, row.UnavailableReason)
	if !known {
		changes = nil
	}
	if replaced := projectionID(prior.fingerprint, row.EntityID); prior.found && replaced != row.EntityID {
		payload, err := json.Marshal(map[string]string{"sessionId": replaced, "reason": "moved_to_host", "rekeyedTo": row.EntityID})
		if err != nil {
			return CatalogEvent{}, false, err
		}
		if _, _, err := insertCatalogEventTx(tx, CatalogEvent{DedupeKey: fmt.Sprintf("session.removed:%s:%d", replaced, generation), Type: "session.removed", EntityID: replaced, Payload: payload}); err != nil {
			return CatalogEvent{}, false, err
		}
	}
	event, created, err := insertHostUpsertTx(tx, row.EntityID, projection, changes, generation, observedAt, row.UnavailableReason)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	return event, created, nil
}

func appendHostUpsertTx(tx *sql.Tx, entityID string, projection map[string]any, changes []string, generation int64, observedAt time.Time, unavailable string) (CatalogEvent, bool, error) {
	event, created, err := insertHostUpsertTx(tx, entityID, projection, changes, generation, observedAt, unavailable)
	if err != nil || !created {
		return event, created, err
	}
	return event, created, trimCatalogEventsAfterTx(tx, event.Seq)
}

func insertHostUpsertTx(tx *sql.Tx, entityID string, projection map[string]any, changes []string, generation int64, observedAt time.Time, unavailable string) (CatalogEvent, bool, error) {
	projection["freshness"] = CatalogFreshness{Generation: uint64(generation), ObservedAt: observedAt, Stale: unavailable != ""}
	envelope := map[string]any{"session": projection}
	if changes != nil {
		envelope[catalogChangedKey] = changes
	}
	payload, err := json.Marshal(envelope)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	return insertCatalogEventTx(tx, CatalogEvent{DedupeKey: fmt.Sprintf("session.upserted:%s:%d", entityID, generation), Type: "session.upserted", EntityID: entityID, Payload: payload})
}

func (r *Registry) RemoveHostCatalogRow(hostID, sessionID, entityID, reason string) (CatalogEvent, bool, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return CatalogEvent{}, false, err
	}
	defer tx.Rollback()
	var fingerprint string
	err = tx.QueryRow(`SELECT cs.projection_fingerprint FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id WHERE cs.session_id=? AND s.host_id=?`, sessionID, hostID).Scan(&fingerprint)
	if errors.Is(err, sql.ErrNoRows) {
		return CatalogEvent{}, false, tx.Commit()
	}
	if err != nil {
		return CatalogEvent{}, false, err
	}
	if _, err := tx.Exec(`DELETE FROM catalog_sessions WHERE session_id=?`, sessionID); err != nil {
		return CatalogEvent{}, false, err
	}
	entityID = projectionID(fingerprint, entityID)
	payload, _ := json.Marshal(map[string]string{"sessionId": entityID, "reason": reason})
	event, created, err := appendCatalogEventTx(tx, CatalogEvent{DedupeKey: "session.removed:" + entityID + ":" + formatTimestamp(time.Now()), Type: "session.removed", EntityID: entityID, Payload: payload})
	if err != nil {
		return CatalogEvent{}, false, err
	}
	return event, created, tx.Commit()
}

// releaseUnservedHostRowTx gives a local registration the id of a mirrored
// row its host no longer serves. A row the host still serves stays the host's.
// Sends still held for the host fail: one that never left is failed, one the
// host may have received is unknown.
func releaseUnservedHostRowTx(tx *sql.Tx, sessionID, hostID string) error {
	var served bool
	if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM catalog_sessions WHERE session_id=?)`, sessionID).Scan(&served); err != nil {
		return err
	}
	if served {
		return SessionOwnedError{SessionID: sessionID, HostID: hostID}
	}
	rows, err := tx.Query(`SELECT id,status FROM message_queue WHERE session_id=? AND host_request<>'' AND status IN ('pending','inflight')`, sessionID)
	if err != nil {
		return err
	}
	type held struct {
		id     int64
		status string
	}
	sends, err := appendRows(nil, rows, func(row rowScanner) (held, error) {
		var item held
		err := row.Scan(&item.id, &item.status)
		return item, err
	})
	if err != nil {
		return err
	}
	now := time.Now().UnixMilli()
	for _, item := range sends {
		failure := fmt.Sprintf("host %s stopped serving this session before the message was sent", hostID)
		if item.status == "inflight" {
			failure = fmt.Sprintf("delivery outcome is unknown: host %s stopped serving this session before confirming it; retry explicitly if it did not receive it", hostID)
		}
		if _, err := tx.Exec(`UPDATE message_queue SET status='dead',host_request='',refused=0,dead_at_ms=?,last_error=?,available_at_ms=0,inflight_at_ms=0,updated_at=datetime('now') WHERE id=?`, now, failure, item.id); err != nil {
			return err
		}
		if item.status == "inflight" {
			if err := markQueuedDeliveryIntent(tx, item.id, DeliveryIntentUnknown, surface.EvidenceUnknown, ""); err != nil {
				return err
			}
			continue
		}
		if err := finishQueuedDeliveryIntent(tx, item.id, failure); err != nil {
			return err
		}
	}
	if _, err := tx.Exec(`UPDATE sessions SET host_id='',updated_at=datetime('now') WHERE id=? AND host_id=?`, sessionID, hostID); err != nil {
		return err
	}
	return syncDeliveryAsksTx(tx, time.Now())
}

func (r *Registry) HostCatalogRows(hostID string) ([]CatalogSessionState, error) {
	return r.hostCatalogRows(hostID, "")
}

func (r *Registry) HostUnretiredCatalogRows(hostID string) ([]CatalogSessionState, error) {
	return r.hostCatalogRows(hostID, " AND cs.retired=0")
}

func (r *Registry) HostCatalogRowIDs(hostID string) ([]string, error) {
	return queryRows(r.read, []string{}, scanString, `SELECT cs.session_id FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id WHERE s.host_id=?`, hostID)
}

// A host retires only rows it holds ended and not current, so its list wins on the mirror.
func (r *Registry) RetireHostRows(hostID string, ids []string) error {
	if hostID == "" || len(ids) == 0 {
		return nil
	}
	encoded, err := json.Marshal(ids)
	if err != nil {
		return err
	}
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`UPDATE sessions SET ended=1 WHERE ended=0 AND host_id=? AND id IN (SELECT value FROM json_each(?))`, hostID, string(encoded)); err != nil {
		return err
	}
	if _, err := tx.Exec(`UPDATE catalog_sessions SET retired=1 WHERE retired=0 AND current=0
		AND session_id IN (SELECT id FROM sessions WHERE host_id=? AND id IN (SELECT value FROM json_each(?)))`, hostID, string(encoded)); err != nil {
		return err
	}
	return tx.Commit()
}

func (r *Registry) hostCatalogRows(hostID, filter string) ([]CatalogSessionState, error) {
	rows, err := r.read.Query(`SELECT `+catalogSessionColumns+`,cs.host_queue_count`+catalogSessionFrom+` WHERE s.host_id=?`+filter+` ORDER BY s.id`, hostID)
	if err != nil {
		return nil, err
	}
	return appendRows([]CatalogSessionState{}, rows, func(row rowScanner) (CatalogSessionState, error) {
		var queueCount int
		state, err := scanCatalogSessionWith(row, &queueCount)
		state.HostQueueCount = queueCount
		return state, err
	})
}

type HostSessionMatch struct {
	HostID  string
	ID      string
	Surface surface.SurfaceKind
	Name    string
	Alias   string
}

// Exact id or alias only: fuzzy matching needs the host itself.
func (r *Registry) MatchHostSessions(hostID, target string) ([]HostSessionMatch, error) {
	alias := strings.TrimPrefix(target, "@")
	rows, err := r.read.Query(`SELECT s.host_id,s.id,s.surface,s.name,coalesce(json_extract(cs.projection_fingerprint,'$.alias'),'')
		FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id
		WHERE s.host_id<>'' AND (?='' OR s.host_id=?) AND (s.id=? OR (?<>'' AND json_extract(cs.projection_fingerprint,'$.alias')=?))
		ORDER BY s.host_id,s.id`, hostID, hostID, target, alias, alias)
	if err != nil {
		return nil, err
	}
	return appendRows([]HostSessionMatch{}, rows, func(row rowScanner) (HostSessionMatch, error) {
		var match HostSessionMatch
		var kind string
		err := row.Scan(&match.HostID, &match.ID, &kind, &match.Name, &match.Alias)
		match.Surface = surface.SurfaceKind(kind)
		return match, err
	})
}

// HostDelivery is a send to a paired host's session that this daemon holds:
// pending was provably never sent, inflight was sent with an unknown outcome.
// Request is the exact action body, replayed only with the same key so the
// host's receipt store can never apply it twice.
type HostDelivery struct {
	ID        int64
	SessionID string
	Key       string
	Request   []byte
	Status    string
}

// QueueHostDelivery holds a request for the paired host that owns sessionID.
// source is who sent it and relayHops the relay legs so far, so a failure is
// put to its sender and a relayed one to nobody.
func (r *Registry) QueueHostDelivery(sessionID, message, key string, request []byte, sent bool, source string, relayHops int) (int64, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	id, err := queueHostDeliveryTx(tx, r.now(), sessionID, message, key, request, sent, source, relayHops)
	if err != nil {
		return 0, err
	}
	if err := tx.Commit(); err != nil {
		return 0, err
	}
	r.signalChange(ChangeHostDeliveries)
	_ = r.RecordHistory(HistoryEntry{Kind: "queued", SessionID: sessionID, SourceSessionID: source, QueueID: id, Message: message})
	return id, nil
}

func queueHostDeliveryTx(tx *sql.Tx, now time.Time, sessionID, message, key string, request []byte, sent bool, source string, relayHops int) (int64, error) {
	if key == "" || len(request) == 0 {
		return 0, fmt.Errorf("a held host delivery needs its idempotency key and request")
	}
	status, inflightAt, evidence := "pending", int64(0), surface.EvidenceQueued
	if sent {
		status, inflightAt, evidence = "inflight", now.UnixMilli(), surface.EvidenceUnknown
	}
	result, err := tx.Exec(`INSERT INTO message_queue(session_id,message,delivery_key,host_request,status,attempts,inflight_at_ms,evidence,source_session_id,relay_hops,updated_at)
		SELECT ?,?,?,?,?,1,?,?,?,?,datetime('now') WHERE EXISTS(SELECT 1 FROM sessions WHERE id=? AND host_id<>'')`,
		sessionID, message, key, request, status, inflightAt, evidence, source, relayHops, sessionID)
	if err != nil {
		return 0, err
	}
	if changed, _ := result.RowsAffected(); changed != 1 {
		return 0, fmt.Errorf("session %s is not owned by a paired host", sessionID)
	}
	return result.LastInsertId()
}

// HostSend is a message this host holds for a session a paired host owns,
// sent to that host as an ordinary send once it is reachable.
type HostSend struct {
	SessionID string
	Message   string
	Key       string
	// SourceSessionID names the sender. One of this host's sessions goes
	// qualified with this host's id, so the owner can reply across the
	// pairing; the person and the Agenthail CLI go as the owner's own
	// (ForwardSender), and any other sender goes without one.
	SourceSessionID string
	BusyDelivery    string
	// RelayHops counts relay legs so far, so a relay loop that crosses hosts
	// still stops at the hop limit.
	RelayHops int
	// SentAt is when the message was sent, so the owner queues it as that
	// old however long this host held it.
	SentAt time.Time
}

// QueueHostSend holds a send for its host.
func (r *Registry) QueueHostSend(send HostSend) (int64, error) {
	request, err := r.hostSendRequest(send)
	if err != nil {
		return 0, err
	}
	return r.QueueHostDelivery(send.SessionID, send.Message, send.Key, request, false, send.SourceSessionID, send.RelayHops)
}

// ForwardSender names the person or the Agenthail CLI on a request for a
// paired host, which has its own of each: the person goes as the author with
// the name this host has for them, the CLI as no sender at all. It reports
// false for any other sender.
func (r *Registry) ForwardSender(request map[string]any, source string) (bool, error) {
	return forwardSender(r.read, request, source)
}

func forwardSender(q catalogQuerier, request map[string]any, source string) (bool, error) {
	switch source {
	case surface.PersonSessionID:
		name, err := personName(q)
		if err != nil {
			return false, err
		}
		request["author"], request["personName"] = string(surface.AuthorPerson), name
		return true, nil
	case surface.CLISessionID:
		delete(request, "author")
		delete(request, "personName")
		return true, nil
	case surface.SystemSessionID:
		delete(request, "author")
		delete(request, "personName")
		request["sourceSessionId"] = surface.SystemSessionID
		return true, nil
	}
	return false, nil
}

func (r *Registry) hostSendRequest(send HostSend) ([]byte, error) {
	if send.SentAt.IsZero() {
		send.SentAt = r.now()
	}
	return hostSendRequest(r.read, send)
}

// hostSendRequest reads through q: inside a write transaction it must be that
// transaction, since the writer pool has its one connection.
func hostSendRequest(q catalogQuerier, send HostSend) ([]byte, error) {
	request := map[string]any{"action": "send", "sessionId": send.SessionID, "message": send.Message}
	if !send.SentAt.IsZero() {
		request["sentAt"] = send.SentAt.UTC().Format(time.RFC3339Nano)
	}
	own, err := forwardSender(q, request, send.SourceSessionID)
	if err != nil {
		return nil, err
	}
	if !own && send.SourceSessionID != "" {
		var owner, name, alias string
		err := q.QueryRow(`SELECT s.host_id,s.name,COALESCE((SELECT a.name FROM aliases a WHERE a.session_id=s.id),'') FROM sessions s WHERE s.id=?`, send.SourceSessionID).Scan(&owner, &name, &alias)
		if err != nil && !errors.Is(err, sql.ErrNoRows) {
			return nil, err
		}
		if err == nil && owner == "" {
			var identity string
			if err := q.QueryRow(`SELECT host_id FROM host_identity WHERE id=1`).Scan(&identity); err != nil {
				return nil, err
			}
			label := send.SourceSessionID
			if alias != "" {
				label = "@" + alias
			} else if name != "" {
				label = name
			}
			request["sourceSessionId"] = hosts.Qualify(identity, send.SourceSessionID)
			request["sourceName"] = label
		}
	}
	if send.BusyDelivery != "" {
		request["busyDelivery"] = send.BusyDelivery
	}
	if send.RelayHops > 0 {
		request["relayHops"] = send.RelayHops
	}
	return json.Marshal(request)
}

func (r *Registry) HostDeliveries(hostID string) ([]HostDelivery, error) {
	rows, err := r.read.Query(`SELECT q.id,q.session_id,q.delivery_key,q.host_request,q.status FROM message_queue q JOIN sessions s ON s.id=q.session_id
		WHERE s.host_id=? AND q.host_request<>'' AND q.status IN ('pending','inflight') ORDER BY q.id`, hostID)
	if err != nil {
		return nil, err
	}
	return appendRows([]HostDelivery{}, rows, func(row rowScanner) (HostDelivery, error) {
		var item HostDelivery
		err := row.Scan(&item.ID, &item.SessionID, &item.Key, &item.Request, &item.Status)
		return item, err
	})
}

// ClaimHostDelivery marks a held delivery inflight before it is replayed and
// returns when it first went inflight, the start of its confirmation window.
// A row another drain or a cancel already moved is not claimed and must not
// be sent.
func (r *Registry) ClaimHostDelivery(id int64) (time.Time, bool, error) {
	now := r.now().UnixMilli()
	var inflightAt int64
	err := r.db.QueryRow(`UPDATE message_queue SET evidence=?,inflight_at_ms=CASE WHEN status='pending' THEN ? ELSE inflight_at_ms END,status='inflight',attempts=attempts+1,updated_at=datetime('now')
		WHERE id=? AND host_request<>'' AND status IN ('pending','inflight') RETURNING inflight_at_ms`, surface.EvidenceUnknown, now, id).Scan(&inflightAt)
	if errors.Is(err, sql.ErrNoRows) {
		return time.Time{}, false, nil
	}
	if err != nil {
		return time.Time{}, false, err
	}
	return time.UnixMilli(inflightAt), true, nil
}

// ReleaseHostDelivery returns a claimed delivery that provably never left
// this daemon to pending.
func (r *Registry) ReleaseHostDelivery(id int64) error {
	_, err := r.db.Exec(`UPDATE message_queue SET status='pending',evidence=?,inflight_at_ms=0,updated_at=datetime('now') WHERE id=? AND host_request<>'' AND status='inflight'`, surface.EvidenceQueued, id)
	return err
}
