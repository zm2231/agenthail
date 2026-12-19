package registry

import (
	"cmp"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
)

// AccountPin names one account of a proxy a session's requests go to, by
// the model prefix that proxy serves it under. A pin with no account leaves
// the session to the proxy's own pick whatever its project's default.
type AccountPin struct {
	Provider string `json:"provider"`
	Proxy    string `json:"proxy"`
	Account  string `json:"account"`
	Prefix   string `json:"prefix"`
	Label    string `json:"label,omitempty"`
}

func (p AccountPin) Automatic() bool { return p.Account == "" }

func (p AccountPin) valid() error {
	if p.Provider == "" || p.Proxy == "" || (p.Account == "") != (p.Prefix == "") || strings.Contains(p.Prefix, "/") {
		return fmt.Errorf("an account pin needs a provider, a proxy, and an account with a prefix without a slash or neither")
	}
	return nil
}

func (r *Registry) SessionAccount(sessionID string) (*AccountPin, error) {
	return sessionAccount(r.read.QueryRow(`SELECT pin FROM session_accounts WHERE session_id=?`, sessionID), sessionID)
}

func sessionAccount(row *sql.Row, sessionID string) (*AccountPin, error) {
	var raw string
	err := row.Scan(&raw)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var pin AccountPin
	if err := json.Unmarshal([]byte(raw), &pin); err != nil {
		return nil, fmt.Errorf("session %s account pin: %w", sessionID, err)
	}
	return &pin, nil
}

// SetSessionAccount pins the session to an account; nil clears the pin.
func (r *Registry) SetSessionAccount(sessionID string, pin *AccountPin) error {
	if pin == nil {
		_, err := r.db.Exec(`DELETE FROM session_accounts WHERE session_id=?`, sessionID)
		return err
	}
	if err := pin.valid(); err != nil {
		return err
	}
	raw, err := json.Marshal(pin)
	if err != nil {
		return err
	}
	_, err = r.db.Exec(`INSERT INTO session_accounts(session_id,pin) VALUES(?,?) ON CONFLICT(session_id) DO UPDATE SET pin=excluded.pin`, sessionID, string(raw))
	return err
}

// CompleteRootMove marks a move of a session to another config root done
// and, in the same transaction, drops the session's account pin unless it is
// to proxy, the one the new root runs through ("" for none). No reader sees
// the move done with a pin to a proxy the session no longer reaches, or
// without the session's history saying it moved and which pin it dropped.
// It returns the pin it dropped.
func (r *Registry) CompleteRootMove(id, sessionID, root, detail, proxy string, from ...string) (*AccountPin, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	changed, err := setMoveStateTx(tx, r.now(), id, MoveDone, detail, from...)
	if err != nil {
		return nil, err
	}
	if changed {
		if err := recordHistory(tx, HistoryEntry{Kind: "session-operation", SessionID: sessionID, Result: "moved to account " + root}); err != nil {
			return nil, err
		}
	}
	pin, err := sessionAccount(tx.QueryRow(`SELECT pin FROM session_accounts WHERE session_id=?`, sessionID), sessionID)
	if err != nil {
		return nil, err
	}
	if pin != nil && pin.Proxy == proxy {
		pin = nil
	}
	if pin != nil {
		if _, err := tx.Exec(`DELETE FROM session_accounts WHERE session_id=?`, sessionID); err != nil {
			return nil, err
		}
		if err := recordHistory(tx, AccountLeftBehind(sessionID, *pin, "its config directory no longer runs through that proxy")); err != nil {
			return nil, err
		}
	}
	return pin, r.commitMoveIn(tx)
}

// AccountLeftBehind is the history entry of a session that lost its account
// pin, and why.
func AccountLeftBehind(sessionID string, pin AccountPin, why string) HistoryEntry {
	label := cmp.Or(pin.Label, pin.Account, "the proxy's own pick")
	return HistoryEntry{Kind: "session-operation", SessionID: sessionID, Result: "left its account " + label + " on the " + pin.Proxy + " proxy: " + why}
}
