package ledger

import (
	"fmt"
	"math"
	"slices"
	"sort"
	"strings"
	"sync"
	"unicode"

	"github.com/kljensen/snowball/english"
)

const SimilarLimit = 5

// SimilarItem is a past item close to one being filed. Similarity is the
// embedding similarity, present only when the person configured embeddings.
type SimilarItem struct {
	ID         string    `json:"id"`
	Title      string    `json:"title"`
	State      WorkState `json:"state"`
	Reason     string    `json:"reason,omitempty"`
	Similarity float64   `json:"similarity,omitempty"`
}

const (
	bm25K1 = 1.2
	bm25B  = 0.75
	rrfK   = 60
)

var similarStopWords = func() map[string]bool {
	words := map[string]bool{}
	for _, w := range strings.Fields("a an the and or of to in on for with without is are be by as at it its from that this into than then not no can does do has have was were when while after before") {
		words[w] = true
	}
	return words
}()

func similarTokens(text string) []string {
	fields := strings.FieldsFunc(strings.ToLower(text), func(r rune) bool {
		return (r < 'a' || r > 'z') && (r < '0' || r > '9') && !unicode.IsLetter(r)
	})
	out := fields[:0]
	for _, f := range fields {
		if similarStopWords[f] {
			continue
		}
		if stem := english.Stem(f, false); len(stem) > 1 && !similarStopWords[stem] {
			out = append(out, stem)
		}
	}
	return out
}

func SimilarQuery(text string, fields WorkFields) string {
	return strings.Join(nonEmpty(text, fields.Description, fields.Acceptance), "\n")
}

func nonEmpty(parts ...string) []string {
	out := parts[:0]
	for _, p := range parts {
		if strings.TrimSpace(p) != "" {
			out = append(out, p)
		}
	}
	return out
}

func (item *WorkItem) similarText() string {
	parts := nonEmpty(item.Text, item.Description)
	if item.State.settled() && item.Reason != "" {
		parts = append(parts, item.Reason)
	}
	for _, e := range item.Timeline {
		if e.Kind == "comment" || e.Kind == "log" {
			parts = append(parts, e.Text)
		}
	}
	return strings.Join(parts, "\n")
}

type similarDoc struct {
	shown  SimilarItem
	terms  map[string]int
	length int
}

// similarIndex keeps each item's stemmed terms and embedded texts until its
// text, state, reason or notes change, so an add redoes only the items that
// changed since the last.
type similarIndex struct {
	mu    sync.Mutex
	terms map[string]similarTerms
}

type similarTerms struct {
	text, description, reason string
	state                     WorkState
	entries                   int
	terms                     map[string]int
	length                    int
	parts                     []VectorPart
}

func (x *similarIndex) of(item *WorkItem) similarTerms {
	x.mu.Lock()
	defer x.mu.Unlock()
	cached, ok := x.terms[item.ID]
	if ok && cached.text == item.Text && cached.description == item.Description && cached.reason == item.Reason &&
		cached.state == item.State && cached.entries == len(item.Timeline) {
		return cached
	}
	tokens := similarTokens(item.similarText())
	cached = similarTerms{text: item.Text, description: item.Description, reason: item.Reason, state: item.State, entries: len(item.Timeline),
		terms: make(map[string]int, len(tokens)), length: len(tokens), parts: item.vectorParts()}
	for _, t := range tokens {
		cached.terms[t]++
	}
	if x.terms == nil {
		x.terms = map[string]similarTerms{}
	}
	x.terms[item.ID] = cached
	return cached
}

func (b *Board) similarDocs() []similarDoc {
	b.mu.RLock()
	defer b.mu.RUnlock()
	docs := make([]similarDoc, 0, len(b.workItems))
	for _, item := range b.workItems {
		if item.State == WorkDeleted {
			continue
		}
		terms := b.similar.of(item)
		shown := SimilarItem{ID: item.ID, Title: item.Text, State: item.State}
		if item.State.settled() {
			shown.Reason = item.Reason
		}
		docs = append(docs, similarDoc{shown: shown, terms: terms.terms, length: terms.length})
	}
	return docs
}

// Similar ranks the board's items, all but deleted ones, by how close they
// are to query: keyword scores alone, or fused with vectors, each item's best
// embedding similarity to the query, when vectors is not nil.
func (b *Board) Similar(query string, vectors map[string]float64, limit int) []SimilarItem {
	docs := b.similarDocs()
	if len(docs) == 0 {
		return nil
	}
	total := 0
	for _, d := range docs {
		total += d.length
	}
	sort.Slice(docs, func(i, j int) bool { return idNumber(docs[i].shown.ID) < idNumber(docs[j].shown.ID) })
	keyword := bm25(docs, total, similarTokens(query))
	order := make([]int, len(docs))
	for i := range order {
		order[i] = i
	}
	byScore := func(score func(int) float64) []int {
		ranked := append([]int(nil), order...)
		sort.SliceStable(ranked, func(i, j int) bool { return score(ranked[i]) > score(ranked[j]) })
		return ranked
	}
	ranked := byScore(func(i int) float64 { return keyword[i] })
	if vectors != nil {
		cosine := func(i int) float64 { return vectors[docs[i].shown.ID] }
		fused := make([]float64, len(docs))
		for rank, i := range ranked {
			fused[i] += 1.0 / float64(rrfK+rank+1)
		}
		for rank, i := range byScore(cosine) {
			fused[i] += 1.0 / float64(rrfK+rank+1)
		}
		ranked = byScore(func(i int) float64 { return fused[i] })
	} else {
		for n, i := range ranked {
			if keyword[i] == 0 {
				ranked = ranked[:n]
				break
			}
		}
	}
	if len(ranked) > limit {
		closest := ranked[0]
		for _, i := range order {
			if vectors[docs[i].shown.ID] > vectors[docs[closest].shown.ID] {
				closest = i
			}
		}
		ranked = ranked[:limit]
		if !slices.Contains(ranked, closest) {
			ranked[limit-1] = closest
		}
	}
	out := make([]SimilarItem, len(ranked))
	for n, i := range ranked {
		out[n] = docs[i].shown
		out[n].Similarity = vectors[out[n].ID]
	}
	return out
}

func bm25(docs []similarDoc, total int, query []string) []float64 {
	scores := make([]float64, len(docs))
	avg := float64(total) / float64(len(docs))
	if avg == 0 {
		return scores
	}
	seen := map[string]bool{}
	for _, term := range query {
		if seen[term] {
			continue
		}
		seen[term] = true
		df := 0
		for _, d := range docs {
			if d.terms[term] > 0 {
				df++
			}
		}
		if df == 0 {
			continue
		}
		idf := math.Log(1 + (float64(len(docs)-df)+0.5)/(float64(df)+0.5))
		for i, d := range docs {
			if tf := float64(d.terms[term]); tf > 0 {
				scores[i] += idf * tf * (bm25K1 + 1) / (tf + bm25K1*(1-bm25B+bm25B*float64(d.length)/avg))
			}
		}
	}
	return scores
}

func (s *Store) Similar(projectKey, query string, vectors map[string]float64) ([]SimilarItem, error) {
	board, err := s.Board(projectKey)
	if err != nil {
		return nil, err
	}
	return board.Similar(query, vectors, SimilarLimit), nil
}

func FormatSimilar(items []SimilarItem) string {
	var b strings.Builder
	for _, item := range items {
		fmt.Fprintf(&b, "  %s  %s", item.ID, item.State)
		if item.Similarity > 0 {
			fmt.Fprintf(&b, "  %.2f", item.Similarity)
		}
		fmt.Fprintf(&b, "  %s\n", item.Title)
		if item.Reason != "" {
			fmt.Fprintf(&b, "      %s\n", strings.Join(strings.Fields(item.Reason), " "))
		}
	}
	return b.String()
}
