package daemon

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"strconv"
	"strings"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	journalResultRefPrefix = "row."
	historyResultRefPrefix = "past."
)

var errResultBodyUnreadable = errors.New("the session's history could not be read")

func requestedResultLimit(w http.ResponseWriter, r *http.Request) (int, bool) {
	raw := r.URL.Query().Get("resultLimit")
	if raw == "" {
		return 0, true
	}
	limit, err := strconv.Atoi(raw)
	if err != nil || limit < 1 {
		writeAPIError(w, http.StatusBadRequest, "invalid_result_limit", "Use a resultLimit of at least 1 byte.")
		return 0, false
	}
	return limit, true
}

func journalResultRef(kind, providerKey string) string {
	if kind != "toolResult" || providerKey == "" {
		return ""
	}
	return journalResultRefPrefix + escapeRefPart(providerKey)
}

func historyResultRef(kind, itemID string, before int64) string {
	if kind != "toolResult" || itemID == "" || before <= 0 {
		return ""
	}
	return historyResultRefPrefix + strconv.FormatInt(before, 10) + "." + escapeRefPart(itemID)
}

// escapeRefPart leaves no "+", which some clients put in a query unescaped.
func escapeRefPart(value string) string {
	return strings.ReplaceAll(url.QueryEscape(value), "+", "%20")
}

// cutToolResult leaves a result whose full text was never kept as it is: no
// ref could read the rest of it.
func cutToolResult(item *surface.TimelineItem, ref string, limit int) bool {
	if limit <= 0 || item.Kind != "toolResult" || len(item.Text) <= limit {
		return false
	}
	if item.BodyRef == "" {
		if item.Truncated || ref == "" {
			return false
		}
		item.BodyRef = ref
	}
	item.Text, item.Truncated = surface.TextPrefix(item.Text, limit), true
	return true
}

func cutToolResults(read *surface.SessionReadResult, limit int) {
	for index := range read.ResultRefs {
		cutToolResult(&read.Items[index], read.ResultRefs[index], limit)
	}
}

func (d *Daemon) sessionBodyRange(ctx context.Context, sessionID, ref string, start, end int, expected *uint64) (registry.SessionJournalBodyPart, error) {
	if escaped, ok := strings.CutPrefix(ref, journalResultRefPrefix); ok {
		providerKey, err := url.QueryUnescape(escaped)
		if err != nil || providerKey == "" {
			return registry.SessionJournalBodyPart{}, sql.ErrNoRows
		}
		return d.Registry.SessionJournalToolResultRange(sessionID, providerKey, start, end, expected)
	}
	if rest, ok := strings.CutPrefix(ref, historyResultRefPrefix); ok {
		text, err := d.historyResultText(ctx, sessionID, rest)
		if err != nil {
			return registry.SessionJournalBodyPart{}, err
		}
		return registry.BodyTextRange(text, start, end, expected)
	}
	return d.Registry.SessionJournalBodyRange(sessionID, ref, start, end, expected)
}

func (d *Daemon) historyResultText(ctx context.Context, sessionID, ref string) (string, error) {
	cursor, escaped, _ := strings.Cut(ref, ".")
	before, err := strconv.ParseInt(cursor, 10, 64)
	itemID, escapeErr := url.QueryUnescape(escaped)
	if err != nil || escapeErr != nil || before <= 0 || itemID == "" {
		return "", sql.ErrNoRows
	}
	session, err := d.Registry.Session(sessionID)
	if err != nil {
		return "", sql.ErrNoRows
	}
	adapter, err := d.adapters().For(session)
	if err != nil {
		return "", sql.ErrNoRows
	}
	ctx, cancel := context.WithTimeout(ctx, surfaceOperationTimeout)
	defer cancel()
	read, err := d.sources.readHistory(ctx, session, adapter, before, providerHistoryPageExchanges)
	if errors.Is(err, surface.ErrTranscriptCursor) {
		return "", sql.ErrNoRows
	}
	if err != nil {
		return "", fmt.Errorf("%w: %w", errResultBodyUnreadable, err)
	}
	for _, item := range read.Items {
		if item.ID == itemID && item.Kind == "toolResult" {
			return item.Text, nil
		}
	}
	return "", sql.ErrNoRows
}
