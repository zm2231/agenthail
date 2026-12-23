package daemon

import (
	"bytes"
	"database/sql"
	"errors"
	"fmt"
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/testkit"
	_ "modernc.org/sqlite"
)

func TestTheDaemonLogsWhatAnUpgradeSpent(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	store, err := registry.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	var schema int
	if err := store.ReadDB().QueryRow(`PRAGMA user_version`).Scan(&schema); err != nil {
		t.Fatal(err)
	}
	store.Close()
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(fmt.Sprintf(`DROP TABLE schema_migrations; PRAGMA user_version=%d`, schema-1)); err != nil {
		t.Fatal(err)
	}
	db.Close()
	store, err = registry.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	var newest string
	if err := store.ReadDB().QueryRow(`SELECT name FROM schema_migrations ORDER BY name DESC LIMIT 1`).Scan(&newest); err != nil {
		t.Fatal(err)
	}

	var logged bytes.Buffer
	d := New(store, nil)
	d.log = log.New(&logged, "", 0)
	d.SetStartup(time.Now(), time.Now(), 12*time.Millisecond)
	d.logRegistryStartup()
	d.logStarted()
	output := logged.String()
	for _, want := range []string{
		"process launched at ",
		"registry open took 12ms",
		fmt.Sprintf("registry migrated from schema %d to %s: backup ", schema-1, newest),
		", migration ",
		"after launch",
	} {
		if !strings.Contains(output, want) {
			t.Fatalf("log lacks %q:\n%s", want, output)
		}
	}
}

func TestADaemonOnACurrentRegistryLogsNoMigration(t *testing.T) {
	store, err := registry.Open(filepath.Join(t.TempDir(), "registry.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	var logged bytes.Buffer
	d := New(store, nil)
	d.log = log.New(&logged, "", 0)
	d.SetStartup(time.Now(), time.Now(), time.Millisecond)
	d.logRegistryStartup()
	if output := logged.String(); !strings.Contains(output, "registry open took") || strings.Contains(output, "migrated") {
		t.Fatalf("log = %q", output)
	}
}

func TestAStartCompressesTheCopyAnEarlierMigrationLeftPlain(t *testing.T) {
	path := registrytest.Path(t)
	store, err := registry.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	plain := strings.TrimSuffix(path, ".db") + "-before-v7.db"
	if _, err := store.WriteDB().Exec(`VACUUM INTO ?`, plain); err != nil {
		t.Fatal(err)
	}
	runDaemon(t, store)
	testkit.Eventually(t, "the copy is compressed", 15*time.Second, func() bool {
		_, plainErr := os.Stat(plain)
		_, compressedErr := os.Stat(plain + ".zst")
		return errors.Is(plainErr, fs.ErrNotExist) && compressedErr == nil
	})
}
