package daemon

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"maps"
	"slices"
	"time"
)

// Everything in a respond request but these can carry an answer. A receipt is
// written before the request is read, so no answer is known to be ordinary yet.
var respondReceiptFields = []string{
	"action", "author", "host", "pid", "pidStartedAt", "personName", "projectId", "requestId",
	"scopeControl", "scopeCrossSend", "scopeCrossSteer", "scopeOverseen", "scopeProjectId", "scopeRank",
	"sentAt", "sessionId", "sourceProjectId", "sourceSessionId", "waitSnooze",
}

var answerReceiptFields = []string{"askPerson", "clientRequestId", "minutes", "requestId", "sessionId", "until"}

// A hash of a short answer can be guessed back to it, so only stored, which
// covers no answer, is ever written; full stays in memory.
type requestHashes struct {
	stored, full string
}

func hashRequest(prefix string, canonical []byte) string {
	sum := sha256.Sum256(append([]byte(prefix), canonical...))
	return hex.EncodeToString(sum[:])
}

func actionRequestHashes(canonical []byte) requestHashes {
	full := hashRequest("", canonical)
	if !isRespond(canonical) {
		return requestHashes{stored: full, full: full}
	}
	return requestHashes{stored: hashRequest("", withoutAnswer(canonical, respondReceiptFields)), full: full}
}

func mcpRequestHashes(tool string, canonical []byte) requestHashes {
	prefix := tool + "\n"
	full := hashRequest(prefix, canonical)
	if tool != "agenthail_answer" {
		return requestHashes{stored: full, full: full}
	}
	return requestHashes{stored: hashRequest(prefix, withoutAnswer(canonical, answerReceiptFields)), full: full}
}

func isRespond(body []byte) bool {
	var request struct{ Action string }
	return json.Unmarshal(body, &request) == nil && request.Action == "respond"
}

func withoutAnswer(body []byte, keep []string) []byte {
	var fields map[string]json.RawMessage
	_ = json.Unmarshal(body, &fields)
	withheld := []string{}
	for name := range fields {
		if !slices.Contains(keep, name) {
			withheld = append(withheld, name)
			delete(fields, name)
		}
	}
	if len(withheld) == 0 {
		return body
	}
	slices.Sort(withheld)
	fields["withheld"], _ = json.Marshal(withheld)
	kept, _ := json.Marshal(fields)
	return kept
}

func (f actionForward) memo() actionForward {
	if isRespond(f.Body) {
		f.Body = withoutAnswer(f.Body, respondReceiptFields)
	}
	return f
}

// The host matches a resend by the bytes it hashed, so this encodes as the forward did.
func (f actionForward) restored(resent []byte) actionForward {
	if !isRespond(f.Body) {
		return f
	}
	var sent, request map[string]any
	if json.Unmarshal(f.Body, &sent) != nil || json.Unmarshal(resent, &request) != nil {
		return f
	}
	delete(sent, "withheld")
	maps.DeleteFunc(request, func(name string, _ any) bool { return slices.Contains(respondReceiptFields, name) })
	maps.Copy(sent, request)
	f.Body, _ = json.Marshal(sent)
	return f
}

type seenRequest struct {
	hash string
	at   time.Time
}

func (a *actionRuns) remember(id string, hashes requestHashes, now time.Time) {
	if hashes.stored == hashes.full {
		return
	}
	maps.DeleteFunc(a.seen, func(_ string, seen seenRequest) bool { return now.Sub(seen.at) > actionReceiptRetention })
	if a.seen == nil {
		a.seen = map[string]seenRequest{}
	}
	a.seen[id] = seenRequest{hash: hashes.full, at: now}
}

// A receipt written before answers were left out holds the full hash.
func (a *actionRuns) receiptHash(id string, hashes requestHashes, receiptHash string) (string, bool) {
	if receiptHash == hashes.full {
		return hashes.full, true
	}
	seen, known := a.seen[id]
	return hashes.stored, receiptHash == hashes.stored && (!known || seen.hash == hashes.full)
}
