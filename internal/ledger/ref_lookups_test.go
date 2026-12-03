package ledger

import (
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/registry/registrytest"
)

func TestLookupsByRefOrOriginReadTheirIndex(t *testing.T) {
	db := openRegistry(t, registrytest.Path(t)).ReadDB()
	for _, read := range []struct {
		name, query, index string
		args               []any
	}{
		{"event by ref", `SELECT seq FROM ledger_events WHERE ` + byRef, "ledger_events_ref", []any{"p", "r"}},
		{"utterance by ref", `SELECT seq FROM ledger_events WHERE type=? AND ` + byRef, "ledger_events_ref", []any{string(EventUtterance), "p", "r"}},
		{"event by origin", `SELECT seq FROM ledger_events WHERE ` + byOrigin, "ledger_events_origin", []any{"p", "h", 1}},
		{"attached elsewhere", attachedElsewhereAllQuery, "ledger_events_ref", []any{"p", string(EventUtterance), string(EventAttach), "p"}},
		{"unchecked hook capture", uncheckedHookCaptureQuery, "ledger_events_ref", []any{string(EventUtterance), "x%", "hook", "s", "re:"}},
		{"local provisional", localProvisionalSinceQuery, "ledger_events_ref", []any{"p", string(EventUtterance), "2026-01-01T00:00:00Z", "unfiled:"}},
	} {
		plan := queryPlan(t, db, read.query, read.args...)
		if !strings.Contains(plan, " INDEX "+read.index+" ") {
			t.Errorf("%s does not read %s:\n%s", read.name, read.index, plan)
		}
	}
}

func queryPlan(t *testing.T, db querier, query string, args ...any) string {
	t.Helper()
	rows, err := db.Query(`EXPLAIN QUERY PLAN `+query, args...)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var steps []string
	for rows.Next() {
		var id, parent, unused int
		var detail string
		if err := rows.Scan(&id, &parent, &unused, &detail); err != nil {
			t.Fatal(err)
		}
		steps = append(steps, detail)
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return strings.Join(steps, "\n")
}
