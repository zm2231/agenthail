package ledger

import (
	"sync"
	"time"
)

const fullDigestEvery = time.Hour

type runningDigests struct {
	mu    sync.Mutex
	byKey map[string]*runningDigest
}

type runningDigest struct {
	mu     sync.Mutex
	log    *hashedLog
	fullAt time.Time
}

func (r *runningDigests) of(projectKey string) *runningDigest {
	r.mu.Lock()
	defer r.mu.Unlock()
	running := r.byKey[projectKey]
	if running == nil {
		if r.byKey == nil {
			r.byKey = map[string]*runningDigest{}
		}
		running = &runningDigest{}
		r.byKey[projectKey] = running
	}
	return running
}

// forget clears a digest before dropping it, so a call that already looked it up does not go on with it.
func (r *runningDigests) forget(projectKeys []string) {
	for _, key := range projectKeys {
		r.mu.Lock()
		running := r.byKey[key]
		delete(r.byKey, key)
		r.mu.Unlock()
		if running != nil {
			running.mu.Lock()
			running.log = nil
			running.mu.Unlock()
		}
	}
}

// RunningLogDigest is LogDigest, hashing only the events added since the last
// call. It hashes the whole log on its first call, at least every
// fullDigestEvery, and when the positions it already hashed changed. differed
// reports that a full hash made because of its age did not match the running one.
func (s *Store) RunningLogDigest(projectKey string, through int64, now time.Time) (digest LogDigest, differed bool, err error) {
	running := s.digests.of(projectKey)
	running.mu.Lock()
	defer running.mu.Unlock()
	column, err := s.positionColumn(projectKey)
	if err != nil {
		return LogDigest{}, false, err
	}
	tx, err := s.read.Begin()
	if err != nil {
		return LogDigest{}, false, err
	}
	defer tx.Rollback()
	kept := running.log
	if kept != nil && kept.column == column && kept.through > through {
		log, err := hashEvents(tx, projectKey, column, nil, through)
		return log.digest(), false, err
	}
	running.log = nil
	if kept != nil {
		if held, err := kept.holds(tx, projectKey, column); err != nil {
			return LogDigest{}, false, err
		} else if !held {
			kept = nil
		}
	}
	if kept != nil {
		next, err := hashEvents(tx, projectKey, column, kept, through)
		if err != nil {
			return LogDigest{}, false, err
		}
		if age := now.Sub(running.fullAt); age >= 0 && age < fullDigestEvery {
			if next.settled {
				running.log = &next
			}
			return next.digest(), false, nil
		}
		digest = next.digest()
	}
	full, err := hashEvents(tx, projectKey, column, nil, through)
	if err != nil {
		return LogDigest{}, false, err
	}
	if full.settled {
		running.log, running.fullAt = &full, now
	}
	return full.digest(), kept != nil && digest != full.digest(), nil
}

func (l *hashedLog) holds(q querier, projectKey, column string) (bool, error) {
	if l.column != column {
		return false, nil
	}
	var count int
	var positions int64
	err := q.QueryRow(`SELECT COUNT(*),COALESCE(SUM(`+column+`),0) FROM ledger_events WHERE project_key=? AND `+column+`>0 AND `+column+`<=?`, projectKey, l.through).Scan(&count, &positions)
	return count == l.count && positions == l.positions, err
}
