package registry

import (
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
	var raw string
	err := r.read.QueryRow(`SELECT pin FROM session_accounts WHERE session_id=?`, sessionID).Scan(&raw)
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
