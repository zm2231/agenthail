package views

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestShowingANameAgainReplacesItAndCountsTheVersion(t *testing.T) {
	store := New(t.TempDir())
	first, err := store.Put("s-1", "sales", "  Sales\nby   month ", 0, []byte("<p>one</p>"))
	if err != nil {
		t.Fatal(err)
	}
	if first.Version != 1 || first.Title != "Sales by month" || first.Height != DefaultHeight {
		t.Fatalf("first=%+v", first)
	}
	second, err := store.Put("s-1", "sales", "", 9000, []byte("<p>two</p>"))
	if err != nil {
		t.Fatal(err)
	}
	if second.Version != 2 || second.Title != "sales" || second.Height != MaxHeight {
		t.Fatalf("second=%+v", second)
	}
	view, html, err := store.Get("s-1", "sales")
	if err != nil || string(html) != "<p>two</p>" || view.Version != 2 {
		t.Fatalf("view=%+v html=%q err=%v", view, html, err)
	}
	if _, _, err := store.Get("s-2", "sales"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("another session reads it: %v", err)
	}
}

func TestRefusesWhatAFrameCannotShow(t *testing.T) {
	store := New(t.TempDir())
	cases := map[string]struct {
		name string
		html string
		want error
	}{
		"bad name":      {"Sales Chart", "<p>x</p>", ErrInvalidName},
		"path name":     {"../x", "<p>x</p>", ErrInvalidName},
		"empty":         {"a", "  \n", ErrEmpty},
		"too large":     {"a", strings.Repeat("x", MaxBytes+1), ErrTooLarge},
		"viewport":      {"a", "<div style='height:100vh'></div>", ErrViewportUnit},
		"dynamic units": {"a", "<style>.x{min-height: 50 dvh}</style>", ErrViewportUnit},
	}
	for label, c := range cases {
		if _, err := store.Put("s", c.name, "", 0, []byte(c.html)); !errors.Is(err, c.want) {
			t.Errorf("%s: err=%v want %v", label, err, c.want)
		}
	}
	for _, ok := range []string{"<!-- 100vh --><p>fine</p>", "<p>vh is a unit</p>", "<div style='width:50vw'></div>"} {
		if _, err := store.Put("s", "ok", "", 0, []byte(ok)); err != nil {
			t.Errorf("%q refused: %v", ok, err)
		}
	}
}

func TestListsNewestFirstAndKeepsABoundedNumber(t *testing.T) {
	store := New(t.TempDir())
	clock := time.Date(2026, 12, 15, 0, 0, 0, 0, time.UTC)
	store.now = func() time.Time { clock = clock.Add(time.Second); return clock }
	for i := range MaxPerSession + 3 {
		if _, err := store.Put("s", fmt.Sprintf("v%d", i), "", 0, []byte("<p>x</p>")); err != nil {
			t.Fatal(err)
		}
		if i == 0 {
			if _, err := store.SetState("s", "v0", []byte(`{"kept":true}`)); err != nil {
				t.Fatal(err)
			}
		}
	}
	all, err := store.List("s")
	if err != nil {
		t.Fatal(err)
	}
	if len(all) != MaxPerSession || all[0].Name != fmt.Sprintf("v%d", MaxPerSession+2) {
		t.Fatalf("listed %d, first %q", len(all), all[0].Name)
	}
	if _, _, err := store.Get("s", "v0"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("the oldest view is kept: %v", err)
	}
	if again, err := store.Put("s", "v0", "", 0, []byte("<p>y</p>")); err != nil || again.Version != 2 {
		t.Fatalf("a pruned view shown again counts on from its old version, so an app holding that one takes the new page: %+v %v", again, err)
	}
	if state, err := store.State("s", "v0"); err != nil || string(state.State) != `{"kept":true}` {
		t.Fatalf("a pruned view shown again lost its state: %+v %v", state, err)
	}
	before, err := store.List("s")
	if err != nil {
		t.Fatal(err)
	}
	for i := range MaxPerSession + 3 {
		if _, err := store.Import("s", fmt.Sprintf("file%d", i), "", fmt.Sprintf("/v/%d.html", i), func() ([]byte, error) { return []byte("<p>f</p>"), nil }); err != nil {
			t.Fatal(err)
		}
	}
	for _, view := range before {
		if _, _, err := store.Get("s", view.Name); err != nil {
			t.Fatalf("pages imported while history is read pruned %s: %v", view.Name, err)
		}
	}
	if _, err := store.Put("s", "after", "", 0, []byte("<p>z</p>")); err != nil {
		t.Fatal(err)
	}
	for i := range MaxPerSession + 3 {
		if _, _, err := store.Get("s", fmt.Sprintf("file%d", i)); err != nil {
			t.Fatalf("a shown view pruned imported file%d: %v", i, err)
		}
	}
	if err := store.Remove("s"); err != nil {
		t.Fatal(err)
	}
	if all, _ := store.List("s"); len(all) != 0 {
		t.Fatalf("after remove: %d", len(all))
	}
}

func TestAFileIsNamedByItsPathAndANewVersionNeedsNewContent(t *testing.T) {
	for path, want := range map[string]string{"/v/Latency by Route.html": "latency-by-route-", "/v/__.html": "visual-", "/v/" + strings.Repeat("a", 80) + ".html": strings.Repeat("a", 51) + "-"} {
		if got := NameFor(path); !strings.HasPrefix(got, want) || len(got) != len(want)+12 || !ValidName(got) {
			t.Errorf("NameFor(%q) = %q", path, got)
		}
	}
	if NameFor("/tmp/4069/report.html") == NameFor("/tmp/4684/report.html") {
		t.Error("two files of one name share a view")
	}
	store := New(t.TempDir())
	load := func(title, html string) View {
		t.Helper()
		view, err := store.Import("s", "p", title, "/v/p.html", func() ([]byte, error) { return []byte(html), nil })
		if err != nil {
			t.Fatal(err)
		}
		return view
	}
	if first, again := load("P", "<p>1</p>"), load("P", "<p>1</p>"); first.Version != 1 || again.Version != 1 {
		t.Fatalf("the same content made versions %d %d", first.Version, again.Version)
	}
	if changed := load("P", "<p>2</p>"); changed.Version != 2 {
		t.Fatalf("same-size new content kept version %d", changed.Version)
	}
	if retitled := load("Q", "<p>2</p>"); retitled.Version != 3 || retitled.Title != "Q" {
		t.Fatalf("a new title: %+v", retitled)
	}
	if _, err := store.Import("s", "p", "P", "/w/p.html", func() ([]byte, error) { return []byte("<p>other</p>"), nil }); !errors.Is(err, ErrNameTaken) {
		t.Fatalf("another file took the view: %v", err)
	}
	first, err := store.SetState("s", "p", []byte(`{"a":1}`))
	if err != nil {
		t.Fatal(err)
	}
	cleared, err := store.SetState("s", "p", []byte(`null`))
	if err != nil || cleared.Rev <= first.Rev {
		t.Fatalf("clearing: rev %d after %d, %v", cleared.Rev, first.Rev, err)
	}
	if err := store.Remove("s"); err != nil {
		t.Fatal(err)
	}
	if state, err := store.State("s", "p"); err != nil || string(state.State) != "null" || state.Rev != 0 {
		t.Fatalf("state after removal %+v %v", state, err)
	}
	load("P", "<p>again</p>")
	if made, err := store.State("s", "p"); err != nil || string(made.State) != "null" || made.Rev <= cleared.Rev {
		t.Fatalf("a view made again starts after every state the old one had, so no copy keeps that: %+v after %d, %v", made, cleared.Rev, err)
	}
	if again, err := store.SetState("s", "p", []byte(`{"b":1}`)); err != nil || again.Rev <= cleared.Rev {
		t.Fatalf("a view made again counts on from the old revisions: %d after %d, %v", again.Rev, cleared.Rev, err)
	}
}

func TestAPinnedVersionStaysReadableThroughNewVersionsAndPruning(t *testing.T) {
	store := New(t.TempDir())
	clock := time.Date(2026, 12, 17, 0, 0, 0, 0, time.UTC)
	store.now = func() time.Time { clock = clock.Add(time.Second); return clock }
	if _, err := store.Put("s", "scope", "Scope", 0, []byte("<p>v1</p>")); err != nil {
		t.Fatal(err)
	}
	if err := store.MarkLive("s", "scope", 0); err != nil {
		t.Fatal(err)
	}
	pinned, err := store.Pin("s", "scope", 0, "decision-1")
	if err != nil || pinned.Version != 1 || !pinned.Live {
		t.Fatalf("pinned %+v %v", pinned, err)
	}
	if _, err := store.Pin("s", "scope", 1, "decision-2"); err != nil {
		t.Fatal(err)
	}
	if _, err := store.Put("s", "scope", "Scope", 0, []byte("<p>v2</p>")); err != nil {
		t.Fatal(err)
	}
	if current, html, err := store.Get("s", "scope"); err != nil || current.Version != 2 || current.Live || string(html) != "<p>v2</p>" {
		t.Fatalf("current %+v %q %v", current, html, err)
	}
	if _, err := store.Pin("s", "scope", 0, "decision-4"); err != nil {
		t.Fatal(err)
	}
	if err := store.MarkLive("s", "scope", 1); err != nil {
		t.Fatal(err)
	}
	if current, _, _ := store.Get("s", "scope"); current.Live {
		t.Fatal("a data call from the version 1 page marked version 2 live")
	}
	if err := os.WriteFile(filepath.Join(store.dir("s"), "scope.v2.html"), []byte("<p>v2 as approved</p>"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := store.Pin("s", "scope", 0, "decision-5"); err != nil {
		t.Fatal(err)
	}
	if _, html, _ := store.GetVersion("s", "scope", 2); string(html) != "<p>v2 as approved</p>" {
		t.Fatalf("pinning the current version again rewrote the kept copy: %q", html)
	}
	if err := store.Unpin("s", "scope", 2, "decision-4"); err != nil {
		t.Fatal(err)
	}
	if err := store.Unpin("s", "scope", 2, "decision-5"); err != nil {
		t.Fatal(err)
	}
	if old, html, err := store.GetVersion("s", "scope", 1); err != nil || old.Version != 1 || !old.Live || string(html) != "<p>v1</p>" {
		t.Fatalf("pinned v1 %+v %q %v", old, html, err)
	}
	if _, _, err := store.GetVersion("s", "scope", 3); !errors.Is(err, ErrNotFound) {
		t.Fatalf("a version never made: %v", err)
	}
	if _, err := store.Pin("s", "scope", 7, "decision-3"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("pinned a version that isn't kept: %v", err)
	}
	if _, err := store.Pin("s", "scope", 0, " "); !errors.Is(err, ErrNoHolder) {
		t.Fatalf("a pin with no holder: %v", err)
	}
	for i := range MaxPerSession + 1 {
		if _, err := store.Put("s", fmt.Sprintf("other%d", i), "", 0, []byte("<p>x</p>")); err != nil {
			t.Fatal(err)
		}
	}
	if _, _, err := store.Get("s", "scope"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("the unpinned current page outlived pruning: %v", err)
	}
	if _, html, err := store.GetVersion("s", "scope", 1); err != nil || string(html) != "<p>v1</p>" {
		t.Fatalf("pruning took a pinned version: %q %v", html, err)
	}
	if !store.Has("s", "scope") {
		t.Fatal("a view known only by a pinned version doesn't exist for its page's calls")
	}
	if _, err := store.SetState("s", "scope", []byte(`{"a":1}`)); err != nil {
		t.Fatalf("a pinned page can't save its state after pruning: %v", err)
	}
	if err := store.Unpin("s", "scope", 1, "decision-1"); err != nil {
		t.Fatal(err)
	}
	if _, _, err := store.GetVersion("s", "scope", 1); err != nil {
		t.Fatalf("a version another holder still pins was dropped: %v", err)
	}
	if err := store.Unpin("s", "scope", 1, "decision-2"); err != nil {
		t.Fatal(err)
	}
	if _, _, err := store.GetVersion("s", "scope", 1); !errors.Is(err, ErrNotFound) {
		t.Fatalf("a version no one pins is kept: %v", err)
	}
	if all, _ := store.List("s"); len(all) != MaxPerSession {
		t.Fatalf("kept copies are listed as views: %d", len(all))
	}
}
