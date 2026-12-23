package ledger

import (
	"bytes"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"time"
)

const (
	repairMostLost = 2000
	repairOldest   = 7 * 24 * time.Hour
)

var ErrLogMoved = errors.New("this host's ledger log changed meanwhile")

type Divergence struct {
	First     int64
	Shared    int
	Lost      []Event
	Elsewhere int
	// Unexplained is the first position whose event a restore of the owner cannot have changed, or 0.
	Unexplained int64
	// Missing is set when the owner has an event this host already pulled past but does not hold.
	Missing bool

	self   string
	mine   []Event
	unsent []Event
	theirs map[originKey]Event
	refs   map[string]Event
}

type originKey struct {
	host string
	seq  int64
}

func originOf(e Event) originKey { return originKey{e.ActorHostID, e.OriginSeq} }

func sameContent(a, b Event) bool {
	return a.Type == b.Type && a.Stamp == b.Stamp && a.Ref == b.Ref && a.ActorSessionID == b.ActorSessionID && bytes.Equal(a.Payload, b.Payload)
}

func (s *Store) Diverge(projectKey string, first int64, theirs []Event) (Divergence, error) {
	d := Divergence{First: first, theirs: map[originKey]Event{}, refs: map[string]Event{}}
	var err error
	if d.self, err = hostID(s.read); err != nil {
		return d, err
	}
	if d.mine, err = sharedFrom(s.read, projectKey, first); err != nil {
		return d, err
	}
	if d.unsent, err = s.PendingReplay(projectKey, -1); err != nil {
		return d, err
	}
	if err := s.read.QueryRow(`SELECT COUNT(*) FROM ledger_events WHERE project_key=? AND owner_seq>0`, projectKey).Scan(&d.Shared); err != nil {
		return d, err
	}
	at := make(map[int64]Event, len(theirs))
	for _, e := range theirs {
		at[e.Seq], d.theirs[originOf(e)] = e, e
		if e.Ref != "" {
			d.refs[e.Ref] = e
		}
	}
	for _, e := range d.mine {
		there, known := d.theirs[originOf(e)]
		again, worded := d.refs[e.Ref]
		switch {
		case known && there.Seq == e.OwnerSeq && sameContent(there, e):
		case known && sameContent(there, e), worded && again.Type == e.Type && bytes.Equal(again.Payload, e.Payload):
			d.Elsewhere++
		case known && there.Stamp <= e.Stamp:
			if d.Unexplained == 0 {
				d.Unexplained = e.OwnerSeq
			}
			d.Lost = append(d.Lost, e)
		default:
			d.Lost = append(d.Lost, e)
		}
	}
	_, cursor, err := s.Owner(projectKey)
	if err != nil {
		return d, err
	}
	held := make(map[int64]bool, len(d.mine))
	for _, e := range d.mine {
		held[e.OwnerSeq] = true
	}
	d.Missing = slices.ContainsFunc(theirs, func(e Event) bool { return e.Seq <= cursor && !held[e.Seq] })
	return d, nil
}

func sharedFrom(q querier, projectKey string, first int64) ([]Event, error) {
	rows, err := q.Query(`SELECT `+eventColumns+` FROM ledger_events WHERE project_key=? AND owner_seq>=? AND owner_seq>0 ORDER BY owner_seq, seq`, projectKey, first)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var events []Event
	for rows.Next() {
		e, err := scanEvent(rows)
		if err != nil {
			return nil, err
		}
		events = append(events, e)
	}
	return events, rows.Err()
}

func (s *Store) LastShared(projectKey string) (int64, error) {
	var last int64
	err := s.read.QueryRow(`SELECT COALESCE(MAX(owner_seq),0) FROM ledger_events WHERE project_key=?`, projectKey).Scan(&last)
	return last, err
}

func (d Divergence) None() bool {
	return d.Unexplained == 0 && len(d.Lost)+d.Elsewhere == 0 && !d.Missing
}

func (d Divergence) OwnerWentBack() bool {
	return d.Unexplained == 0 && len(d.Lost)+d.Elsewhere > 0
}

func (d Divergence) PastRepair(now time.Time) string {
	kept := d.Shared - len(d.Lost)
	switch {
	case kept <= 0:
		return "it has none of the events this host shared with it"
	case kept < len(d.Lost):
		return fmt.Sprintf("it lost %d of the %d events this host shared with it, more than half", len(d.Lost), d.Shared)
	case len(d.Lost) > repairMostLost:
		return fmt.Sprintf("it lost %d events, more than the %d Agenthail replaces on its own", len(d.Lost), repairMostLost)
	}
	for _, e := range d.Lost {
		if now.Sub(e.CreatedAt) > repairOldest {
			return fmt.Sprintf("it lost an event from %s, more than %d days ago", e.CreatedAt.Format("2006-01-02"), int(repairOldest.Hours()/24))
		}
	}
	return ""
}

type Repair struct {
	First    int64
	SetAside []Event
	Resend   []Event

	mine []Event
	self string
	gone goneIDs
}

type goneIDs [][]byte

func (g goneIDs) namedBy(e Event) bool {
	return slices.ContainsFunc(g, func(id []byte) bool { return bytes.Contains(e.Payload, id) })
}

var resentTypes = map[EventType]bool{EventUtterance: true, EventContext: true, EventUnfiled: true, EventReclassified: true, EventSorted: true}

// An unsent event that names something the owner lost is set aside too: the owner gives that id to something else.
func (d Divergence) Repair() Repair {
	r := Repair{First: d.First, mine: d.mine, self: d.self}
	for _, e := range d.Lost {
		if id, _ := issued(e); id != "" {
			quoted, _ := json.Marshal(id)
			r.gone = append(r.gone, quoted)
		}
	}
	for _, e := range d.Lost {
		_, taken := d.theirs[originOf(e)]
		if _, worded := d.refs[e.Ref]; e.ActorHostID == d.self && resentTypes[e.Type] && !taken && !worded && !r.gone.namedBy(e) {
			r.Resend = append(r.Resend, e)
		} else {
			r.SetAside = append(r.SetAside, e)
		}
	}
	for _, e := range d.unsent {
		if r.gone.namedBy(e) {
			r.SetAside = append(r.SetAside, e)
		}
	}
	return r
}

func (r Repair) Equal(other Repair) bool {
	same := func(a, b Event) bool { return a.Seq == b.Seq }
	return r.First == other.First && slices.EqualFunc(r.SetAside, other.SetAside, same) && slices.EqualFunc(r.Resend, other.Resend, same)
}

func (s *Store) TakeOwnerLog(projectKey, owner string, r Repair) error {
	return s.syncWrite(projectKey, true, func(tx *sql.Tx) error {
		s.repairs.Add(1)
		var current string
		if err := tx.QueryRow(`SELECT owner_host_id FROM ledger_state WHERE project_key=?`, projectKey).Scan(&current); err != nil {
			return err
		}
		if current != owner {
			return fmt.Errorf("%s no longer syncs with %s", projectKey, owner)
		}
		mine, err := sharedFrom(tx, projectKey, r.First)
		if err != nil {
			return err
		}
		if !slices.EqualFunc(mine, r.mine, func(a, b Event) bool {
			return a.Seq == b.Seq && a.OwnerSeq == b.OwnerSeq && originOf(a) == originOf(b) && sameContent(a, b)
		}) {
			return ErrLogMoved
		}
		unsent, err := unsentOf(tx, projectKey, r.self, -1)
		if err != nil {
			return err
		}
		for _, e := range unsent {
			if r.gone.namedBy(e) && !slices.ContainsFunc(r.SetAside, func(aside Event) bool { return aside.Seq == e.Seq }) {
				return ErrLogMoved
			}
		}
		for _, e := range r.Resend {
			if _, err := tx.Exec(`UPDATE ledger_events SET owner_seq=0 WHERE seq=?`, e.Seq); err != nil {
				return err
			}
		}
		if _, err := tx.Exec(`DELETE FROM ledger_events WHERE project_key=? AND owner_seq>=? AND owner_seq>0`, projectKey, r.First); err != nil {
			return err
		}
		for _, e := range r.SetAside {
			if e.OwnerSeq == 0 {
				if _, err := tx.Exec(`DELETE FROM ledger_events WHERE seq=? AND owner_seq=0`, e.Seq); err != nil {
					return err
				}
			}
			if id, _ := issued(e); id != "" {
				if _, err := tx.Exec(`DELETE FROM ledger_backlog_told WHERE project_key=? AND item_id=?`, projectKey, id); err != nil {
					return err
				}
			}
		}
		// Not First-1: the owner may give this project positions between its last event and First.
		_, err = tx.Exec(`UPDATE ledger_state SET owner_cursor=MIN(owner_cursor,(SELECT COALESCE(MAX(owner_seq),0) FROM ledger_events WHERE project_key=?1)) WHERE project_key=?1`, projectKey)
		return err
	})
}

func issued(e Event) (id, title string) {
	if !IssuesID(e.Type) {
		return "", ""
	}
	var p struct {
		GoalID, AskID, ClauseID, CutID, DecisionID, ItemID, QuestionID string
		Name, Text, Reason                                             string
	}
	if json.Unmarshal(e.Payload, &p) != nil {
		return "", ""
	}
	switch e.Type {
	case EventGoal:
		return p.GoalID, p.Name
	case EventAsk:
		return p.AskID, ""
	case EventClause:
		return p.ClauseID, p.Text
	case EventCut:
		return p.CutID, p.Reason
	case EventDecision:
		return p.DecisionID, p.Text
	case EventWorkItem:
		return p.ItemID, p.Text
	case EventQuestion:
		return p.QuestionID, p.Text
	}
	return "", ""
}

// An id that is not Taken goes to the next thing of its kind the owner records.
type ReusedID struct {
	ID    string `json:"id"`
	Was   string `json:"was,omitempty"`
	Now   string `json:"now,omitempty"`
	Taken bool   `json:"taken"`
}

func reusedIDs(lost []Event, now map[string]Event) []ReusedID {
	var ids []ReusedID
	for _, e := range lost {
		id, was := issued(e)
		if id == "" {
			continue
		}
		reused := ReusedID{ID: id, Was: was}
		if holder, taken := now[id]; taken {
			if originOf(holder) == originOf(e) && sameContent(holder, e) {
				continue
			}
			_, reused.Now = issued(holder)
			reused.Taken = true
		}
		ids = append(ids, reused)
	}
	return ids
}

func (d Divergence) Reused() []ReusedID {
	now := map[string]Event{}
	for _, e := range d.theirs {
		if id, _ := issued(e); id != "" {
			now[id] = e
		}
	}
	return reusedIDs(d.Lost, now)
}

func (s *Store) issuedNow(projectKey string) (map[string]Event, error) {
	now := map[string]Event{}
	for typ := range issuesID {
		rows, err := s.read.Query(`SELECT `+eventColumns+` FROM ledger_events WHERE project_key=? AND type=?`, projectKey, string(typ))
		if err != nil {
			return nil, err
		}
		for rows.Next() {
			e, err := scanEvent(rows)
			if err != nil {
				rows.Close()
				return nil, err
			}
			if id, _ := issued(e); id != "" {
				now[id] = e
			}
		}
		rows.Close()
		if err := rows.Err(); err != nil {
			return nil, err
		}
	}
	return now, nil
}

func contentHash(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:6])
}

func (r ReusedID) String() string {
	short, was := r.ID, r.Was
	if was != "" {
		short += " was " + strconv.Quote(clipTitle(was)) + ","
	}
	switch {
	case !r.Taken:
		return short + " and is free: the next new one gets it"
	case r.Now == "":
		return short + " and now names something else"
	}
	return short + " and is now " + strconv.Quote(clipTitle(r.Now))
}

func clipTitle(text string) string {
	text, _, _ = strings.Cut(text, "\n")
	if runes := []rune(text); len(runes) > 80 {
		return string(runes[:80]) + "…"
	}
	return text
}
