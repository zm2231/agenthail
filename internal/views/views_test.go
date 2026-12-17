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
	if err := store.Remove("s"); err != nil {
		t.Fatal(err)
	}
	if all, _ := store.List("s"); len(all) != 0 {
		t.Fatalf("after remove: %d", len(all))
	}
}

func TestAFileIsNamedAfterItselfAndReadAgainOnlyWhenItChanges(t *testing.T) {
	for path, want := range map[string]string{"/v/Latency by Route.html": "latency-by-route-", "/v/__.html": "visual-", "/v/" + strings.Repeat("a", 80) + ".html": strings.Repeat("a", 57) + "-"} {
		if got := NameFor(path); !strings.HasPrefix(got, want) || len(got) != len(want)+6 || !ValidName(got) {
			t.Errorf("NameFor(%q) = %q", path, got)
		}
	}
	if NameFor("/a/report.html") == NameFor("/b/report.html") {
		t.Error("two files of one name share a view")
	}
	store := New(t.TempDir())
	now := time.Now().Add(time.Hour)
	store.now = func() time.Time { return now }
	page := filepath.Join(t.TempDir(), "p.html")
	if err := os.WriteFile(page, []byte("<p>1</p>"), 0o600); err != nil {
		t.Fatal(err)
	}
	reads := 0
	load := func() View {
		t.Helper()
		info, err := os.Stat(page)
		if err != nil {
			t.Fatal(err)
		}
		view, err := store.Import("s", "p", "P", page, info, func() ([]byte, error) { reads++; return os.ReadFile(page) })
		if err != nil {
			t.Fatal(err)
		}
		return view
	}
	if first, again := load(), load(); first.Version != 1 || again.Version != 1 || reads != 1 {
		t.Fatalf("versions %d %d after %d reads", first.Version, again.Version, reads)
	}
	if err := os.WriteFile(page, []byte("<p>two</p>"), 0o600); err != nil {
		t.Fatal(err)
	}
	if changed := load(); changed.Version != 2 || reads != 2 {
		t.Fatalf("version %d after %d reads", changed.Version, reads)
	}
	info, _ := os.Stat(page)
	now = info.ModTime().Add(time.Second)
	if err := os.WriteFile(page, []byte("<p>2wo</p>"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(page, info.ModTime(), info.ModTime()); err != nil {
		t.Fatal(err)
	}
	if fresh := load(); fresh.Version != 3 || reads != 3 {
		t.Fatalf("a same-size rewrite within the settle time: version %d after %d reads", fresh.Version, reads)
	}
	if unchanged := load(); unchanged.Version != 3 || reads != 4 {
		t.Fatalf("an unsettled file read again with the same content: version %d after %d reads", unchanged.Version, reads)
	}
	now = info.ModTime().Add(time.Minute)
	if settled := load(); settled.Version != 3 || reads != 4 {
		t.Fatalf("a settled file: version %d after %d reads", settled.Version, reads)
	}
	if err := store.SetState("s", "p", []byte(`{"a":1}`)); err != nil {
		t.Fatal(err)
	}
	if err := store.Remove("s"); err != nil {
		t.Fatal(err)
	}
	if state, err := store.State("s", "p"); err != nil || string(state) != "null" {
		t.Fatalf("state after removal %q %v", state, err)
	}
}
