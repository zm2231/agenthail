package daemon

import (
	"database/sql"
	"errors"
	"net/http"
	"strings"
	"testing"
)

func TestClearingANameThatMovedKeepsTheNewName(t *testing.T) {
	d, reg, _, _, _ := daemonFixture(t)
	handler := dashboardRouter(d)
	if response := serveDashboardRequest(handler, http.MethodPost, "/api/action", `{"action":"alias","sessionId":"from","alias":"new"}`); response.Code != http.StatusOK {
		t.Fatalf("rename status=%d body=%s", response.Code, response.Body.String())
	}
	response := serveDashboardRequest(handler, http.MethodPost, "/api/action", `{"action":"alias","sessionId":"from","alias":"","unalias":"old"}`)
	if response.Code != http.StatusConflict || !strings.Contains(response.Body.String(), "@old no longer names this session; it is @new now") {
		t.Fatalf("stale clear status=%d body=%s", response.Code, response.Body.String())
	}
	if owner, err := reg.LookupAlias("new"); err != nil || owner != "from" {
		t.Fatalf("@new owner=%q err=%v, want it kept", owner, err)
	}
	if response := serveDashboardRequest(handler, http.MethodPost, "/api/action", `{"action":"alias","sessionId":"from","alias":"","unalias":"@new"}`); response.Code != http.StatusOK {
		t.Fatalf("clear status=%d body=%s", response.Code, response.Body.String())
	}
	if _, err := reg.LookupAlias("new"); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("@new still names a session: err=%v", err)
	}
}
