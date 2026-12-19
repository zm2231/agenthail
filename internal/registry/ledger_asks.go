package registry

import (
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
	"time"
)

const (
	AskOriginLedger   = "ledger"
	LedgerRecommended = "recommended"
	LedgerDefault     = "default"
)

type LedgerQuestion struct {
	ID             string
	OwnerSessionID string
	Text           string
	Recommendation string
	DefaultAnswer  string
	Deadline       time.Time
	Answered       bool
	Defaulted      bool
	WorkItem       string
	Decision       bool
	Revision       int
}

func LedgerQuestionRef(projectKey string, q LedgerQuestion) string {
	if q.Decision {
		return LedgerAskRef(projectKey, fmt.Sprintf("%s@%d", q.ID, q.Revision))
	}
	return LedgerAskRef(projectKey, q.ID)
}

func SplitDecisionRef(id string) (questionID string, revision int) {
	questionID, rev, found := strings.Cut(id, "@")
	if !found {
		return id, 0
	}
	n, err := strconv.Atoi(rev)
	if err != nil || n <= 0 {
		return id, 0
	}
	return questionID, n
}

func LedgerAskRef(projectKey, questionID string) string {
	return "ledger:" + projectKey + ":" + questionID
}

func ParseLedgerAskRef(ref string) (projectKey, questionID string, ok bool) {
	rest, found := strings.CutPrefix(ref, "ledger:")
	at := strings.LastIndex(rest, ":")
	if !found || at <= 0 || at == len(rest)-1 {
		return "", "", false
	}
	return rest[:at], rest[at+1:], true
}

func ledgerOption(id, text string) AskOption {
	option := AskOption{ID: id, Label: clip(text, MaxAskLabel)}
	if option.Label != text {
		option.Does = clip(text, MaxAskDoes)
	}
	return option
}

func ledgerAskQuestion(q LedgerQuestion) AskQuestion {
	question := AskQuestion{Question: clip(q.Text, MaxAskQuestion), Options: []AskOption{ledgerOption(LedgerRecommended, q.Recommendation)}, Recommended: LedgerRecommended}
	if q.DefaultAnswer != "" && !strings.EqualFold(q.DefaultAnswer, q.Recommendation) {
		question.Options = append(question.Options, ledgerOption(LedgerDefault, q.DefaultAnswer))
	}
	return question
}

func (r *Registry) SyncLedgerAsks(projectKey string, questions []LedgerQuestion, now time.Time) ([]Ask, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	ctx := context.Background()
	prefix := LedgerAskRef(projectKey, "")
	open, err := queryAsks(ctx, tx, `WHERE origin=? AND state=? AND substr(ref,1,?)=?`, AskOriginLedger, AskOpen, len(prefix), prefix)
	if err != nil {
		return nil, err
	}
	openByRef := make(map[string]Ask, len(open))
	for _, ask := range open {
		openByRef[ask.Ref] = ask
	}
	dismissed, err := dismissedLedgerRefs(tx, prefix)
	if err != nil {
		return nil, err
	}
	at := time.UnixMilli(now.UnixMilli()).UTC()
	var closed []Ask
	for _, q := range questions {
		ref := LedgerQuestionRef(projectKey, q)
		ask, asked := openByRef[ref]
		state := ""
		switch {
		case !asked && q.Decision:
		case !asked && !q.Answered && !q.Defaulted && !dismissed[ref]:
			if err := raiseLedgerAsk(tx, projectKey, ref, q, at); err != nil {
				return nil, err
			}
		case asked && q.Defaulted:
			state = AskExpired
		case asked && q.Answered:
			state = AskWithdrawn
		}
		if state == "" {
			continue
		}
		if _, err := tx.Exec(`UPDATE asks SET state=?,answered_at_ms=? WHERE id=? AND state=?`, state, at.UnixMilli(), ask.ID, AskOpen); err != nil {
			return nil, err
		}
		ask.State, ask.AnsweredAt = state, at
		closed = append(closed, ask)
	}
	listed := make(map[string]bool, len(questions))
	for _, q := range questions {
		listed[LedgerQuestionRef(projectKey, q)] = true
	}
	for ref, ask := range openByRef {
		if listed[ref] {
			continue
		}
		if _, err := tx.Exec(`UPDATE asks SET state=?,answered_at_ms=? WHERE id=? AND state=?`, AskWithdrawn, at.UnixMilli(), ask.ID, AskOpen); err != nil {
			return nil, err
		}
		ask.State, ask.AnsweredAt = AskWithdrawn, at
		closed = append(closed, ask)
	}
	return closed, tx.Commit()
}

func dismissedLedgerRefs(tx *sql.Tx, prefix string) (map[string]bool, error) {
	rows, err := tx.Query(`SELECT ref FROM asks WHERE origin=? AND state=? AND answered_via=? AND substr(ref,1,?)=?`, AskOriginLedger, AskWithdrawn, AskDismissed, len(prefix), prefix)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	dismissed := map[string]bool{}
	for rows.Next() {
		var ref string
		if err := rows.Scan(&ref); err != nil {
			return nil, err
		}
		dismissed[ref] = true
	}
	return dismissed, rows.Err()
}

func raiseLedgerAsk(tx *sql.Tx, projectKey, ref string, q LedgerQuestion, at time.Time) error {
	var local bool
	if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND host_id='')`, q.OwnerSessionID).Scan(&local); err != nil || !local {
		return err
	}
	id, err := newAskID()
	if err != nil {
		return err
	}
	questions, err := json.Marshal([]AskQuestion{ledgerAskQuestion(q)})
	if err != nil {
		return err
	}
	route, err := json.Marshal([]AskHop{{To: AskToPerson, At: at, Why: AskRaised}})
	if err != nil {
		return err
	}
	ledgerKey := ""
	if q.WorkItem != "" {
		ledgerKey = projectKey
	}
	_, err = tx.Exec(`INSERT OR IGNORE INTO asks(id,session_id,origin,title,questions_json,routed_to,routed_at_ms,route_json,state,created_at_ms,ref,deadline_ms,work_item,ledger_key) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)`,
		id, q.OwnerSessionID, AskOriginLedger, clip(q.ID+": "+q.Text, MaxAskTitle), string(questions), AskToPerson, at.UnixMilli(), string(route), AskOpen, at.UnixMilli(), ref, q.Deadline.UnixMilli(), q.WorkItem, ledgerKey)
	return err
}

func (r *Registry) UntoldLedgerAsks() ([]Ask, error) {
	return queryAsks(context.Background(), r.read, `WHERE origin=? AND state=? AND announced_at_ms=0 ORDER BY created_at_ms, id`, AskOriginLedger, AskOpen)
}

func (r *Registry) AskRefExists(ref string) (bool, error) {
	var found bool
	err := r.read.QueryRow(`SELECT EXISTS(SELECT 1 FROM asks WHERE ref=?)`, ref).Scan(&found)
	return found, err
}
