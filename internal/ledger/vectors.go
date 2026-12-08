package ledger

import (
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"fmt"
	"math"
	"strconv"
	"strings"
	"sync"
)

// VectorPart is one text of an item embedded on its own: its title and
// description, its close reason, or one comment or log.
type VectorPart struct {
	ItemID string
	Part   string
	Text   string
	digest string
}

const pruneBatch = 256

type storedVector struct {
	model, digest string
	vector        []float32
}

type vectorCache struct {
	mu       sync.Mutex
	projects map[string]map[string]map[string]storedVector
}

func (item *WorkItem) vectorParts() []VectorPart {
	part := func(name, text string) VectorPart {
		sum := sha256.Sum256([]byte(text))
		return VectorPart{ItemID: item.ID, Part: name, Text: text, digest: hex.EncodeToString(sum[:16])}
	}
	head := strings.Join(nonEmpty(item.Text, item.Description), "\n")
	parts := []VectorPart{part("text", head)}
	if item.State.settled() && strings.TrimSpace(item.Reason) != "" {
		parts = append(parts, part("reason", head+"\n"+item.Reason))
	}
	for i, e := range item.Timeline {
		if (e.Kind == "comment" || e.Kind == "log") && strings.TrimSpace(e.Text) != "" {
			parts = append(parts, part("note/"+strconv.Itoa(i), e.Text))
		}
	}
	return parts
}

// eachVectorPart calls fn with every text the board's items, all but deleted
// ones, have now, until fn returns false.
func (b *Board) eachVectorPart(fn func(VectorPart) bool) {
	b.mu.RLock()
	defer b.mu.RUnlock()
	for _, item := range b.workItems {
		if item.State == WorkDeleted {
			continue
		}
		for _, p := range b.similar.of(item).parts {
			if !fn(p) {
				return
			}
		}
	}
}

func (b *Board) hasVectorPart(itemID, part string) bool {
	b.mu.RLock()
	defer b.mu.RUnlock()
	item := b.workItems[itemID]
	if item == nil || item.State == WorkDeleted {
		return false
	}
	for _, p := range b.similar.of(item).parts {
		if p.Part == part {
			return true
		}
	}
	return false
}

func (s *Store) loadedVectors(projectKey string) (map[string]map[string]storedVector, error) {
	if vectors, ok := s.vectors.projects[projectKey]; ok {
		return vectors, nil
	}
	rows, err := s.read.Query(`SELECT item_id, part, model, digest, vector FROM ledger_vectors WHERE project_key=?`, projectKey)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	vectors := map[string]map[string]storedVector{}
	for rows.Next() {
		var item, part string
		var v storedVector
		var blob []byte
		if err := rows.Scan(&item, &part, &v.model, &v.digest, &blob); err != nil {
			return nil, err
		}
		if v.vector, err = decodeVector(blob); err != nil {
			return nil, err
		}
		storeVector(vectors, item, part, v)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if s.vectors.projects == nil {
		s.vectors.projects = map[string]map[string]map[string]storedVector{}
	}
	s.vectors.projects[projectKey] = vectors
	return vectors, nil
}

func storeVector(vectors map[string]map[string]storedVector, item, part string, v storedVector) {
	if vectors[item] == nil {
		vectors[item] = map[string]storedVector{}
	}
	vectors[item][part] = v
}

// SyncVectors drops the stored vectors of texts the project's items no
// longer have, and returns up to limit texts that have no vector from model
// for their current wording.
func (s *Store) SyncVectors(projectKey, model string, limit int) ([]VectorPart, error) {
	board, err := s.Board(projectKey)
	if err != nil {
		return nil, err
	}
	s.vectors.mu.Lock()
	defer s.vectors.mu.Unlock()
	stored, err := s.loadedVectors(projectKey)
	if err != nil {
		return nil, err
	}
	for {
		var gone [][2]string
	scan:
		for item, parts := range stored {
			for part := range parts {
				if !board.hasVectorPart(item, part) {
					if gone = append(gone, [2]string{item, part}); len(gone) == pruneBatch {
						break scan
					}
				}
			}
		}
		if len(gone) == 0 {
			break
		}
		if err := s.dropVectors(projectKey, gone); err != nil {
			return nil, err
		}
		for _, g := range gone {
			delete(stored[g[0]], g[1])
			if len(stored[g[0]]) == 0 {
				delete(stored, g[0])
			}
		}
		if len(gone) < pruneBatch {
			break
		}
	}
	var missing []VectorPart
	board.eachVectorPart(func(p VectorPart) bool {
		if v, ok := stored[p.ItemID][p.Part]; !ok || v.model != model || v.digest != p.digest {
			missing = append(missing, p)
		}
		return len(missing) < limit
	})
	return missing, nil
}

func (s *Store) dropVectors(projectKey string, gone [][2]string) error {
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for _, g := range gone {
		if _, err := tx.Exec(`DELETE FROM ledger_vectors WHERE project_key=? AND item_id=? AND part=?`, projectKey, g[0], g[1]); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (s *Store) SaveVectors(projectKey, model string, parts []VectorPart, vectors [][]float32) error {
	if len(parts) != len(vectors) {
		return fmt.Errorf("%d vectors for %d parts", len(vectors), len(parts))
	}
	s.vectors.mu.Lock()
	defer s.vectors.mu.Unlock()
	stored, err := s.loadedVectors(projectKey)
	if err != nil {
		return err
	}
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for i, p := range parts {
		if _, err := tx.Exec(`INSERT OR REPLACE INTO ledger_vectors(project_key,item_id,part,model,digest,vector) VALUES(?,?,?,?,?,?)`,
			projectKey, p.ItemID, p.Part, model, p.digest, encodeVector(vectors[i])); err != nil {
			return err
		}
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	for i, p := range parts {
		storeVector(stored, p.ItemID, p.Part, storedVector{model: model, digest: p.digest, vector: vectors[i]})
	}
	return nil
}

// VectorScores gives each item its best similarity to query, a unit-length
// vector from model, over the vectors made from its texts as they read now.
func (s *Store) VectorScores(projectKey, model string, query []float32) (map[string]float64, error) {
	board, err := s.Board(projectKey)
	if err != nil {
		return nil, err
	}
	s.vectors.mu.Lock()
	defer s.vectors.mu.Unlock()
	stored, err := s.loadedVectors(projectKey)
	if err != nil {
		return nil, err
	}
	scores := map[string]float64{}
	board.eachVectorPart(func(p VectorPart) bool {
		v, ok := stored[p.ItemID][p.Part]
		if !ok || v.model != model || len(v.vector) != len(query) || v.digest != p.digest {
			return true
		}
		var dot float64
		for i, x := range v.vector {
			dot += float64(x) * float64(query[i])
		}
		if best, ok := scores[p.ItemID]; !ok || dot > best {
			scores[p.ItemID] = dot
		}
		return true
	})
	return scores, nil
}

func encodeVector(v []float32) []byte {
	out := make([]byte, 4*len(v))
	for i, x := range v {
		binary.LittleEndian.PutUint32(out[4*i:], math.Float32bits(x))
	}
	return out
}

func decodeVector(b []byte) ([]float32, error) {
	if len(b)%4 != 0 {
		return nil, fmt.Errorf("a stored vector has %d bytes, not a multiple of 4", len(b))
	}
	out := make([]float32, len(b)/4)
	for i := range out {
		out[i] = math.Float32frombits(binary.LittleEndian.Uint32(b[4*i:]))
	}
	return out, nil
}
