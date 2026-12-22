package registry

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"unicode/utf8"
)

// SessionJournalToolResultRange reads a range of the text a tool result's row
// holds now, by the row's provider key: from its retained body when it has
// one, else from the row. The row, the version and the bytes come from one
// read. A key without a tool result row is sql.ErrNoRows.
func (r *Registry) SessionJournalToolResultRange(sessionID, providerKey string, start, end int, expected *uint64) (SessionJournalBodyPart, error) {
	readTx, err := r.read.BeginTx(context.Background(), &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return SessionJournalBodyPart{}, err
	}
	defer readTx.Rollback()
	tx := journalTx{Tx: readTx, prepared: r.journalRead}
	entry, found, err := sessionJournalByProviderKey(tx, sessionID, providerKey)
	if err != nil {
		return SessionJournalBodyPart{}, err
	}
	if !found || entry.Kind != "toolResult" {
		return SessionJournalBodyPart{}, sql.ErrNoRows
	}
	var row struct {
		Op   string `json:"op"`
		Body string `json:"body"`
	}
	if err := json.Unmarshal(entry.Payload, &row); err != nil {
		return SessionJournalBodyPart{}, fmt.Errorf("decode journal item: %w", err)
	}
	if row.Op == "remove" {
		return SessionJournalBodyPart{}, sql.ErrNoRows
	}
	if entry.BodyRef != "" {
		return sessionJournalBodyRange(tx, sessionID, entry.BodyRef, start, end, expected)
	}
	return BodyTextRange(row.Body, start, end, expected)
}

// BodyTextRange is a range of a body held whole, under the rules of
// SessionJournalBodyRange. Its version is taken from the text, so the same
// text has the same version wherever it was read.
func BodyTextRange(text string, start, end int, expected *uint64) (SessionJournalBodyPart, error) {
	part := SessionJournalBodyPart{Total: len(text), Version: textVersion(text)}
	if expected != nil && *expected != part.Version {
		return part, ErrSessionJournalBodyRewritten
	}
	if start < 0 || end < start || start > len(text) {
		return SessionJournalBodyPart{}, fmt.Errorf("session journal body range is outside the body")
	}
	if start < len(text) && !utf8.RuneStart(text[start]) {
		return SessionJournalBodyPart{}, fmt.Errorf("session journal body range starts inside a UTF-8 code point")
	}
	end = min(end, len(text))
	for end > start && end < len(text) && !utf8.RuneStart(text[end]) {
		end--
	}
	part.Body = []byte(text[start:end])
	return part, nil
}

// textVersion keeps 53 bits of a digest, which every JSON reader holds exactly.
func textVersion(text string) uint64 {
	digest := sha256.Sum256([]byte(text))
	return binary.BigEndian.Uint64(digest[:8]) >> 11
}
