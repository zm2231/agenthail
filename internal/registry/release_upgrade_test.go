package registry

import (
	"database/sql"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

// A machine can skip releases, and a prerelease that was never installed may
// already carry a later schema, so several past releases are upgraded.
const upgradedReleases = 5

func TestARegistryFromARecentReleaseUpgradesAndOpens(t *testing.T) {
	tags := recentReleaseTags(t)
	freshTriggers := schemaTriggers(t, openTestRegistry(t).db)
	for _, tag := range tags {
		t.Run(tag, func(t *testing.T) {
			t.Parallel()
			released, err := exec.Command("git", "show", tag+":internal/registry/testdata/schema.sql").Output()
			if err != nil {
				t.Fatalf("reading the schema of %s: %v", tag, err)
			}
			path := filepath.Join(t.TempDir(), "registry.db")
			applied := writeReleasedRegistry(t, path, string(released))

			r, err := Open(path)
			if err != nil {
				t.Fatalf("upgrading a registry from %s: %v", tag, err)
			}
			if err := r.Close(); err != nil {
				t.Fatal(err)
			}
			r, err = Open(path)
			if err != nil {
				t.Fatalf("reopening the registry upgraded from %s: %v", tag, err)
			}
			defer r.Close()
			recorded, err := appliedMigrations(r.db)
			if err != nil {
				t.Fatal(err)
			}
			if want := knownMigrationNames(); !slices.Equal(recorded, want) {
				t.Fatalf("upgraded registry records migrations %v, want %v (%s had %v)", recorded, want, tag, applied)
			}
			assertSchemaMatchesFreshRegistry(t, r)
			got := schemaTriggers(t, r.db)
			for name, definition := range freshTriggers {
				if got[name] != definition {
					t.Errorf("trigger %s after the upgrade is\n%s\nwant\n%s", name, got[name], definition)
				}
			}
			for name := range got {
				if _, ok := freshTriggers[name]; !ok {
					t.Errorf("trigger %s exists only in the upgraded registry", name)
				}
			}
		})
	}
}

// recentReleaseTags are the newest release tags HEAD contains. CI checks out
// the tags, so there a missing tag is a failure; a local clone without them skips.
func recentReleaseTags(t *testing.T) []string {
	t.Helper()
	out, err := exec.Command("git", "tag", "--merged", "HEAD", "--list", "v*", "--sort=-v:refname").Output()
	tags := strings.Fields(string(out))
	if err == nil && len(tags) >= upgradedReleases {
		return tags[:upgradedReleases]
	}
	why := fmt.Sprintf("%d of the %d v* release tags this test upgrades from are reachable from HEAD; fetch them with git fetch --tags", len(tags), upgradedReleases)
	if err != nil {
		why = fmt.Sprintf("listing release tags: %v", err)
	}
	if os.Getenv("CI") != "" {
		t.Fatal(why + "; the CI checkout needs fetch-depth: 0")
	}
	t.Skip(why)
	return nil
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
	if len(applied) == 0 {
		t.Fatal("the release schema records no migrations, so the registry it leaves cannot be rebuilt from it")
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
	tx, err := db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	for _, kind := range []string{"table", "index", "view", "trigger"} {
		for _, statement := range byKind[kind] {
			if _, err := tx.Exec(statement); err != nil {
				t.Fatalf("release %s: %v\n%s", kind, err, statement)
			}
		}
		delete(byKind, kind)
	}
	if len(byKind) > 0 {
		t.Fatalf("release schema has objects of unknown kinds %v", byKind)
	}
	for _, name := range applied {
		if _, err := tx.Exec(`INSERT INTO schema_migrations(name, applied_at_ms) VALUES(?, 1)`, name); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := tx.Exec(fmt.Sprintf(`PRAGMA user_version=%d`, schemaVersion)); err != nil {
		t.Fatal(err)
	}
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
	return applied
}

func schemaTriggers(t *testing.T, db queryer) map[string]string {
	t.Helper()
	rows, err := db.Query(`SELECT name, sql FROM sqlite_master WHERE type='trigger'`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	triggers := map[string]string{}
	for rows.Next() {
		var name, definition string
		if err := rows.Scan(&name, &definition); err != nil {
			t.Fatal(err)
		}
		triggers[name] = definition
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return triggers
}
