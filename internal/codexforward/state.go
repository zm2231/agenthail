// Package codexforward serves Codex's unix control socket on a loopback
// websocket URL, which is the only transport Codex Desktop can be pointed at.
package codexforward

import (
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"

	"github.com/zm2231/agenthail/internal/atomicfile"
)

// A running Desktop keeps the URL from its launch and redials it, so the
// state must survive daemon restarts unchanged.
type State struct {
	Port   int    `json:"port"`
	Secret string `json:"secret"`
}

func (s State) URL() string {
	return fmt.Sprintf("ws://127.0.0.1:%d/%s", s.Port, s.Secret)
}

func StatePath(agenthailState string) string {
	return filepath.Join(agenthailState, "codex-desktop-forward.json")
}

var ErrNoState = errors.New("Agenthail's daemon has not started the Codex Desktop forward on this host")

func Load(path string) (State, error) {
	data, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		return State{}, ErrNoState
	}
	if err != nil {
		return State{}, err
	}
	var state State
	if err := json.Unmarshal(data, &state); err != nil {
		return State{}, fmt.Errorf("read %s: %w", path, err)
	}
	if state.Port <= 0 || state.Port > 65535 || len(state.Secret) < secretChars {
		return State{}, fmt.Errorf("%s names no usable port and secret", path)
	}
	return state, nil
}

const secretBytes = 32

var secretChars = base64.RawURLEncoding.EncodedLen(secretBytes)

func newSecret() (string, error) {
	raw := make([]byte, secretBytes)
	if _, err := rand.Read(raw); err != nil {
		return "", err
	}
	return base64.RawURLEncoding.EncodeToString(raw), nil
}

func save(path string, state State) error {
	data, err := json.Marshal(state)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return err
	}
	return atomicfile.Write(path, data, 0o600)
}
