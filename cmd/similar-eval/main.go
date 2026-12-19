// Command similar-eval measures how well a new ledger item is shown the
// earlier items it repeats. It reads a ledger as `agenthail ledger list --all
// --limit 0 --json` prints it, takes the repeats the ledger recorded (items
// closed as a duplicate of others) plus any given with -cases, and ranks each
// against the items filed before it, as they stood then.
//
//	go run ./cmd/similar-eval -items ledger.json [-cases more.json] [-url http://host:port -model name]
package main

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"flag"
	"fmt"
	"math/rand/v2"
	"os"
	"slices"
	"strings"

	"github.com/zm2231/agenthail/internal/embedding"
	"github.com/zm2231/agenthail/internal/ledger"
)

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "similar-eval:", err)
		os.Exit(1)
	}
}

func run() error {
	itemsPath := flag.String("items", "", "a ledger's items as JSON, from agenthail ledger list --all --limit 0 --json")
	casesPath := flag.String("cases", "", "more repeats as JSON: [{\"itemId\": ..., \"originals\": [...]}]")
	url := flag.String("url", "", "an OpenAI-compatible embeddings endpoint; without one only keywords are measured")
	model := flag.String("model", "", "the embeddings model")
	cachePath := flag.String("cache", "", "a file that keeps embeddings between runs")
	sample := flag.Int("sample", 300, "how many other items to measure the hold rate on")
	flag.Parse()
	if *itemsPath == "" {
		return fmt.Errorf("-items is required")
	}
	var items []ledger.WorkItem
	if err := readJSON(*itemsPath, &items); err != nil {
		return err
	}
	cases := ledger.DuplicateCases(items)
	recorded := len(cases)
	if *casesPath != "" {
		var more []ledger.SimilarCase
		if err := readJSON(*casesPath, &more); err != nil {
			return err
		}
		cases = append(cases, more...)
	}
	fmt.Printf("%d items, %d repeats (%d recorded as duplicates, %d given)\n\n", len(items), len(cases), recorded, len(cases)-recorded)

	e := eval{items: items, cases: cases, duplicates: map[string][]string{}}
	for _, c := range ledger.DuplicateCases(items) {
		e.duplicates[c.ItemID] = c.Originals
	}
	e.report("keywords", nil)
	if *url == "" {
		return nil
	}
	vectors := &vectorCache{path: *cachePath, client: embedding.Client{Config: embedding.Config{URL: *url, Model: *model}}, byText: map[string][]float32{}}
	if err := vectors.load(); err != nil {
		return err
	}
	others := e.others(*sample)
	if err := vectors.fill(e, others); err != nil {
		return err
	}
	e.report("keywords + embeddings", vectors)
	e.sweep(vectors, others)
	return vectors.save()
}

type eval struct {
	items      []ledger.WorkItem
	cases      []ledger.SimilarCase
	duplicates map[string][]string
}

func (e eval) item(id string) ledger.WorkItem {
	for _, item := range e.items {
		if item.ID == id {
			return item
		}
	}
	return ledger.WorkItem{}
}

// credit says whether a shown item leads to an original: it is one, or it was
// already closed as a duplicate of one.
func (e eval) credit(c ledger.SimilarCase, shown ledger.SimilarItem) string {
	if slices.Contains(c.Originals, shown.ID) {
		return "direct"
	}
	if shown.State == ledger.WorkClosed {
		for _, o := range e.duplicates[shown.ID] {
			if slices.Contains(c.Originals, o) {
				return "chain"
			}
		}
	}
	return ""
}

func (e eval) report(name string, vectors *vectorCache) {
	direct, either := 0, 0
	var misses []string
	for _, c := range e.cases {
		var scores map[string]float64
		if vectors != nil {
			scores = vectors.scores(e, c.ItemID)
		}
		found := ""
		for _, shown := range ledger.SimilarAsOf(e.items, c.ItemID, scores, ledger.SimilarLimit) {
			found = max(found, e.credit(c, shown))
		}
		switch found {
		case "direct":
			direct++
			either++
		case "chain":
			either++
		default:
			misses = append(misses, c.ItemID)
		}
	}
	fmt.Printf("%s: an original in the top %d for %d of %d; an original or an earlier duplicate of one for %d\n",
		name, ledger.SimilarLimit, direct, len(e.cases), either)
	if len(misses) > 0 {
		fmt.Printf("  missed: %s\n", strings.Join(misses, " "))
	}
}

func (e eval) others(n int) []string {
	repeats := map[string]bool{}
	for _, c := range e.cases {
		repeats[c.ItemID] = true
	}
	var ids []string
	for _, item := range e.items[min(len(e.items), 100):] {
		if !repeats[item.ID] {
			ids = append(ids, item.ID)
		}
	}
	rand.New(rand.NewPCG(7, 7)).Shuffle(len(ids), func(i, j int) { ids[i], ids[j] = ids[j], ids[i] })
	return ids[:min(n, len(ids))]
}

// sweep counts, at each threshold, the repeats whose closest item by meaning
// reaches it and leads to an original, against the other adds it would hold.
func (e eval) sweep(vectors *vectorCache, others []string) {
	fmt.Printf("\nholds by threshold (%d repeats, %d other adds):\n", len(e.cases), len(others))
	type top struct {
		score float64
		right bool
	}
	closest := func(id string, c *ledger.SimilarCase) top {
		var best top
		for _, shown := range ledger.SimilarAsOf(e.items, id, vectors.scores(e, id), ledger.SimilarLimit) {
			if shown.Similarity > best.score {
				best = top{score: shown.Similarity, right: c != nil && e.credit(*c, shown) != ""}
			}
		}
		return best
	}
	repeats := make([]top, len(e.cases))
	for i := range e.cases {
		repeats[i] = closest(e.cases[i].ItemID, &e.cases[i])
	}
	rest := make([]top, len(others))
	for i, id := range others {
		rest[i] = closest(id, nil)
	}
	for _, threshold := range []float64{0.70, 0.75, 0.78, 0.80, 0.82, 0.85} {
		caught, held := 0, 0
		for _, t := range repeats {
			if t.score >= threshold && t.right {
				caught++
			}
		}
		for _, t := range rest {
			if t.score >= threshold {
				held++
			}
		}
		fmt.Printf("  %.2f: repeats held on a right match %d/%d, other adds held %d/%d (%.0f%%)\n",
			threshold, caught, len(repeats), held, len(rest), 100*float64(held)/float64(max(1, len(rest))))
	}
}

type vectorCache struct {
	path   string
	client embedding.Client
	byText map[string][]float32
}

func textKey(text string) string {
	sum := sha256.Sum256([]byte(text))
	return fmt.Sprintf("%x", sum[:16])
}

func (v *vectorCache) load() error {
	if v.path == "" {
		return nil
	}
	err := readJSON(v.path, &v.byText)
	if os.IsNotExist(err) {
		return nil
	}
	return err
}

func (v *vectorCache) save() error {
	if v.path == "" {
		return nil
	}
	data, err := json.Marshal(v.byText)
	if err != nil {
		return err
	}
	return os.WriteFile(v.path, data, 0o600)
}

func (v *vectorCache) fill(e eval, others []string) error {
	var texts []string
	seen := map[string]bool{}
	need := func(text string) {
		if key := textKey(text); !seen[key] && v.byText[key] == nil {
			seen[key] = true
			texts = append(texts, text)
		}
	}
	ids := slices.Clone(others)
	for _, c := range e.cases {
		ids = append(ids, c.ItemID)
	}
	for _, id := range ids {
		item := e.item(id)
		need(ledger.SimilarQuery(item.Text, item.WorkFields))
		for _, p := range ledger.VectorPartsAsOf(e.items, id) {
			need(p.Text)
		}
	}
	fmt.Fprintf(os.Stderr, "embedding %d texts\n", len(texts))
	for start := 0; start < len(texts); start += 32 {
		batch := texts[start:min(start+32, len(texts))]
		vectors, err := v.client.Embed(context.Background(), batch)
		if err != nil {
			return err
		}
		for i, text := range batch {
			v.byText[textKey(text)] = vectors[i]
		}
	}
	return nil
}

func (v *vectorCache) scores(e eval, id string) map[string]float64 {
	item := e.item(id)
	query := v.byText[textKey(ledger.SimilarQuery(item.Text, item.WorkFields))]
	scores := map[string]float64{}
	for _, p := range ledger.VectorPartsAsOf(e.items, id) {
		vector := v.byText[textKey(p.Text)]
		if vector == nil || len(vector) != len(query) {
			continue
		}
		var dot float64
		for i, x := range vector {
			dot += float64(x) * float64(query[i])
		}
		if best, ok := scores[p.ItemID]; !ok || dot > best {
			scores[p.ItemID] = dot
		}
	}
	return scores
}

func readJSON(path string, into any) error {
	data, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	return json.Unmarshal(data, into)
}
