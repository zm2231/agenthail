package registry

import (
	"path/filepath"
	"strings"
	"testing"
)

func TestLookupsOnPartiallyIndexedColumnsReadTheirIndex(t *testing.T) {
	r, err := Open(filepath.Join(t.TempDir(), "registry.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	from, where, pageArgs := catalogPageSQL(CatalogPageRequest{ParentID: "parent", Scope: "all"}, CatalogListing{})
	for _, read := range []struct {
		name, query, index string
		args               []any
	}{
		{"pending by delivery key", `SELECT id FROM message_queue WHERE ` + pendingByDeliveryKey, "message_queue_delivery_key", []any{"k"}},
		{"child sessions", childSessionsQuery, "sessions_parent", []any{"parent"}},
		{"child sessions page", `SELECT s.id ` + from + ` WHERE ` + where, "sessions_parent", pageArgs},
		{"inbox message", inboxSelect + inboxByUUID, "agent_inbox_message", []any{"i", "u"}},
		{"idle compaction", `SELECT 1 FROM idle_compactions WHERE ` + idleCompactionByQueue, "idle_compactions_queue", []any{1}},
	} {
		plan := strings.Join(queryPlan(t, r, read.query, read.args...), "\n")
		if !strings.Contains(plan, " INDEX "+read.index+" ") {
			t.Errorf("%s does not read %s:\n%s", read.name, read.index, plan)
		}
	}
}
