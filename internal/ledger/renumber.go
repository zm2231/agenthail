package ledger

import (
	"database/sql"
	"fmt"
	"slices"
)

// nextOrigin: a restored registry hands out row numbers again that the owner knows from before, so a new event also goes past every number of this host in the project.
const nextOrigin = `MAX(seq, 1+COALESCE((SELECT MAX(o.origin_seq) FROM ledger_events o WHERE o.project_key=ledger_events.project_key AND o.actor_host_id=COALESCE((SELECT host_id FROM host_identity WHERE id=1),'') AND o.origin_seq>0),0))`

func usesNumberOf(mine, theirs Event, self string) bool {
	return mine.ActorHostID == self && originOf(mine) == originOf(theirs) &&
		(mine.Type != theirs.Type || mine.Stamp != theirs.Stamp || mine.Ref != theirs.Ref)
}

func giveNewNumber(tx *sql.Tx, e Event) error {
	_, err := tx.Exec(`UPDATE ledger_events SET owner_seq=0, origin_seq=`+nextOrigin+` WHERE seq=?`, e.Seq)
	return err
}

// Hidden is this host's events the owner never recorded, because each came under a number the owner had from before this host's registry was restored.
type Hidden struct {
	First  int64
	Events []Event

	mine []Event
}

// Messages counts the messages the owner lacks.
func (h Hidden) Messages() int {
	n := 0
	for _, e := range h.Events {
		if e.Type == EventUtterance {
			n++
		}
	}
	return n
}

// hidden is empty unless reused numbers explain every difference.
func (d Divergence) hidden() Hidden {
	if d.Missing {
		return Hidden{}
	}
	h := Hidden{First: d.First, mine: d.mine}
	mine := make(map[int64]Event, len(d.mine))
	for _, e := range d.mine {
		if _, twice := mine[e.OwnerSeq]; twice {
			return Hidden{}
		}
		mine[e.OwnerSeq] = e
	}
	matched := 0
	for _, there := range d.theirs {
		e, held := mine[there.Seq]
		switch {
		case !held:
			continue
		case usesNumberOf(e, there, d.self) && !IssuesID(e.Type):
			h.Events = append(h.Events, e)
		case originOf(e) != originOf(there) || !sameContent(e, there):
			return Hidden{}
		}
		matched++
	}
	if matched != len(d.mine) {
		return Hidden{}
	}
	slices.SortFunc(h.Events, func(a, b Event) int { return int(a.Seq - b.Seq) })
	return h
}

func (s *Store) SendHiddenAgain(projectKey, owner string, h Hidden) error {
	err := s.syncWrite(projectKey, true, func(tx *sql.Tx) error {
		if current, err := currentOwner(tx, projectKey); err != nil {
			return err
		} else if current != owner {
			return fmt.Errorf("%s no longer syncs with %s", projectKey, owner)
		}
		mine, err := sharedFrom(tx, projectKey, h.First)
		if err != nil {
			return err
		}
		if !sameLog(mine, h.mine) {
			return ErrLogMoved
		}
		for _, e := range h.Events {
			if err := giveNewNumber(tx, e); err != nil {
				return err
			}
		}
		_, err = tx.Exec(`UPDATE ledger_state SET owner_cursor=MIN(owner_cursor,?) WHERE project_key=?`, h.First-1, projectKey)
		return err
	})
	s.digests.forget([]string{projectKey})
	return err
}

func sameLog(a, b []Event) bool {
	return slices.EqualFunc(a, b, func(a, b Event) bool {
		return a.Seq == b.Seq && a.OwnerSeq == b.OwnerSeq && originOf(a) == originOf(b) && sameContent(a, b)
	})
}
