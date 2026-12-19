package daemon

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

func TestLedgerRoutesTakeTheSnapshotProjectID(t *testing.T) {
	_, r, handler := ledgerDaemon(t)
	notes := addLedgerProject(t, r, "p-notes", "")
	widget := addLedgerProject(t, r, "p-widget", "repo:github.com/acme/widget")
	late := addLedgerProject(t, r, "p-late", "")
	notes.session(t, r, "s-notes")
	widget.session(t, r, "s-widget")
	late.session(t, r, "s-late")

	add := func(projectID, sessionID, text string) {
		t.Helper()
		var added ledger.WorkResult
		if code, body := ledgerWrite(t, handler, "/api/v1/ledger/work", ledger.WorkRequest{ProjectKey: projectID, SessionID: sessionID, Action: ledger.WorkAdd, Text: text}, &added); code != http.StatusOK {
			t.Fatalf("adding work to %s: %d %s", projectID, code, body)
		}
	}
	read := func(projectID string) (string, []string) {
		t.Helper()
		page, _ := ledgerGetJSON(t, handler, "/api/v1/ledger?view=work&projectKey="+url.QueryEscape(projectID))
		var texts []string
		items, _ := page["work"].([]any)
		for _, item := range items {
			texts = append(texts, item.(map[string]any)["text"].(string))
		}
		key, _ := page["projectKey"].(string)
		return key, texts
	}

	add("p-notes", "s-notes", "write the notes")
	add("repo:github.com/acme/widget", "s-widget", "build the widget")
	add("p-late", "s-late", "before the repository")
	if _, err := r.SetProjectRepository("p-late", "repo:github.com/acme/late", nil); err != nil {
		t.Fatal(err)
	}
	add("repo:github.com/acme/late", "s-late", "after the repository")

	for _, want := range []struct {
		id, key string
		texts   []string
	}{
		{"p-notes", registry.LedgerProjectKey("p-notes"), []string{"write the notes"}},
		{"repo:github.com/acme/widget", "repo:github.com/acme/widget", []string{"build the widget"}},
		{"repo:github.com/acme/late", registry.LedgerProjectKey("p-late"), []string{"before the repository", "after the repository"}},
		{registry.LedgerProjectKey("p-late"), registry.LedgerProjectKey("p-late"), []string{"before the repository", "after the repository"}},
	} {
		if key, texts := read(want.id); key != want.key || len(texts) != len(want.texts) || texts[0] != want.texts[0] || texts[len(texts)-1] != want.texts[len(want.texts)-1] {
			t.Errorf("reading %s = %s %v, want %s %v", want.id, key, texts, want.key, want.texts)
		}
	}
	if w := ledgerGet(t, handler, "/api/v1/ledger?projectKey=p-nowhere", ""); w.Code != http.StatusNotFound {
		t.Errorf("an id no project is listed under = %d %s", w.Code, w.Body)
	}

	snapshot := ledgerGet(t, handler, "/api/v1/snapshot?sessions=none", "")
	var base struct {
		Projects []struct {
			ID        string `json:"id"`
			LedgerKey string `json:"ledgerKey"`
		} `json:"projects"`
	}
	if err := json.Unmarshal(snapshot.Body.Bytes(), &base); snapshot.Code != http.StatusOK || err != nil {
		t.Fatalf("snapshot %d %v", snapshot.Code, err)
	}
	listed := map[string]string{}
	for _, project := range base.Projects {
		listed[project.ID] = project.LedgerKey
	}
	for id, key := range map[string]string{"p-notes": registry.LedgerProjectKey("p-notes"), "repo:github.com/acme/widget": "repo:github.com/acme/widget", "repo:github.com/acme/late": registry.LedgerProjectKey("p-late")} {
		if listed[id] != key {
			t.Errorf("snapshot project %s has ledgerKey %q, want %q (projects %v)", id, listed[id], key, listed)
		}
	}
}

func TestLedgerRoutesTakeAProjectsNameAndRefuseOneNoLedgerAnswersTo(t *testing.T) {
	_, r, handler := ledgerDaemon(t)
	notes := ledgerProject{dir: t.TempDir()}
	for id, title := range map[string]string{"p-notes": "Notes", "p-twin-a": "Twin", "p-twin-b": "Twin"} {
		dir := t.TempDir()
		if id == "p-notes" {
			dir = notes.dir
		}
		if _, err := r.AddProject(registry.ProjectRecord{ID: id, WorkspaceRoot: dir, Title: title}, ""); err != nil {
			t.Fatal(err)
		}
	}
	notes.session(t, r, "s-notes")

	var added ledger.WorkResult
	if code, body := ledgerWrite(t, handler, "/api/v1/ledger/work", ledger.WorkRequest{ProjectKey: "Notes", SessionID: "s-notes", Action: ledger.WorkAdd, Text: "write the notes"}, &added); code != http.StatusOK {
		t.Fatalf("adding work by the project's name: %d %s", code, body)
	}
	page, _ := ledgerGetJSON(t, handler, "/api/v1/ledger?view=work&projectKey=Notes")
	if items, _ := page["work"].([]any); page["projectKey"] != registry.LedgerProjectKey("p-notes") || len(items) != 1 {
		t.Fatalf("reading by the project's name = %v", page)
	}

	found, _ := ledgerGetJSON(t, handler, "/api/v1/ledger/search?q=notes&project=Notes")
	if items, _ := found["items"].([]any); len(items) != 1 {
		t.Fatalf("searching by the project's name = %v", found)
	}

	refused := func(what string, w *httptest.ResponseRecorder, code int) {
		t.Helper()
		if w.Code != code {
			t.Errorf("%s = %d %s, want %d", what, w.Code, w.Body, code)
		}
		if code == http.StatusNotFound && !strings.Contains(w.Body.String(), "project:\\u003cproject id\\u003e") && !strings.Contains(w.Body.String(), "project:<project id>") {
			t.Errorf("%s refused without the key forms: %s", what, w.Body)
		}
	}
	for named, code := range map[string]int{"Twin": http.StatusBadRequest, "Nowhere": http.StatusNotFound, "project:p-nowhere": http.StatusNotFound, "repo:github.com/acme/nowhere": http.StatusNotFound} {
		for _, target := range []string{"/api/v1/ledger?view=work&projectKey=", "/api/v1/ledger/g2?projectKey=", "/api/v1/ledger/search?q=notes&project="} {
			refused(target+named, ledgerGet(t, handler, target+url.QueryEscape(named), ""), code)
		}
		ownerCode, ownerBody := ledgerWrite(t, handler, "/api/v1/ledger/owner", map[string]string{"projectKey": named, "host": "server"}, nil)
		refused("owner of "+named, &httptest.ResponseRecorder{Code: ownerCode, Body: bytes.NewBufferString(ownerBody)}, code)
	}
}

func TestALinkedProjectsIDReadsTheSurvivorsLedgerAndItsOwnKeyIsRefused(t *testing.T) {
	d, r, handler := ledgerDaemon(t)
	kept, joined := plainFolder(t), plainFolder(t)
	keptID, joinedID := addFolderProject(t, d, kept), addFolderProject(t, d, joined)
	if response := runDashboardAction(t, d, `{"action":"project-link","projectId":"`+joinedID+`","survivor":"`+keptID+`"}`); response.Code != http.StatusOK {
		t.Fatalf("link: %d %s", response.Code, response.Body)
	}
	if err := d.refreshProjectLinks(); err != nil {
		t.Fatal(err)
	}
	store := ledger.NewStore(r.WriteDB(), r.ReadDB())
	if _, err := store.Work(ledger.WorkRequest{ProjectKey: registry.LedgerProjectKey(keptID), SessionID: "s1", Action: ledger.WorkAdd, Text: "keep the notes"}, time.Now()); err != nil {
		t.Fatal(err)
	}

	page, _ := ledgerGetJSON(t, handler, "/api/v1/ledger?view=work&projectKey="+url.QueryEscape(joinedID))
	if items, _ := page["work"].([]any); page["projectKey"] != registry.LedgerProjectKey(keptID) || len(items) != 1 {
		t.Fatalf("reading the joined project by its id = %v, want the survivor's ledger", page)
	}
	if w := ledgerGet(t, handler, "/api/v1/ledger?view=work&projectKey="+url.QueryEscape(registry.LedgerProjectKey(joinedID)), ""); w.Code != http.StatusNotFound {
		t.Fatalf("reading the joined project's own key = %d %s, want it refused", w.Code, w.Body)
	}
}
