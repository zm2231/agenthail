package ledger_test

import (
	"fmt"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
)

func TestARepeatFindsAClosedItemWhoseOwnTitleSaysSomethingElse(t *testing.T) {
	s := newStore(t)
	now := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	original := workAt(t, s, now, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Harness shutdown test flakes under load"})
	workAt(t, s, now, ledger.WorkRequest{Action: ledger.WorkComment, ItemID: original, Text: "Root cause: the helper frees a reserved listener port and rebinds it later; another process takes the port in between"})
	workAt(t, s, now, ledger.WorkRequest{Action: ledger.WorkClose, ItemID: original, Reason: "wontfix: the harness is retired"})
	workAt(t, s, now, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Theme colors drift in dark mode"})

	items, err := s.Similar(project, ledger.SimilarQuery("Test daemon loses its listener port when another process rebinds it", ledger.WorkFields{}), nil)
	if err != nil {
		t.Fatal(err)
	}
	if len(items) != 1 || items[0].ID != original || items[0].State != ledger.WorkClosed || items[0].Reason != "wontfix: the harness is retired" {
		t.Fatalf("similar = %+v, want only the closed harness item with its reason", items)
	}
}

func TestAnItemIsEmbeddedAgainWhenItsTextChanges(t *testing.T) {
	s := newStore(t)
	now := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	item := workAt(t, s, now, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Search misses closed items"})
	workAt(t, s, now, ledger.WorkRequest{Action: ledger.WorkComment, ItemID: item, Text: "only open ones match"})

	parts, err := s.SyncVectors(project, "m1", 10)
	if err != nil || len(parts) != 2 {
		t.Fatalf("unembedded = %+v, %v; want the text and the comment", parts, err)
	}
	vectors := [][]float32{{1, 0}, {0, 1}}
	if parts[0].Part != "text" {
		vectors[0], vectors[1] = vectors[1], vectors[0]
	}
	if err := s.SaveVectors(project, "m1", parts, vectors); err != nil {
		t.Fatal(err)
	}
	if parts, _ := s.SyncVectors(project, "m1", 10); len(parts) != 0 {
		t.Fatalf("unembedded after saving = %+v", parts)
	}
	scores, err := s.VectorScores(project, "m1", []float32{0.6, 0.8})
	if err != nil || scores[item] < 0.79 || scores[item] > 0.81 {
		t.Fatalf("scores = %v, %v; want the comment's 0.8, the best of the item's texts", scores, err)
	}

	description := "Closed and done items are left out"
	workAt(t, s, now, ledger.WorkRequest{Action: ledger.WorkEdit, ItemID: item, Change: ledger.WorkChange{Description: &description}})
	if parts, _ := s.SyncVectors(project, "m1", 10); len(parts) != 1 || parts[0].Part != "text" {
		t.Fatalf("unembedded after an edit = %+v, want the changed text only", parts)
	}
	if scores, _ := s.VectorScores(project, "m1", []float32{1, 0}); scores[item] > 0.01 {
		t.Fatalf("scores after an edit = %v, want the vector of the old text unused", scores)
	}
	if parts, _ := s.SyncVectors(project, "m2", 10); len(parts) != 2 {
		t.Fatalf("unembedded for another model = %+v, want every text", parts)
	}
	if parts, _ := s.SyncVectors(project, "m2", 1); len(parts) != 1 {
		t.Fatalf("unembedded with a limit of 1 = %+v", parts)
	}
}

func TestAReopenedItemNoLongerMatchesOnTheReasonItWasClosedWith(t *testing.T) {
	s := newStore(t)
	now := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	item := workAt(t, s, now, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Export drops the header row"})
	workAt(t, s, now, ledger.WorkRequest{Action: ledger.WorkClose, ItemID: item, Reason: "wontfix: spreadsheets are going away"})
	parts, err := s.SyncVectors(project, "m1", 10)
	if err != nil || len(parts) != 2 {
		t.Fatalf("unembedded = %+v, %v; want the text and the close reason", parts, err)
	}
	vectors := [][]float32{{1, 0}, {0, 1}}
	if parts[0].Part != "text" {
		vectors[0], vectors[1] = vectors[1], vectors[0]
	}
	if err := s.SaveVectors(project, "m1", parts, vectors); err != nil {
		t.Fatal(err)
	}
	if scores, _ := s.VectorScores(project, "m1", []float32{0, 1}); scores[item] < 0.99 {
		t.Fatalf("scores while closed = %v, want the reason to match", scores)
	}

	workAt(t, s, now, ledger.WorkRequest{Action: ledger.WorkReopen, ItemID: item})
	if scores, _ := s.VectorScores(project, "m1", []float32{0, 1}); scores[item] > 0.01 {
		t.Fatalf("scores after reopening = %v, want the old reason gone", scores)
	}
	if parts, _ := s.SyncVectors(project, "m1", 10); len(parts) != 0 {
		t.Fatalf("unembedded after reopening = %+v", parts)
	}
}

func TestTheEvalIgnoresATitleEditedInTheSecondTheRepeatWasFiled(t *testing.T) {
	s := newStore(t)
	second := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	original := workAt(t, s, second, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Uploads stall on a slow link"})
	repeat := workAt(t, s, second, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Large attachments time out"})
	title := "Large attachments time out on a slow link"
	workAt(t, s, second, ledger.WorkRequest{Action: ledger.WorkEdit, ItemID: original, Change: ledger.WorkChange{Text: &title}})
	board, err := s.Board(project)
	if err != nil {
		t.Fatal(err)
	}
	if shown := ledger.SimilarAsOf(board.WorkItems(), repeat, nil, ledger.SimilarLimit); len(shown) != 0 {
		t.Fatalf("shown = %+v; the title that shares its words was edited after the repeat was filed", shown)
	}
}

func TestTheEvalSeesEachItemAsItStoodWhenTheRepeatWasFiled(t *testing.T) {
	s := newStore(t)
	day := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	original := workAt(t, s, day, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Uploads stall on a slow link"})
	repeat := workAt(t, s, day.Add(time.Hour), ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Large attachments time out"})
	workAt(t, s, day.Add(2*time.Hour), ledger.WorkRequest{Action: ledger.WorkComment, ItemID: original, Text: "large attachments time out too"})
	workAt(t, s, day.Add(3*time.Hour), ledger.WorkRequest{Action: ledger.WorkClose, ItemID: original, Reason: "duplicate of " + repeat})
	title := "Large attachments time out on a slow link"
	workAt(t, s, day.Add(4*time.Hour), ledger.WorkRequest{Action: ledger.WorkEdit, ItemID: original, Change: ledger.WorkChange{Text: &title}})
	board, err := s.Board(project)
	if err != nil {
		t.Fatal(err)
	}
	items := board.WorkItems()

	cases := ledger.DuplicateCases(items)
	if len(cases) != 1 || cases[0].ItemID != repeat || len(cases[0].Originals) != 1 || cases[0].Originals[0] != original {
		t.Fatalf("cases = %+v, want the later-filed item as the repeat of the earlier", cases)
	}
	if shown := ledger.SimilarAsOf(items, repeat, nil, ledger.SimilarLimit); len(shown) != 0 {
		t.Fatalf("shown = %+v; the comment and title that share its words came after it was filed", shown)
	}
}

func TestVectorsOfItemsThatAreGoneAreDropped(t *testing.T) {
	db := openTestDB(t)
	s := ledger.NewCachedStore(db, db)
	now := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	kept := workAt(t, s, now, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Keep this one"})
	var parts []ledger.VectorPart
	var vectors [][]float32
	for i := range 300 {
		parts = append(parts, ledger.VectorPart{ItemID: fmt.Sprintf("gone-%d", i), Part: "text", Text: "gone"})
		vectors = append(vectors, []float32{1, 0})
	}
	if err := s.SaveVectors(project, "m1", parts, vectors); err != nil {
		t.Fatal(err)
	}
	missing, err := s.SyncVectors(project, "m1", 10)
	if err != nil || len(missing) != 1 || missing[0].ItemID != kept {
		t.Fatalf("missing = %+v, %v; want only the kept item's text", missing, err)
	}
	var rows int
	if err := db.QueryRow(`SELECT COUNT(*) FROM ledger_vectors`).Scan(&rows); err != nil || rows != 0 {
		t.Fatalf("stored vectors = %d, %v; want every vector of a gone item dropped", rows, err)
	}
}
