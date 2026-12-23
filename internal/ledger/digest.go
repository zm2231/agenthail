package ledger

import (
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"hash"
	"strconv"
)

const eventTimeLayout = "2006-01-02T15:04:05Z"

type LogDigest struct {
	Through int64  `json:"through"`
	Count   int    `json:"count"`
	SHA256  string `json:"sha256"`
}

func (s *Store) positionColumn(projectKey string) (string, error) {
	remote, err := s.RemoteOwner(projectKey)
	if err != nil {
		return "", err
	}
	if remote != "" {
		return "owner_seq", nil
	}
	return "seq", nil
}

func (s *Store) DigestThrough(projectKey string) (int64, error) {
	remote, cursor, err := s.Owner(projectKey)
	if err != nil {
		return 0, err
	}
	if remote != "" {
		if self, err := hostID(s.read); err != nil || remote != self {
			return cursor, err
		}
	}
	return s.LatestSeq(projectKey)
}

func (s *Store) OwnerLogDigest(projectKey string, through int64) (LogDigest, error) {
	if err := requireOwner(s.read, projectKey); err != nil {
		return LogDigest{}, err
	}
	return s.LogDigest(projectKey, through)
}

func (s *Store) LogDigest(projectKey string, through int64) (LogDigest, error) {
	column, err := s.positionColumn(projectKey)
	if err != nil {
		return LogDigest{}, err
	}
	log, err := hashEvents(s.read, projectKey, column, nil, through)
	return log.digest(), err
}

// positions sums the positions hashed: with count, it shows when an event was
// later given, or lost, a position the hash had already passed.
type hashedLog struct {
	column    string
	through   int64
	count     int
	positions int64
	sum       hash.Hash
	settled   bool
}

func (l hashedLog) digest() LogDigest {
	if l.sum == nil {
		return LogDigest{}
	}
	return LogDigest{Through: l.through, Count: l.count, SHA256: hex.EncodeToString(l.sum.Sum(nil))}
}

// An event whose origin is not stamped yet leaves the result unsettled, since
// its row is about to change.
func hashEvents(q querier, projectKey, column string, from *hashedLog, through int64) (hashedLog, error) {
	log := hashedLog{column: column, sum: sha256.New(), settled: true}
	if from != nil {
		log = *from
	}
	rows, err := q.Query(`SELECT `+column+`, actor_host_id, origin_seq, type, ref, actor_session_id, created_at, payload FROM ledger_events
		WHERE project_key=? AND `+column+`>0 AND `+column+`>? AND `+column+`<=? ORDER BY `+column, projectKey, log.through, through)
	if err != nil {
		return hashedLog{}, err
	}
	defer rows.Close()
	for rows.Next() {
		var position, origin int64
		var host, typ, ref, actor, at string
		var payload []byte
		if err := rows.Scan(&position, &host, &origin, &typ, &ref, &actor, &at, &payload); err != nil {
			return hashedLog{}, err
		}
		for _, field := range [][]byte{[]byte(strconv.FormatInt(position, 10)), []byte(host), []byte(strconv.FormatInt(origin, 10)), []byte(typ), []byte(ref), []byte(actor), []byte(at), payload} {
			writeField(log.sum, field)
		}
		log.count++
		log.positions += position
		log.settled = log.settled && origin > 0
	}
	if err := rows.Err(); err != nil {
		return hashedLog{}, err
	}
	log.through = through
	return log, nil
}

func writeField(sum hash.Hash, field []byte) {
	var size [binary.MaxVarintLen64]byte
	sum.Write(size[:binary.PutUvarint(size[:], uint64(len(field)))])
	sum.Write(field)
}
