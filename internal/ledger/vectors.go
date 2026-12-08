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
}

func (p VectorPart) digest() string {
	sum := sha256.Sum256([]byte(p.Text))
	return hex.EncodeToString(sum[:16])
}

type storedVector struct {
	model, digest string
	vector        []float32
}

type vectorCache struct {
	mu       sync.Mutex
	projects map[string]map[string]storedVector
}

func vectorKey(itemID, part string) string { return itemID + "\x00" + part }

func (b *Board) vectorParts() []VectorPart {
	b.mu.RLock()
	defer b.mu.RUnlock()
	var parts []VectorPart
	for _, item := range b.workItems {
		if item.State == WorkDeleted {
			continue
		}
		head := strings.Join(nonEmpty(item.Text, item.Description), "\n")
		parts = append(parts, VectorPart{ItemID: item.ID, Part: "text", Text: head})
		if item.State.settled() && strings.TrimSpace(item.Reason) != "" {
			parts = append(parts, VectorPart{ItemID: item.ID, Part: "reason", Text: head + "\n" + item.Reason})
		}
		for i, e := range item.Timeline {
			if (e.Kind == "comment" || e.Kind == "log") && strings.TrimSpace(e.Text) != "" {
				parts = append(parts, VectorPart{ItemID: item.ID, Part: "note/" + strconv.Itoa(i), Text: e.Text})
			}
		}
	}
	return parts
}

func (s *Store) loadedVectors(projectKey string) (map[string]storedVector, error) {
	if vectors, ok := s.vectors.projects[projectKey]; ok {
		return vectors, nil
	}
	rows, err := s.read.Query(`SELECT item_id, part, model, digest, vector FROM ledger_vectors WHERE project_key=?`, projectKey)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	vectors := map[string]storedVector{}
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
		vectors[vectorKey(item, part)] = v
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if s.vectors.projects == nil {
		s.vectors.projects = map[string]map[string]storedVector{}
	}
	s.vectors.projects[projectKey] = vectors
	return vectors, nil
}

// UnembeddedParts lists the texts of a project's items that have no vector
// from model yet, or whose text changed since theirs was made.
func (s *Store) UnembeddedParts(projectKey, model string) ([]VectorPart, error) {
	board, err := s.Board(projectKey)
	if err != nil {
		return nil, err
	}
	parts := board.vectorParts()
	s.vectors.mu.Lock()
	defer s.vectors.mu.Unlock()
	stored, err := s.loadedVectors(projectKey)
	if err != nil {
		return nil, err
	}
	var missing []VectorPart
	for _, p := range parts {
		if v, ok := stored[vectorKey(p.ItemID, p.Part)]; !ok || v.model != model || v.digest != p.digest() {
			missing = append(missing, p)
		}
	}
	return missing, nil
}

func (s *Store) SaveVectors(projectKey, model string, parts []VectorPart, vectors [][]float32) error {
	if len(parts) != len(vectors) {
		return fmt.Errorf("%d vectors for %d parts", len(vectors), len(parts))
	}
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for i, p := range parts {
		if _, err := tx.Exec(`INSERT OR REPLACE INTO ledger_vectors(project_key,item_id,part,model,digest,vector) VALUES(?,?,?,?,?,?)`,
			projectKey, p.ItemID, p.Part, model, p.digest(), encodeVector(vectors[i])); err != nil {
			return err
		}
	}
	s.vectors.mu.Lock()
	defer s.vectors.mu.Unlock()
	stored, err := s.loadedVectors(projectKey)
	if err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	for i, p := range parts {
		stored[vectorKey(p.ItemID, p.Part)] = storedVector{model: model, digest: p.digest(), vector: vectors[i]}
	}
	return nil
}

// VectorScores gives each item that has a vector from model its best
// similarity to query, a unit-length vector from the same model.
func (s *Store) VectorScores(projectKey, model string, query []float32) (map[string]float64, error) {
	s.vectors.mu.Lock()
	defer s.vectors.mu.Unlock()
	stored, err := s.loadedVectors(projectKey)
	if err != nil {
		return nil, err
	}
	scores := map[string]float64{}
	for key, v := range stored {
		if v.model != model || len(v.vector) != len(query) {
			continue
		}
		var dot float64
		for i, x := range v.vector {
			dot += float64(x) * float64(query[i])
		}
		item, _, _ := strings.Cut(key, "\x00")
		if best, ok := scores[item]; !ok || dot > best {
			scores[item] = dot
		}
	}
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
