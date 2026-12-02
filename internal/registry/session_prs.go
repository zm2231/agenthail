package registry

import (
	"context"
	"database/sql"
	"encoding/json"
	"time"
)

// PRReadFailureLimit is how many reads running GitHub may leave a watched pull
// request out of before its row shows the problem.
const PRReadFailureLimit = 3

const (
	PRSourceAgent   = "agent"
	PRSourceCreated = "created"
	PRSourceBranch  = "branch"
	PRSourcePerson  = "person"
)

// Where a linked pull request's work item came from.
const (
	PRItemNamed          = "named"
	PRItemOnlyInProgress = "only-in-progress"
)

type SessionPR struct {
	SessionID  string
	Repo       string
	Number     int
	URL        string
	Source     string
	Watch      bool
	Title      string
	State      string
	HeadSHA    string
	Mergeable  string
	Review     string
	Checks     string
	LastReadAt time.Time
	// ReadChangedAt is when a read last changed what a session row shows of
	// the pull request, or its first read; zero from a watch turned back on
	// until the next read.
	ReadChangedAt time.Time
	LinkedAt      time.Time
	// ItemLedger and ItemID are the one work item the pull request is for:
	// the ledger it is on and its id there, since two ledgers can each have an
	// item with the same id. Both are empty when none was named and the
	// session had no single item in progress.
	ItemLedger string
	ItemID     string
	ItemFrom   string

	FailedChecks   []string
	PassedHead     string
	ConflictHead   string
	RemarksThrough time.Time
	RemarkIDs      []string
	Wakes          int
	CommentWakes   int
	ReadFailures   int
}

func (r *Registry) WatchedPRs() ([]SessionPR, error) {
	return r.sessionPRs(`WHERE watch=1 AND unlinked=0`)
}

func (r *Registry) UnwatchedOpenPRs() ([]SessionPR, error) {
	return r.sessionPRs(`WHERE watch=0 AND unlinked=0 AND state='open'`)
}

// SetPRSeen records what a read shows of an unwatched pull request, only while the row is still what was read; a new head clears the failures reported for the old one.
func (r *Registry) SetPRSeen(read, seen SessionPR, at time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE session_prs SET title=?1,state=?2,head_sha=?3,mergeable=?4,review=?5,checks=?6,
	failed_checks=CASE WHEN head_sha IS NOT ?3 THEN '' ELSE failed_checks END,read_failures=0,last_read_at_ms=?7,
	read_changed_at_ms=CASE WHEN read_changed_at_ms=0 OR title IS NOT ?1 OR state IS NOT ?2 OR head_sha IS NOT ?3 OR mergeable IS NOT ?4 OR review IS NOT ?5 OR checks IS NOT ?6 THEN ?7 ELSE read_changed_at_ms END
WHERE session_id=?8 AND repo=?9 AND number=?10 AND unlinked=0 AND watch=0 AND state='open' AND wakes=?11 AND title IS ?12 AND head_sha IS ?13 AND mergeable IS ?14 AND review IS ?15 AND checks IS ?16`,
		seen.Title, seen.State, seen.HeadSHA, seen.Mergeable, seen.Review, seen.Checks, at.UnixMilli(),
		read.SessionID, read.Repo, read.Number, read.Wakes, read.Title, read.HeadSHA, read.Mergeable, read.Review, read.Checks)
	if err != nil {
		return false, err
	}
	changed, err := result.RowsAffected()
	return changed == 1, err
}

// RecordPRRead is false when the row changed since the read saw readWakes:
// re-watch and re-link bump wakes too. That read must not wake anyone.
func (r *Registry) RecordPRRead(pr SessionPR, readWakes int, at time.Time) (bool, error) {
	failed, err := jsonList(pr.FailedChecks)
	if err != nil {
		return false, err
	}
	remarks, err := jsonList(pr.RemarkIDs)
	if err != nil {
		return false, err
	}
	result, err := r.db.Exec(`UPDATE session_prs SET title=?1,state=?2,head_sha=?3,mergeable=?4,review=?5,checks=?6,failed_checks=?7,passed_head=?8,conflict_head=?9,remarks_through_ms=?10,remark_ids=?11,wakes=?12,comment_wakes=?13,read_failures=0,last_read_at_ms=?14,watch=?15,
	read_changed_at_ms=CASE WHEN read_changed_at_ms=0 OR title IS NOT ?1 OR state IS NOT ?2 OR head_sha IS NOT ?3 OR mergeable IS NOT ?4 OR review IS NOT ?5 OR checks IS NOT ?6 OR watch IS NOT ?15 OR read_failures>=?20 THEN ?14 ELSE read_changed_at_ms END
WHERE session_id=?16 AND repo=?17 AND number=?18 AND unlinked=0 AND watch=1 AND wakes=?19`,
		pr.Title, pr.State, pr.HeadSHA, pr.Mergeable, pr.Review, pr.Checks, failed, pr.PassedHead, pr.ConflictHead, unixMilli(pr.RemarksThrough), remarks, pr.Wakes, pr.CommentWakes, at.UnixMilli(), pr.Watch,
		pr.SessionID, pr.Repo, pr.Number, readWakes, PRReadFailureLimit)
	if err != nil {
		return false, err
	}
	recorded, err := result.RowsAffected()
	return recorded == 1, err
}

func (r *Registry) RecordPRReadFailure(sessionID, repo string, number, readWakes int) (bool, error) {
	result, err := r.db.Exec(`UPDATE session_prs SET read_failures=read_failures+1 WHERE session_id=? AND repo=? AND number=? AND unlinked=0 AND watch=1 AND wakes=?`, sessionID, repo, number, readWakes)
	if err != nil {
		return false, err
	}
	recorded, err := result.RowsAffected()
	return recorded == 1, err
}

func jsonList(values []string) (string, error) {
	if len(values) == 0 {
		return "", nil
	}
	encoded, err := json.Marshal(values)
	return string(encoded), err
}

// LinkPR records a pull request for a session. An explicit link restores one
// that was unlinked; a found one (created or branch) never does, so the
// person's unlink holds. False when the session already had it linked.
// A restored link keeps its item unless the new link names one.
func (r *Registry) LinkPR(link SessionPR, explicit bool, at time.Time) (bool, error) {
	result, err := r.db.Exec(`INSERT INTO session_prs(session_id,repo,number,url,source,title,state,head_sha,linked_at_ms,item_ledger,item_id,item_from) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)
ON CONFLICT(session_id,repo,number) DO UPDATE SET unlinked=0,watch=1,wakes=wakes+1,comment_wakes=0,read_changed_at_ms=0,source=excluded.source,url=excluded.url,linked_at_ms=excluded.linked_at_ms,
	item_from=CASE WHEN excluded.item_id<>'' THEN excluded.item_from ELSE item_from END,
	item_ledger=CASE WHEN excluded.item_id<>'' THEN excluded.item_ledger ELSE item_ledger END,
	item_id=CASE WHEN excluded.item_id<>'' THEN excluded.item_id ELSE item_id END,
	title=CASE WHEN excluded.title<>'' THEN excluded.title ELSE title END,
	state=CASE WHEN excluded.state<>'' THEN excluded.state ELSE state END,
	head_sha=CASE WHEN excluded.head_sha<>'' THEN excluded.head_sha ELSE head_sha END
WHERE unlinked=1 AND ?`,
		link.SessionID, link.Repo, link.Number, link.URL, link.Source, link.Title, link.State, link.HeadSHA, at.UnixMilli(), link.ItemLedger, link.ItemID, link.ItemFrom, explicit)
	if err != nil {
		return false, err
	}
	linked, err := result.RowsAffected()
	return linked == 1, err
}

// SetPRItem names the work item a linked pull request is for, on the ledger
// keyed ledgerKey. False when the pull request is not linked or already names
// that item by name. It moves wakes, so a read begun for the old item is
// dropped and never logs to it.
func (r *Registry) SetPRItem(sessionID, repo string, number int, ledgerKey, itemID string) (bool, error) {
	result, err := r.db.Exec(`UPDATE session_prs SET item_ledger=?1,item_id=?2,item_from=?3,wakes=wakes+1 WHERE session_id=?4 AND repo=?5 AND number=?6 AND unlinked=0 AND (item_ledger<>?1 OR item_id<>?2 OR item_from<>?3)`,
		ledgerKey, itemID, PRItemNamed, sessionID, repo, number)
	if err != nil {
		return false, err
	}
	changed, err := result.RowsAffected()
	return changed == 1, err
}

// UnlinkPR hides a session's pull request and stops watching it; the row
// stays so finding the same pull request again does not bring it back.
func (r *Registry) UnlinkPR(sessionID, repo string, number int) (bool, error) {
	result, err := r.db.Exec(`UPDATE session_prs SET unlinked=1,watch=0 WHERE session_id=? AND repo=? AND number=? AND unlinked=0`, sessionID, repo, number)
	if err != nil {
		return false, err
	}
	changed, err := result.RowsAffected()
	return changed == 1, err
}

func (r *Registry) SetPRWatch(sessionID, repo string, number int, watch bool) (bool, error) {
	result, err := r.db.Exec(`UPDATE session_prs SET watch=?1,wakes=wakes+(?1 AND NOT watch),comment_wakes=CASE WHEN ?1 AND NOT watch THEN 0 ELSE comment_wakes END,
	read_changed_at_ms=CASE WHEN ?1 AND NOT watch THEN 0 ELSE read_changed_at_ms END
WHERE session_id=?2 AND repo=?3 AND number=?4 AND unlinked=0`, watch, sessionID, repo, number)
	if err != nil {
		return false, err
	}
	changed, err := result.RowsAffected()
	return changed == 1, err
}

func (r *Registry) SessionPR(sessionID, repo string, number int) (SessionPR, bool, error) {
	prs, err := r.sessionPRs(`WHERE session_id=? AND repo=? AND number=? AND unlinked=0`, sessionID, repo, number)
	if err != nil || len(prs) == 0 {
		return SessionPR{}, false, err
	}
	return prs[0], true, nil
}

func (r *Registry) PRsForSession(sessionID string) ([]SessionPR, error) {
	return r.sessionPRs(`WHERE session_id=? AND unlinked=0`, sessionID)
}

// SessionPRs is every linked pull request, by session.
func (r *Registry) SessionPRs() (map[string][]SessionPR, error) {
	prs, err := r.sessionPRs(`WHERE unlinked=0`)
	if err != nil {
		return nil, err
	}
	out := map[string][]SessionPR{}
	for _, pr := range prs {
		out[pr.SessionID] = append(out[pr.SessionID], pr)
	}
	return out, nil
}

// SessionHasPRIn counts unlinked pull requests too, so a branch whose pull
// request the person unlinked is not searched again.
func (r *Registry) SessionHasPRIn(sessionID, repo string) (bool, error) {
	var count int
	err := r.read.QueryRow(`SELECT COUNT(*) FROM session_prs WHERE session_id=? AND repo=?`, sessionID, repo).Scan(&count)
	return count > 0, err
}

// presentationPRColumns are the session_prs columns a session row shows or
// orders by; changing one moves the presentation version.
const presentationPRColumns = "session_id,repo,number,url,source,unlinked,watch,title,state,head_sha,mergeable,review,checks,read_failures,read_changed_at_ms,linked_at_ms,item_ledger,item_id,item_from"

func presentationPRs(ctx context.Context, tx *sql.Tx) (map[string][]SessionPR, error) {
	rows, err := tx.QueryContext(ctx, `SELECT session_id,repo,number,url,source,watch,title,state,head_sha,mergeable,review,checks,CASE WHEN read_failures>=? THEN read_failures ELSE 0 END,item_ledger,item_id,item_from,read_changed_at_ms FROM session_prs WHERE unlinked=0 ORDER BY linked_at_ms,repo,number`, PRReadFailureLimit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string][]SessionPR{}
	for rows.Next() {
		var pr SessionPR
		var changed int64
		if err := rows.Scan(&pr.SessionID, &pr.Repo, &pr.Number, &pr.URL, &pr.Source, &pr.Watch, &pr.Title, &pr.State, &pr.HeadSHA, &pr.Mergeable, &pr.Review, &pr.Checks, &pr.ReadFailures, &pr.ItemLedger, &pr.ItemID, &pr.ItemFrom, &changed); err != nil {
			return nil, err
		}
		pr.ReadChangedAt = unixMilliOrZero(changed)
		out[pr.SessionID] = append(out[pr.SessionID], pr)
	}
	return out, rows.Err()
}

func (r *Registry) sessionPRs(where string, args ...any) ([]SessionPR, error) {
	return querySessionPRs(r.read, where, args...)
}

func querySessionPRs(q rowQuerier, where string, args ...any) ([]SessionPR, error) {
	rows, err := q.Query(`SELECT session_id,repo,number,url,source,watch,title,state,head_sha,mergeable,review,checks,last_read_at_ms,read_changed_at_ms,linked_at_ms,
	failed_checks,passed_head,conflict_head,remarks_through_ms,remark_ids,wakes,comment_wakes,read_failures,item_ledger,item_id,item_from FROM session_prs `+where+` ORDER BY linked_at_ms,repo,number`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []SessionPR
	for rows.Next() {
		var pr SessionPR
		var read, changed, linked, through int64
		var failed, remarks string
		if err := rows.Scan(&pr.SessionID, &pr.Repo, &pr.Number, &pr.URL, &pr.Source, &pr.Watch, &pr.Title, &pr.State, &pr.HeadSHA, &pr.Mergeable, &pr.Review, &pr.Checks, &read, &changed, &linked,
			&failed, &pr.PassedHead, &pr.ConflictHead, &through, &remarks, &pr.Wakes, &pr.CommentWakes, &pr.ReadFailures, &pr.ItemLedger, &pr.ItemID, &pr.ItemFrom); err != nil {
			return nil, err
		}
		for raw, list := range map[string]*[]string{failed: &pr.FailedChecks, remarks: &pr.RemarkIDs} {
			if raw != "" {
				if err := json.Unmarshal([]byte(raw), list); err != nil {
					return nil, err
				}
			}
		}
		if through > 0 {
			pr.RemarksThrough = time.UnixMilli(through).UTC()
		}
		pr.LastReadAt, pr.ReadChangedAt = unixMilliOrZero(read), unixMilliOrZero(changed)
		pr.LinkedAt = time.UnixMilli(linked).UTC()
		out = append(out, pr)
	}
	return out, rows.Err()
}

// UnkeyedPRItems are the linked pull requests recorded with a work item id but
// not the ledger it is on, by a build that kept only the id. Every link since
// records both, so once KeyPRItem has taken each of these there are none.
func (r *Registry) UnkeyedPRItems() ([]SessionPR, error) {
	return r.sessionPRs(`WHERE unlinked=0 AND item_id<>'' AND item_ledger=''`)
}

// KeyPRItem records the ledger an unkeyed pull request's item is on, or, with
// ledgerKey empty, unties the pull request from its item.
func (r *Registry) KeyPRItem(sessionID, repo string, number int, ledgerKey string) error {
	_, err := r.db.Exec(`UPDATE session_prs SET item_ledger=?1,item_id=CASE WHEN ?1='' THEN '' ELSE item_id END,item_from=CASE WHEN ?1='' THEN '' ELSE item_from END,wakes=wakes+1
WHERE session_id=?2 AND repo=?3 AND number=?4 AND item_id<>'' AND item_ledger=''`, ledgerKey, sessionID, repo, number)
	return err
}
