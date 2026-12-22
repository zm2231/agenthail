package registry

import (
	"context"
	"database/sql"
	"errors"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func registryAtSchema(t *testing.T, path string, schema int) {
	t.Helper()
	r, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	if err := r.RecordObservedSession(surface.Session{ID: "kept", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Name: "kept"}); err != nil {
		t.Fatal(err)
	}
	if schema < schemaVersion {
		if _, err := r.db.Exec(`DROP TABLE schema_migrations`); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := r.db.Exec(`PRAGMA user_version=` + strconv.Itoa(schema)); err != nil {
		t.Fatal(err)
	}
}

func TestAMigrationKeepsACopyOfTheRegistryFromBeforeIt(t *testing.T) {
	for _, mode := range []string{"wal", "delete"} {
		t.Run(mode, func(t *testing.T) { migrationKeepsACopy(t, mode) })
	}
}

func migrationKeepsACopy(t *testing.T, journal string) {
	dir := t.TempDir()
	path := filepath.Join(dir, "registry.db")
	registryAtSchema(t, path, schemaVersion-1)
	plain, err := connect(path)
	if err != nil {
		t.Fatal(err)
	}
	var mode string
	if err := plain.db.QueryRow(`PRAGMA journal_mode=` + journal).Scan(&mode); err != nil || mode != journal {
		t.Fatalf("journal_mode=%q err=%v", mode, err)
	}
	plain.Close()
	for _, old := range []int{schemaVersion - 3, schemaVersion - 2} {
		if err := os.WriteFile(migrationBackupPath(path, schemaBackupKey(old)), []byte("old"), 0600); err != nil {
			t.Fatal(err)
		}
	}
	r, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	r.Close()

	kept := migrationBackupPath(path, schemaBackupKey(schemaVersion))
	info, err := os.Stat(kept)
	if err != nil || info.Mode().Perm() != 0600 {
		t.Fatalf("backup %s: err=%v mode=%v", kept, err, info.Mode().Perm())
	}
	backup := plainCopyOfBackup(t, path, schemaBackupKey(schemaVersion))
	if got := schemaOf(backup); got != schemaVersion-1 {
		t.Fatalf("backup schema=%d, want %d", got, schemaVersion-1)
	}
	copied, err := Open(backup)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := copied.Session("kept"); err != nil {
		t.Fatalf("the backup lost the registry's data: %v", err)
	}
	copied.Close()
	if got := migrationBackups(path); len(got) != 2 || got[0] != schemaBackupKey(schemaVersion) || got[1] != schemaBackupKey(schemaVersion-2) {
		t.Fatalf("kept backups for schemas %v, want the newest two", got)
	}
	if _, err := os.Stat(migrationBackupPath(path, schemaBackupKey(schemaVersion)) + ".tmp"); !os.IsNotExist(err) {
		t.Fatalf("the temporary copy was left behind: %v", err)
	}
}

func TestABackupHoldsWhatIsStillInTheWALAndStandsAlone(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "registry.db")
	r, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	holder, err := connect(path)
	if err != nil {
		t.Fatal(err)
	}
	defer holder.Close()
	var ignored int
	if err := holder.read.QueryRow(`SELECT count(*) FROM sqlite_master`).Scan(&ignored); err != nil {
		t.Fatal(err)
	}
	if err := r.RecordObservedSession(surface.Session{ID: "in-wal", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Name: "in-wal"}); err != nil {
		t.Fatal(err)
	}
	if _, err := r.db.Exec(`DROP TABLE schema_migrations; PRAGMA user_version=` + strconv.Itoa(schemaVersion-1)); err != nil {
		t.Fatal(err)
	}
	r.Close()
	if info, err := os.Stat(path + "-wal"); err != nil || info.Size() == 0 {
		t.Fatalf("the fixture must leave its rows in the WAL: %v", err)
	}

	migrated, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	timing, recorded := migrated.Migration()
	migrated.Close()
	if !recorded || timing.From != "schema 126" || timing.To != currentLevel().String() || timing.Backup <= 0 || timing.Migrate <= 0 {
		t.Fatalf("migration timing = %+v, %v", timing, recorded)
	}

	backup := plainCopyOfBackup(t, path, schemaBackupKey(schemaVersion))
	header := make([]byte, 20)
	file, err := os.Open(backup)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := file.Read(header); err != nil {
		t.Fatal(err)
	}
	file.Close()
	if header[18] != 1 || header[19] != 1 {
		t.Fatalf("the copy's journal format is %d/%d; a copy in WAL mode is not one self-contained file", header[18], header[19])
	}
	if entries, _ := filepath.Glob(backup + "*"); len(entries) != 1 {
		t.Fatalf("files beside the copy: %v", entries)
	}
	alone := filepath.Join(t.TempDir(), "restored.db")
	data, err := os.ReadFile(backup)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(alone, data, 0600); err != nil {
		t.Fatal(err)
	}
	restored, err := Open(alone)
	if err != nil {
		t.Fatal(err)
	}
	defer restored.Close()
	if _, err := restored.Session("in-wal"); err != nil {
		t.Fatalf("the copy lost a row that was still in the WAL: %v", err)
	}
	var integrity string
	if err := restored.read.QueryRow(`PRAGMA integrity_check`).Scan(&integrity); err != nil || integrity != "ok" {
		t.Fatalf("integrity_check = %q, %v", integrity, err)
	}
}

func TestABackupWorksInADirectoryWithAnOddName(t *testing.T) {
	dir := filepath.Join(t.TempDir(), `home odd" it's $HOME back\slash -n %41 #1`)
	if err := os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, "registry.db")
	registryAtSchema(t, path, schemaVersion-1)
	r, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	for _, compressed := range []bool{false, true} {
		if compressed {
			compressBackupsOf(t, path)
		}
		if got := backupSchema(existingMigrationBackup(path, schemaBackupKey(schemaVersion))); got != schemaVersion-1 {
			t.Fatalf("compressed=%v: backup schema=%d, want %d", compressed, got, schemaVersion-1)
		}
	}
}

func TestAFailedPageCopyReportsItsError(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	registryAtSchema(t, path, schemaVersion-1)
	holder, err := connect(path)
	if err != nil {
		t.Fatal(err)
	}
	defer holder.Close()
	var mode string
	if err := holder.db.QueryRow(`PRAGMA journal_mode=DELETE`).Scan(&mode); err != nil || mode != "delete" {
		t.Fatalf("journal_mode=%q err=%v", mode, err)
	}
	conn, err := holder.db.raw.Conn(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if _, err := conn.ExecContext(context.Background(), `BEGIN EXCLUSIVE`); err != nil {
		t.Fatal(err)
	}
	defer conn.ExecContext(context.Background(), `ROLLBACK`)
	source, err := sql.Open("sqlite", path+"?_pragma=busy_timeout(0)")
	if err != nil {
		t.Fatal(err)
	}
	defer source.Close()
	if err := copyPages(source, path+".copy"); err == nil {
		t.Fatal("a copy of a locked registry reported success")
	}
}

// An open during a migration waits on busy_timeout (15 s), which the page copy stays well under.
func TestAnOpenDuringAMigrationWaitsAndSucceeds(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	registryAtSchema(t, path, schemaVersion-1)
	migrating, err := connect(path)
	if err != nil {
		t.Fatal(err)
	}
	defer migrating.Close()
	tx, err := migrating.db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	type result struct {
		registry *Registry
		err      error
	}
	opened := make(chan result, 1)
	go func() {
		r, err := Open(path)
		opened <- result{r, err}
	}()
	if err := migrating.backUpBeforeMigration(schemaVersion-1, schemaBackupKey(schemaVersion)); err != nil {
		t.Fatal(err)
	}
	select {
	case got := <-opened:
		t.Fatalf("an open finished while the migration held the lock: %v", got.err)
	case <-time.After(200 * time.Millisecond):
	}
	if err := migrating.upgradeTx(tx, Level{Schema: schemaVersion - 1}, false); err != nil {
		t.Fatal(err)
	}
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
	got := <-opened
	if got.err != nil {
		t.Fatalf("an open during a migration failed: %v", got.err)
	}
	defer got.registry.Close()
	if _, migrated := got.registry.Migration(); migrated {
		t.Fatal("the open that waited did not migrate, so it has no migration to report")
	}
	if schema := schemaOf(path); schema != schemaVersion {
		t.Fatalf("schema = %d", schema)
	}
}

func TestARegistryThatCannotBeBackedUpIsNotMigrated(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "registry.db")
	registryAtSchema(t, path, schemaVersion-1)
	blocked := migrationBackupPath(path, schemaBackupKey(schemaVersion))
	if err := os.MkdirAll(filepath.Join(blocked, "occupied"), 0700); err != nil {
		t.Fatal(err)
	}
	r, err := Open(path)
	if err == nil {
		r.Close()
		t.Fatal("a registry whose backup failed was migrated")
	}
	if !strings.Contains(err.Error(), "back up the registry") {
		t.Fatalf("err=%v, want it to name the backup", err)
	}
	if got := schemaOf(path); got != schemaVersion-1 {
		t.Fatalf("schema=%d after a failed backup, want %d", got, schemaVersion-1)
	}
}

func TestANewerSchemaRefusalNamesTheCopyFromBeforeItAndHowToRestoreIt(t *testing.T) {
	dir := filepath.Join(t.TempDir(), `home odd" it's $HOME back\slash -n`)
	if err := os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, "registry.db")
	registryAtSchema(t, path, schemaVersion)
	newer := schemaVersion + 1
	plain, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := plain.db.Exec(`VACUUM INTO ?`, migrationBackupPath(path, schemaBackupKey(newer))); err != nil {
		t.Fatal(err)
	}
	if _, err := plain.db.Exec(`PRAGMA user_version=` + strconv.Itoa(newer)); err != nil {
		t.Fatal(err)
	}
	plain.Close()

	_, err = Open(path)
	var refused *NewerSchemaError
	if !errors.As(err, &refused) || refused.Backup != migrationBackupPath(path, schemaBackupKey(newer)) || refused.BackupSchema != schemaVersion {
		t.Fatalf("err=%v, want a refusal naming the backup", err)
	}
	if want := "agenthail daemon stop; agenthail registry restore v" + strconv.Itoa(newer) + "; agenthail daemon start"; !strings.HasSuffix(err.Error(), want) {
		t.Fatalf("err=%v, want it to end %q", err, want)
	}
	if _, err := restoreMigrationBackup(path, schemaBackupKey(newer)); err != nil {
		t.Fatal(err)
	}
	restored, err := Open(path)
	if err != nil {
		t.Fatalf("after the restore: %v", err)
	}
	defer restored.Close()
	if _, err := restored.Session("kept"); err != nil {
		t.Fatalf("the restored registry lost its data: %v", err)
	}
	if got := schemaOf(filepath.Join(dir, "registry-v"+strconv.Itoa(newer)+".db")); got != newer {
		t.Fatalf("the newer registry was not set aside: schema %d", got)
	}
}

func TestANewerSchemaRefusalNamesNoCopyThisBuildCannotRead(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	registryAtSchema(t, path, schemaVersion+2)
	registryAtSchemaCopy(t, path, migrationBackupPath(path, schemaBackupKey(schemaVersion+2)), schemaVersion+1)
	_, err := Open(path)
	var refused *NewerSchemaError
	if !errors.As(err, &refused) || refused.Backup != "" || strings.Contains(err.Error(), "daemon stop") {
		t.Fatalf("err=%v, want the plain refusal", err)
	}
}

func registryAtSchemaCopy(t *testing.T, from, to string, schema int) {
	t.Helper()
	db, err := connect(from)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if _, err := db.db.Exec(`VACUUM INTO ?`, to); err != nil {
		t.Fatal(err)
	}
	copied, err := connect(to)
	if err != nil {
		t.Fatal(err)
	}
	defer copied.Close()
	if _, err := copied.db.Exec(`PRAGMA user_version=` + strconv.Itoa(schema)); err != nil {
		t.Fatal(err)
	}
}

func TestADevelopmentBuildCreatesButDoesNotUpgradeTheDefaultRegistry(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	r, err := OpenDefault(context.Background(), false)
	if err != nil {
		t.Fatalf("a development build could not create a registry in a scratch HOME: %v", err)
	}
	r.Close()
	path := filepath.Join(home, ".agenthail", "registry.db")
	registryAtSchemaCopy(t, path, path+".rewound", schemaVersion-1)
	if err := os.Rename(path+".rewound", path); err != nil {
		t.Fatal(err)
	}
	os.Remove(path + "-wal")
	os.Remove(path + "-shm")

	_, err = OpenDefault(context.Background(), false)
	var refused *DevUpgradeError
	if !errors.As(err, &refused) || !strings.Contains(err.Error(), "scratch HOME") || !strings.Contains(err.Error(), "AGENTHAIL_ALLOW_DEV_MIGRATION=1") {
		t.Fatalf("err=%v, want the development build refusal", err)
	}
	if got := schemaOf(path); got != schemaVersion-1 {
		t.Fatalf("schema=%d after the refusal, want %d", got, schemaVersion-1)
	}
	if backups := migrationBackups(path); len(backups) != 0 {
		t.Fatalf("a refused upgrade left backups %v", backups)
	}
	r, err = OpenDefault(context.Background(), true)
	if err != nil {
		t.Fatalf("an allowed upgrade: %v", err)
	}
	r.Close()
	if got := schemaOf(path); got != schemaVersion {
		t.Fatalf("schema=%d after an allowed upgrade", got)
	}
}
