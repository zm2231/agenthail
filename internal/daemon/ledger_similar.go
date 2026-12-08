package daemon

import (
	"context"
	"net/http"
	"os"
	"slices"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/embedding"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	similarQueryDeadline = 3 * time.Second
	embedBatch           = 32
	embedBatchDeadline   = time.Minute
	embedSweep           = 5 * time.Minute
)

// ledgerEmbedder keeps a vector for every text of the items in the ledgers
// this host owns, so an add costs one embeddings call for its own text.
type ledgerEmbedder struct {
	http  *http.Client
	wake  chan struct{}
	sweep time.Duration

	mu        sync.Mutex
	dirty     map[string]bool
	lastError string
	configErr string
}

func newLedgerEmbedder() *ledgerEmbedder {
	return &ledgerEmbedder{http: &http.Client{}, wake: make(chan struct{}, 1), sweep: embedSweep, dirty: map[string]bool{}}
}

func (e *ledgerEmbedder) poke(key string) {
	if e == nil {
		return
	}
	e.mu.Lock()
	e.dirty[key] = true
	e.mu.Unlock()
	select {
	case e.wake <- struct{}{}:
	default:
	}
}

func (e *ledgerEmbedder) take() []string {
	e.mu.Lock()
	defer e.mu.Unlock()
	keys := make([]string, 0, len(e.dirty))
	for key := range e.dirty {
		keys = append(keys, key)
	}
	clear(e.dirty)
	slices.Sort(keys)
	return keys
}

// The sweep also catches a setting the person adds or changes, and retries
// what an unreachable endpoint left unembedded.
func (d *Daemon) runLedgerEmbedder(ctx context.Context) {
	e := d.embedder
	if e == nil {
		return
	}
	sweep := time.NewTicker(e.sweep)
	defer sweep.Stop()
	d.pokeAllLedgers()
	for {
		select {
		case <-ctx.Done():
			return
		case <-e.wake:
			d.embedDirty(ctx)
		case <-sweep.C:
			d.pokeAllLedgers()
		}
	}
}

func (d *Daemon) pokeAllLedgers() {
	keys, err := d.ledgerStore().ProjectKeys()
	if err != nil {
		d.log.Printf("ledger embeddings: list ledgers: %s", err)
		return
	}
	for _, key := range keys {
		d.embedder.poke(key)
	}
}

func (d *Daemon) embedDirty(ctx context.Context) {
	keys := d.embedder.take()
	config, ok := d.embeddingConfig()
	if !ok {
		return
	}
	store := d.ledgerStore()
	for _, key := range keys {
		if owner, _, err := store.Owner(key); err != nil || owner != "" && owner != d.hostIdentity().ID {
			continue
		}
		parts, err := store.UnembeddedParts(key, config.Model)
		if err != nil {
			d.log.Printf("ledger embeddings: read %s: %s", key, err)
			continue
		}
		for start := 0; start < len(parts) && ctx.Err() == nil; start += embedBatch {
			batch := parts[start:min(start+embedBatch, len(parts))]
			texts := make([]string, len(batch))
			for i, p := range batch {
				texts[i] = p.Text
			}
			callCtx, cancel := context.WithTimeout(ctx, embedBatchDeadline)
			vectors, err := embedding.Client{Config: config, HTTP: d.embedder.http}.Embed(callCtx, texts)
			cancel()
			if err == nil {
				err = store.SaveVectors(key, config.Model, batch, vectors)
			}
			d.embedder.answered(d, err)
			if err != nil {
				break
			}
		}
	}
}

func (e *ledgerEmbedder) answered(d *Daemon, err error) {
	if e == nil {
		return
	}
	message := ""
	if err != nil {
		message = err.Error()
	}
	e.mu.Lock()
	changed := (message == "") != (e.lastError == "")
	e.lastError = message
	e.mu.Unlock()
	switch {
	case changed && message != "":
		d.log.Printf("ledger embeddings: unavailable, similar items fall back to keywords: %s", message)
	case changed:
		d.log.Printf("ledger embeddings: available again")
	}
}

func (d *Daemon) embeddingConfig() (embedding.Config, bool) {
	home, err := os.UserHomeDir()
	if err != nil {
		return embedding.Config{}, false
	}
	config, ok, err := embedding.LoadConfig(home)
	message := ""
	if err != nil {
		message = err.Error()
	}
	e := d.embedder
	if e == nil {
		return embedding.Config{}, false
	}
	e.mu.Lock()
	defer e.mu.Unlock()
	if message != e.configErr && message != "" {
		d.log.Printf("ledger embeddings: %s", message)
	}
	e.configErr = message
	return config, ok
}

// similarToAdd finds the items closest to an add. It holds an agent's add
// whose closest item by meaning reaches the person's threshold until the
// agent confirms it is new; the person's and extensions' adds are never held,
// and neither is an add the keywords alone matched.
func (d *Daemon) similarToAdd(ctx context.Context, req ledger.WorkRequest) ([]ledger.SimilarItem, bool) {
	store := d.ledgerStore()
	query := ledger.SimilarQuery(req.Text, req.Fields)
	var scores map[string]float64
	config, embedded := d.embeddingConfig()
	if embedded {
		callCtx, cancel := context.WithTimeout(ctx, similarQueryDeadline)
		vectors, err := embedding.Client{Config: config, HTTP: d.embedder.http}.Embed(callCtx, []string{query})
		cancel()
		if err == nil {
			scores, err = store.VectorScores(req.ProjectKey, config.Model, vectors[0])
		}
		d.embedder.answered(d, err)
		if err != nil {
			scores = nil
		}
	}
	items, err := store.Similar(req.ProjectKey, query, scores)
	if err != nil {
		d.log.Printf("ledger similar items for an add to %s: %s", req.ProjectKey, err)
		return nil, false
	}
	if scores == nil || req.ConfirmNew || req.SessionID == surface.PersonSessionID || surface.IsExtensionSender(req.SessionID) {
		return items, false
	}
	steps := d.stepsOf(req.ProjectKey, req.Fields.Parent)
	for _, item := range items {
		if item.Similarity >= config.HoldAbove && !steps[item.ID] {
			return items, true
		}
	}
	return items, false
}

// stepsOf is a parent and the steps already under it: a new step is meant to
// resemble them.
func (d *Daemon) stepsOf(projectKey, parent string) map[string]bool {
	if parent == "" {
		return nil
	}
	board, err := d.ledgerStore().Board(projectKey)
	if err != nil {
		return nil
	}
	item, ok := board.WorkItem(parent)
	if !ok {
		return nil
	}
	steps := map[string]bool{item.ID: true}
	for _, child := range item.Children {
		steps[child] = true
	}
	return steps
}

func similarHoldMessage(items []ledger.SimilarItem) string {
	return "Not added: it may repeat items already filed.\n" + ledger.FormatSimilar(items) +
		"If it is new, send the same add again with confirmNew: true and a new clientRequestId if you set one (agenthail ledger add --confirm-new). If it repeats one of these, comment on that item or link to it instead."
}
