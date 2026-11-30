package registry

import (
	"crypto/rand"
	"crypto/sha256"
	"database/sql"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"strings"
	"time"
)

const (
	SessionTokenPrefix     = "ahs_"
	CredentialIdleLifetime = 24 * time.Hour
	CredentialMaxLifetime  = 30 * 24 * time.Hour
)

const (
	RevokedRotated        = "rotated"
	RevokedSessionArchive = "session_archived"
	RevokedSessionMoved   = "session_moved"
	RevokedByPerson       = "revoked"
)

var (
	ErrCredentialUnknown    = errors.New("unknown session credential")
	ErrCredentialExpired    = errors.New("session credential expired")
	ErrCredentialMaxExpired = errors.New("session credential reached its maximum lifetime")
	ErrCredentialPending    = errors.New("session credential not yet bound to its thread")
)

type CredentialRevokedError struct{ Reason string }

func (e CredentialRevokedError) Error() string {
	return "session credential revoked: " + e.Reason
}

type SessionCredential struct {
	ID            int64
	SessionID     string
	CreatedAt     time.Time
	LastUsedAt    time.Time
	IdleExpiresAt time.Time
	MaxExpiresAt  time.Time
}

// IssuedCredential carries the raw token only when one was minted; a reused credential's token is never recoverable.
type IssuedCredential struct {
	Credential SessionCredential
	Token      string
}

func HashSessionToken(token string) string {
	sum := sha256.Sum256([]byte(token))
	return hex.EncodeToString(sum[:])
}

func newSessionToken() (string, error) {
	raw := make([]byte, 32)
	if _, err := rand.Read(raw); err != nil {
		return "", err
	}
	return SessionTokenPrefix + base64.RawURLEncoding.EncodeToString(raw), nil
}

func (r *Registry) IssueSessionCredential(sessionID string, now time.Time) (IssuedCredential, error) {
	return r.issueSessionCredential(sessionID, now, false)
}

func (r *Registry) RotateSessionCredential(sessionID string, now time.Time) (IssuedCredential, error) {
	return r.issueSessionCredential(sessionID, now, true)
}

func (r *Registry) issueSessionCredential(sessionID string, now time.Time, rotate bool) (IssuedCredential, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return IssuedCredential{}, err
	}
	defer tx.Rollback()
	hostID, archived, err := sessionPlacement(tx, sessionID)
	if err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return IssuedCredential{}, fmt.Errorf("session %s is not registered", sessionID)
		}
		return IssuedCredential{}, err
	}
	if hostID != "" || archived != 0 {
		return IssuedCredential{}, fmt.Errorf("session %s is not a live local session", sessionID)
	}
	row, err := scanCredential(tx.QueryRow(credentialSelect+` WHERE session_id=? AND revoked_at_ms=0`, sessionID))
	live := row.SessionCredential
	switch {
	case errors.Is(err, sql.ErrNoRows):
	case err != nil:
		return IssuedCredential{}, err
	case !rotate && live.MaxExpiresAt.After(now):
		idle := now.Add(CredentialIdleLifetime)
		if _, err := tx.Exec(`UPDATE session_credentials SET idle_expires_at_ms=? WHERE id=?`, idle.UnixMilli(), live.ID); err != nil {
			return IssuedCredential{}, err
		}
		live.IdleExpiresAt = time.UnixMilli(idle.UnixMilli())
		return IssuedCredential{Credential: live}, tx.Commit()
	default:
		if _, err := tx.Exec(`UPDATE session_credentials SET revoked_at_ms=?,revoked_reason=? WHERE id=?`, now.UnixMilli(), RevokedRotated, live.ID); err != nil {
			return IssuedCredential{}, err
		}
	}
	token, err := newSessionToken()
	if err != nil {
		return IssuedCredential{}, err
	}
	idle, max := now.Add(CredentialIdleLifetime), now.Add(CredentialMaxLifetime)
	result, err := tx.Exec(`INSERT INTO session_credentials(session_id,token_hash,created_at_ms,idle_expires_at_ms,max_expires_at_ms) VALUES(?,?,?,?,?)`,
		sessionID, HashSessionToken(token), now.UnixMilli(), idle.UnixMilli(), max.UnixMilli())
	if err != nil {
		return IssuedCredential{}, err
	}
	id, err := result.LastInsertId()
	if err != nil {
		return IssuedCredential{}, err
	}
	if err := tx.Commit(); err != nil {
		return IssuedCredential{}, err
	}
	return IssuedCredential{Token: token, Credential: SessionCredential{
		ID: id, SessionID: sessionID,
		CreatedAt: time.UnixMilli(now.UnixMilli()), IdleExpiresAt: time.UnixMilli(idle.UnixMilli()), MaxExpiresAt: time.UnixMilli(max.UnixMilli()),
	}}, nil
}

// CredentialIdleError is ErrCredentialExpired for an unused day, naming the
// session so the caller can renew it with AuthenticateRunningSessionToken
// while that session runs.
type CredentialIdleError struct{ SessionID string }

func (e CredentialIdleError) Error() string { return ErrCredentialExpired.Error() }

func (e CredentialIdleError) Is(target error) bool { return target == ErrCredentialExpired }

func (r *Registry) AuthenticateSessionToken(token string, now time.Time) (SessionCredential, error) {
	return r.authenticateSessionToken(token, now, false)
}

// AuthenticateRunningSessionToken also accepts and renews a credential past
// its idle expiry, for a session the caller knows is running.
func (r *Registry) AuthenticateRunningSessionToken(token string, now time.Time) (SessionCredential, error) {
	return r.authenticateSessionToken(token, now, true)
}

// credentialUseResolution is how stale a credential's stored use may be: its
// idle expiry is a day away, so a use within this of the last one is not
// written again.
const credentialUseResolution = time.Minute

// authenticateSessionToken only reads. The use it records is written after
// it, so a request is never held up by the registry's writer; an ended
// session's credential is refused from the sessions table as it stands.
func (r *Registry) authenticateSessionToken(token string, now time.Time, running bool) (SessionCredential, error) {
	if !strings.HasPrefix(token, SessionTokenPrefix) {
		return SessionCredential{}, ErrCredentialUnknown
	}
	hash := HashSessionToken(token)
	// A stamp is taken before the row: a write that lands between the two
	// is then in the row.
	used, stamped := r.credentialUse.pendingStamp(hash)
	row, err := scanCredential(r.callers.QueryRow(credentialSelect+` WHERE token_hash=?`, hash))
	if errors.Is(err, sql.ErrNoRows) {
		return SessionCredential{}, ErrCredentialUnknown
	}
	if err != nil {
		return SessionCredential{}, err
	}
	if row.SessionID == "" {
		if row.revokedAt == 0 && row.pendingExpiresAt > now.UnixMilli() {
			return SessionCredential{}, ErrCredentialPending
		}
		return SessionCredential{}, ErrCredentialUnknown
	}
	if row.revokedAt != 0 {
		return SessionCredential{}, CredentialRevokedError{Reason: row.revokedReason}
	}
	credential := row.SessionCredential
	hostID, archived, err := sessionPlacement(r.callers, credential.SessionID)
	if err != nil {
		return SessionCredential{}, err
	}
	if ended := endedReason(hostID, archived); ended != "" {
		return SessionCredential{}, CredentialRevokedError{Reason: ended}
	}
	if !credential.MaxExpiresAt.After(now) {
		return SessionCredential{}, ErrCredentialMaxExpired
	}
	if stamped && used > credential.LastUsedAt.UnixMilli() {
		credential.LastUsedAt = time.UnixMilli(used)
		credential.IdleExpiresAt = time.UnixMilli(used).Add(CredentialIdleLifetime)
	}
	if !running && !credential.IdleExpiresAt.After(now) {
		return SessionCredential{}, CredentialIdleError{SessionID: credential.SessionID}
	}
	if now.Sub(credential.LastUsedAt) >= credentialUseResolution {
		r.credentialUse.stamp(hash, now.UnixMilli())
	}
	credential.LastUsedAt = time.UnixMilli(now.UnixMilli())
	credential.IdleExpiresAt = time.UnixMilli(now.UnixMilli()).Add(CredentialIdleLifetime)
	return credential, nil
}

func (r *Registry) CredentialSession(token string) string {
	if !strings.HasPrefix(token, SessionTokenPrefix) {
		return ""
	}
	var sessionID sql.NullString
	_ = r.callers.QueryRow(`SELECT session_id FROM session_credentials WHERE token_hash=?`, HashSessionToken(token)).Scan(&sessionID)
	return sessionID.String
}

func (r *Registry) writeCredentialUse(hash string, usedAt int64) error {
	_, err := r.db.Exec(`UPDATE session_credentials SET last_used_at_ms=MAX(last_used_at_ms,?),idle_expires_at_ms=MAX(idle_expires_at_ms,?) WHERE token_hash=? AND revoked_at_ms=0`,
		usedAt, usedAt+CredentialIdleLifetime.Milliseconds(), hash)
	return err
}

func (r *Registry) ReviveSessionCredential(sessionID string, now time.Time) error {
	_, err := r.db.Exec(`UPDATE session_credentials SET idle_expires_at_ms=? WHERE session_id=? AND revoked_at_ms=0 AND max_expires_at_ms>?`, now.Add(CredentialIdleLifetime).UnixMilli(), sessionID, now.UnixMilli())
	return err
}

func (r *Registry) RevokeSessionCredentials(sessionID, reason string, now time.Time) error {
	_, err := r.db.Exec(`UPDATE session_credentials SET revoked_at_ms=?,revoked_reason=? WHERE session_id=? AND revoked_at_ms=0`, now.UnixMilli(), reason, sessionID)
	return err
}

// sessionPlacement counts a session arriving here by a move as this host's
// once its files are received: the process the move resumes connects to its
// MCP server before the move is recorded and the row stops naming the
// sending host.
func sessionPlacement(q interface{ QueryRow(string, ...any) *sql.Row }, sessionID string) (hostID string, archived int, err error) {
	err = q.QueryRow(`SELECT CASE WHEN s.host_id<>'' AND EXISTS(SELECT 1 FROM session_moves m WHERE m.conversation=s.id AND m.role='in' AND m.state=? AND m.peer_host=s.host_id) THEN '' ELSE s.host_id END,
		EXISTS(SELECT 1 FROM session_archive a WHERE a.session_id=s.id) FROM sessions s WHERE s.id=?`, MoveReceived, sessionID).Scan(&hostID, &archived)
	return hostID, archived, err
}

func endedReason(hostID string, archived int) string {
	switch {
	case archived != 0:
		return RevokedSessionArchive
	case hostID != "":
		return RevokedSessionMoved
	}
	return ""
}

const credentialSelect = `SELECT id,session_id,created_at_ms,last_used_at_ms,idle_expires_at_ms,max_expires_at_ms,revoked_at_ms,revoked_reason,pending_expires_at_ms FROM session_credentials`

type credentialRow struct {
	SessionCredential
	revokedAt        int64
	revokedReason    string
	pendingExpiresAt int64
}

func scanCredential(row *sql.Row) (credentialRow, error) {
	var result credentialRow
	var sessionID sql.NullString
	var created, used, idle, max int64
	if err := row.Scan(&result.ID, &sessionID, &created, &used, &idle, &max, &result.revokedAt, &result.revokedReason, &result.pendingExpiresAt); err != nil {
		return credentialRow{}, err
	}
	result.SessionID = sessionID.String
	result.CreatedAt, result.IdleExpiresAt, result.MaxExpiresAt = time.UnixMilli(created), time.UnixMilli(idle), time.UnixMilli(max)
	if used > 0 {
		result.LastUsedAt = time.UnixMilli(used)
	}
	return result, nil
}
