package daemon

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strconv"
	"strings"

	"github.com/zm2231/agenthail/internal/apitime"
	"github.com/zm2231/agenthail/internal/httpdrain"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/sse"
	"github.com/zm2231/agenthail/internal/surface"
)

type sessionStreamEnvelope struct {
	Stream    string          `json:"stream"`
	SessionID string          `json:"sessionId"`
	Seq       uint64          `json:"seq"`
	Type      string          `json:"type"`
	Data      json.RawMessage `json:"data"`
	// Item is the row as a session page reads it, so a client applying the
	// stream shows what a reload would. Rows a page leaves out carry none.
	Item *surface.TimelineItem `json:"item,omitempty"`
}

func (d *Daemon) apiSessionStreamHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET for this endpoint.")
		return
	}
	_, ok := w.(http.Flusher)
	if !ok {
		writeAPIError(w, http.StatusInternalServerError, "stream_unavailable", "Streaming is unavailable.")
		return
	}
	sessionID := strings.TrimSpace(r.URL.Query().Get("id"))
	session, err := d.Registry.Session(sessionID)
	if err != nil {
		writeAPIError(w, http.StatusNotFound, "session_not_found", "The requested session was not found.")
		return
	}
	adapter, adapterErr := d.adapters().For(session)
	if adapterErr != nil {
		writeAPIError(w, http.StatusConflict, "stream_unsupported", "This session does not expose a live stream.")
		return
	}
	if !surface.EffectiveCapabilities(adapter, session).Stream {
		writeAPIError(w, http.StatusConflict, "stream_unsupported", "This session does not expose a live stream.")
		return
	}
	resultLimit, ok := requestedResultLimit(w, r)
	if !ok {
		return
	}
	after, err := sse.Cursor(r)
	if err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_cursor", "The session stream cursor is invalid.")
		return
	}
	subscription, err := d.sources.subscribeContext(r.Context(), session, adapter)
	if err != nil {
		writeAPIError(w, http.StatusServiceUnavailable, "stream_unavailable", "The session source could not start.")
		return
	}
	defer subscription.Cancel()
	window, err := d.Registry.SessionJournalAfter(sessionID, after, sessionJournalRetentionCount)
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "stream_unavailable", "The session journal could not be read.")
		return
	}
	if window.Gap {
		writeDashboardJSON(w, http.StatusConflict, map[string]any{"error": map[string]any{"code": "stream_gap", "message": "The session stream cursor is no longer retained."}, "earliestSeq": window.EarliestSeq, "latestSeq": window.LatestSeq})
		return
	}
	d.writeSessionStream(w, r, sessionID, after, resultLimit, window, subscription.Wake)
}

func (d *Daemon) writeSessionStream(w http.ResponseWriter, r *http.Request, sessionID string, after uint64, resultLimit int, window registry.SessionJournalWindow, wake <-chan struct{}) {
	httpdrain.Stream(r.Context())
	sse.Open(w)
	stream := newSessionStreamWriter(w, sessionID, d.journalItemReader(sessionID), func(ref string, head, from int) (registry.SessionJournalBodyView, bool, error) {
		return d.Registry.SessionJournalBodyView(sessionID, ref, head, from)
	})
	stream.resultLimit = resultLimit
	watermark := window.LatestSeq
	if watermark < after {
		watermark = after
	}
	for _, entry := range window.Entries {
		if !d.apiEventStreamAuthorized(r) {
			return
		}
		if err := stream.write(entry); err != nil {
			return
		}
		if entry.Seq > watermark {
			watermark = entry.Seq
		}
	}
	follow := func() bool {
		more, _ := readSessionJournalAfter(d.Registry, sessionID, &watermark, func(entry registry.SessionJournalEntry) bool {
			return d.apiEventStreamAuthorized(r) && stream.write(entry) == nil
		})
		return sse.Flush(w) == nil && more
	}
	if !follow() {
		return
	}
	// A client reading the replay holds every retained row once it sees this.
	if _, err := fmt.Fprint(w, ": live\n\n"); err != nil || sse.Flush(w) != nil {
		return
	}
	sse.Follow(r.Context(), w, wake, func(_ struct{}, open bool) bool {
		return follow() && open
	}, func() bool { return d.apiEventStreamAuthorized(r) })
}

const bodyRewrittenCode = "body_rewritten"

func (d *Daemon) sessionStreamBodyHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET for this endpoint.")
		return
	}
	id, ref := strings.TrimSpace(r.URL.Query().Get("id")), strings.TrimSpace(r.URL.Query().Get("ref"))
	start, err := strconv.Atoi(r.URL.Query().Get("start"))
	if err != nil || start < 0 {
		writeAPIError(w, http.StatusBadRequest, "invalid_range", "The body range is invalid.")
		return
	}
	end := start + sessionBodyRangeBytes
	if value := strings.TrimSpace(r.URL.Query().Get("end")); value != "" {
		end, err = strconv.Atoi(value)
		if err != nil || end < start || end-start > sessionBodyRangeBytes {
			writeAPIError(w, http.StatusBadRequest, "invalid_range", "The body range is invalid.")
			return
		}
	}
	var expected *uint64
	if value := strings.TrimSpace(r.URL.Query().Get("version")); value != "" {
		version, err := strconv.ParseUint(value, 10, 64)
		if err != nil {
			writeAPIError(w, http.StatusBadRequest, "invalid_version", "The body version is invalid.")
			return
		}
		expected = &version
	}
	part, err := d.sessionBodyRange(r.Context(), id, ref, start, end, expected)
	if errors.Is(err, sql.ErrNoRows) {
		writeAPIError(w, http.StatusNotFound, "body_unavailable", "The retained body is unavailable.")
		return
	}
	if errors.Is(err, registry.ErrSessionJournalBodyRewritten) {
		writeAPIErrorWith(w, http.StatusConflict, bodyRewrittenCode, "The body was rewritten since that version; read it again from the start.", map[string]any{"version": part.Version, "total": part.Total})
		return
	}
	if errors.Is(err, errResultBodyUnreadable) {
		writeAPIError(w, http.StatusServiceUnavailable, "body_unreadable", "The session's history could not be read; try again.")
		return
	}
	if err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_range", "The body range is invalid.")
		return
	}
	body := part.Body
	writeDashboardJSON(w, http.StatusOK, map[string]any{"sessionId": id, "bodyRef": ref, "version": part.Version, "start": start, "end": start + len(body), "total": part.Total, "body": string(body), "truncated": start+len(body) < part.Total})
}

func writeSessionStreamEntry(w http.ResponseWriter, sessionID string, entry registry.SessionJournalEntry, toItem func(sessionJournalPayload) surface.TimelineItem) error {
	payload := entry.Payload
	var row sessionJournalPayload
	if err := json.Unmarshal(payload, &row); err != nil {
		return fmt.Errorf("invalid session journal payload")
	}
	envelope := sessionStreamEnvelope{Stream: "session", SessionID: sessionID, Seq: entry.Seq, Type: "item", Data: payload}
	if journalRowIsItem(row) {
		item := toItem(row)
		envelope.Item = &item
	}
	return writeSessionStreamEnvelope(w, envelope)
}

func writeSessionStreamEnvelope(w io.Writer, envelope sessionStreamEnvelope) error {
	encoded, err := apitime.Marshal(envelope)
	if err != nil {
		return err
	}
	_, err = fmt.Fprintf(w, "id: %d\nevent: item\ndata: %s\n\n", envelope.Seq, encoded)
	return err
}
