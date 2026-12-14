package registry

import (
	"database/sql"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestARegistryFromTheLastReleaseUpgradesAndOpens(t *testing.T) {
	const regenerate = "internal/registry/testdata/release/generate.sh"
	fixtures, err := filepath.Glob(filepath.Join("testdata", "release", "*.sql"))
	if err != nil {
		t.Fatal(err)
	}
	if len(fixtures) != 1 {
		t.Fatalf("testdata/release holds %v; it holds exactly the schema of the last release, written by %s", fixtures, regenerate)
	}
	released, err := os.ReadFile(fixtures[0])
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "registry.db")
	applied := writeReleasedRegistry(t, path, string(released))

	r, err := Open(path)
	if err != nil {
		t.Fatalf("upgrading a registry from %s: %v", filepath.Base(fixtures[0]), err)
	}
	if err := r.Close(); err != nil {
		t.Fatal(err)
	}
	r, err = Open(path)
	if err != nil {
		t.Fatalf("reopening the upgraded registry: %v", err)
	}
	defer r.Close()
	recorded, err := appliedMigrations(r.db)
	if err != nil {
		t.Fatal(err)
	}
	if want := knownMigrationNames(); !slices.Equal(recorded, want) {
		t.Fatalf("upgraded registry records migrations %v, want %v (release had %v)", recorded, want, applied)
	}
	created := openTestRegistry(t)
	if got, want := schemaObjects(t, r.db), schemaObjects(t, created.db); !slices.Equal(got, want) {
		t.Errorf("indexes and triggers after the upgrade differ from a new registry's:\n%s", lineDiff(got, want))
	}
	upgraded, fresh := columnsByTable(t, r.db), columnsByTable(t, created.db)
	for table, columns := range fresh {
		if got := upgraded[table]; !slices.Equal(got, columns) {
			t.Errorf("table %s has columns %v after the upgrade, a new registry has %v", table, got, columns)
		}
	}
	for table := range upgraded {
		if _, ok := fresh[table]; !ok {
			t.Errorf("table %s is left after the upgrade, a new registry has no such table", table)
		}
	}
}

// writeReleasedRegistry builds the registry a release leaves on disk from its
// schema dump, which lists objects by name, so tables go first.
func writeReleasedRegistry(t *testing.T, path, dump string) []string {
	t.Helper()
	header, body, ok := strings.Cut(dump, "\n\n")
	if !ok {
		t.Fatal("the release schema has no header")
	}
	var applied []string
	for _, line := range strings.Split(header, "\n") {
		if name, ok := strings.CutPrefix(line, "-- migration "); ok {
			applied = append(applied, name)
		}
	}
	byKind := map[string][]string{}
	for _, block := range strings.Split(strings.TrimSpace(body), ";\n\n") {
		label, statement, ok := strings.Cut(block, "\n")
		fields := strings.Fields(label)
		if !ok || len(fields) != 3 || fields[0] != "--" {
			t.Fatalf("unreadable release schema block %q", label)
		}
		byKind[fields[1]] = append(byKind[fields[1]], statement)
	}
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	for _, kind := range []string{"table", "index", "view", "trigger"} {
		for _, statement := range byKind[kind] {
			if _, err := db.Exec(statement); err != nil {
				t.Fatalf("release %s: %v\n%s", kind, err, statement)
			}
		}
		delete(byKind, kind)
	}
	if len(byKind) > 0 {
		t.Fatalf("release schema has objects of unknown kinds %v", byKind)
	}
	for _, name := range applied {
		if _, err := db.Exec(`INSERT INTO schema_migrations(name, applied_at_ms) VALUES(?, 1)`, name); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := db.Exec(fmt.Sprintf(`PRAGMA user_version=%d`, schemaVersion)); err != nil {
		t.Fatal(err)
	}
	return applied
}

func columnsByTable(t *testing.T, db queryer) map[string][]string {
	t.Helper()
	rows, err := db.Query(`SELECT m.name, p.name FROM sqlite_master m, pragma_table_info(m.name) p WHERE m.type='table' AND m.name NOT LIKE 'sqlite_%' ORDER BY m.name, p.name`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	columns := map[string][]string{}
	for rows.Next() {
		var table, column string
		if err := rows.Scan(&table, &column); err != nil {
			t.Fatal(err)
		}
		columns[table] = append(columns[table], column)
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return columns
}

func schemaObjects(t *testing.T, db queryer) []string {
	t.Helper()
	rows, err := db.Query(`SELECT type || ' ' || name || ': ' || sql FROM sqlite_master WHERE type IN ('index','trigger') AND sql IS NOT NULL ORDER BY type, name`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var objects []string
	for rows.Next() {
		var object string
		if err := rows.Scan(&object); err != nil {
			t.Fatal(err)
		}
		objects = append(objects, object)
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return objects
}

func lineDiff(got, want []string) string {
	var diff strings.Builder
	for _, line := range got {
		if !slices.Contains(want, line) {
			fmt.Fprintf(&diff, "+ %s\n", line)
		}
	}
	for _, line := range want {
		if !slices.Contains(got, line) {
			fmt.Fprintf(&diff, "- %s\n", line)
		}
	}
	return diff.String()
}
