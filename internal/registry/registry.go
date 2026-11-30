package registry

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/deliverypolicy"
	_ "modernc.org/sqlite"
)

type Registry struct {
	db              *writeDB
	read            *sql.DB
	callers         *sql.DB
	followers       *sql.DB
	openLock        *os.File
	path            string
	now             func() time.Time
	busyPolicy      func() deliverypolicy.Mode
	retiredCounts   catalogRetiredCache
	retiredProjects catalogRetiredProjectsCache
	seen            *stampQueue[string, string]
	credentialUse   *stampQueue[string, int64]
	retryBackoff    time.Duration
	migration       *MigrationTiming
	journal         journalStatements
	journalRead     journalStatements
}

func (r *Registry) SetRetryBackoff(backoff time.Duration) {
	r.retryBackoff = backoff
}

func (r *Registry) SetBusyPolicy(policy func() deliverypolicy.Mode) {
	r.busyPolicy = policy
}

func (r *Registry) busyMode() deliverypolicy.Mode {
	if r.busyPolicy == nil {
		return deliverypolicy.Queue
	}
	return r.busyPolicy()
}

func (r *Registry) Steers(busyDelivery string) bool {
	if busyDelivery != "" {
		return busyDelivery == string(deliverypolicy.Steer)
	}
	return r.busyMode() == deliverypolicy.Steer
}

var generatedAliasCharacters = regexp.MustCompile(`[^a-z0-9._-]+`)

const (
	// Frozen: the schema now moves by named migrations, and every build from 126 down refuses 127.
	schemaVersion   = 127
	readConnections = 4
	// Kept apart from the general readers so a background scan cannot hold up naming a caller.
	callerConnections = 2
	// Kept apart so the daemon's pass after every write cannot take the reader the writing request needs next.
	followerConnections = 1
	deadReviewWindow    = time.Hour
	// SQLite keeps a reader's page cache until its connection closes; the OS file cache serves the pages as fast.
	readerIdleTime = time.Minute
)

func SchemaVersion() int { return schemaVersion }

type NewerSchemaError struct {
	Found        int
	Supported    int
	Path         string
	Backup       string
	BackupSchema int
}

func (e *NewerSchemaError) Error() string {
	refusal := fmt.Sprintf("registry is schema %d; this agenthail supports %d; install a newer agenthail", e.Found, e.Supported)
	if e.Backup == "" {
		return refusal
	}
	return fmt.Sprintf("%s, or go back to the copy taken before that upgrade (schema %d; anything changed since is lost): agenthail daemon stop; agenthail registry restore %s; agenthail daemon start", refusal, e.BackupSchema, schemaBackupKey(e.Found))
}

func defaultPath() string {
	home, _ := os.UserHomeDir()
	return filepath.Join(home, ".agenthail", "registry.db")
}

func Open(path string) (*Registry, error) {
	return open(context.Background(), path, false, true)
}

func OpenDefault(ctx context.Context, allowUpgrade bool) (*Registry, error) {
	return open(ctx, defaultPath(), true, allowUpgrade)
}

func open(ctx context.Context, path string, private, allowUpgrade bool) (*Registry, error) {
	if err := refuseSudoHomeFor(path); err != nil {
		return nil, err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		return nil, fmt.Errorf("create registry directory: %w", err)
	}
	if private {
		if err := os.Chmod(filepath.Dir(path), 0700); err != nil {
			return nil, fmt.Errorf("restrict registry directory: %w", err)
		}
	}
	r, err := connect(path)
	if err != nil {
		return nil, err
	}
	if ctx.Done() != nil {
		release, err := r.WriteWithin(ctx)
		if err != nil {
			r.Close()
			return nil, err
		}
		defer release()
	}
	current, err := r.current()
	if err != nil {
		r.Close()
		return nil, err
	}
	if !current {
		if err := r.migrate(allowUpgrade); err != nil {
			r.Close()
			return nil, err
		}
		if _, err := r.db.Exec(`PRAGMA journal_mode=WAL`); err != nil {
			r.Close()
			return nil, fmt.Errorf("enable registry WAL: %w", err)
		}
	}
	if err := r.prepare(); err != nil {
		return nil, err
	}
	return r, nil
}

func (r *Registry) prepare() error {
	var err error
	if r.journal, err = prepareJournalStatements(r.db.raw, journalStatementSQL); err == nil {
		r.journalRead, err = prepareJournalStatements(r.read, journalReadStatementSQL)
	}
	if err != nil {
		r.Close()
		return fmt.Errorf("prepare registry statements: %w", err)
	}
	return nil
}

func OpenCurrent(path string) (*Registry, error) {
	if path == "" {
		path = defaultPath()
	}
	if err := refuseSudoHomeFor(path); err != nil {
		return nil, err
	}
	if _, err := os.Stat(path); err != nil {
		return nil, err
	}
	r, err := connect(path)
	if err != nil {
		return nil, err
	}
	level := levelOn(r.read)
	if want := currentLevel(); !level.equal(want) {
		r.Close()
		return nil, fmt.Errorf("registry is at %s; this agenthail uses %s", level, want)
	}
	if err := r.prepare(); err != nil {
		return nil, err
	}
	return r, nil
}

func (r *Registry) current() (bool, error) {
	var mode string
	if err := r.read.QueryRow(`PRAGMA journal_mode`).Scan(&mode); err != nil {
		return false, err
	}
	level := levelOn(r.read)
	if level.Schema < 0 {
		return false, errors.New("read the registry's schema")
	}
	return mode == "wal" && level.equal(currentLevel()), nil
}

func connect(path string) (*Registry, error) {
	openLock, err := holdRegistryOpen(path)
	if err != nil {
		return nil, err
	}
	sep := "?"
	if strings.Contains(path, "?") {
		sep = "&"
	}
	db, err := sql.Open("sqlite", path+sep+"_pragma=foreign_keys(1)&_pragma=busy_timeout(15000)&_pragma=synchronous(NORMAL)&_txlock=immediate")
	if err != nil {
		closeOpenLock(openLock)
		return nil, err
	}
	db.SetMaxOpenConns(1)
	db.SetMaxIdleConns(1)
	read, err := sql.Open("sqlite", path+sep+"_pragma=busy_timeout(15000)&_pragma=query_only(1)&_pragma=cache_size(-2048)")
	if err != nil {
		db.Close()
		closeOpenLock(openLock)
		return nil, err
	}
	read.SetMaxOpenConns(readConnections)
	read.SetMaxIdleConns(readConnections)
	read.SetConnMaxIdleTime(readerIdleTime)
	callers, err := sql.Open("sqlite", path+sep+"_pragma=busy_timeout(15000)&_pragma=query_only(1)&_pragma=cache_size(-2048)")
	if err != nil {
		read.Close()
		db.Close()
		closeOpenLock(openLock)
		return nil, err
	}
	callers.SetMaxOpenConns(callerConnections)
	callers.SetMaxIdleConns(callerConnections)
	callers.SetConnMaxIdleTime(readerIdleTime)
	followers, err := sql.Open("sqlite", path+sep+"_pragma=busy_timeout(15000)&_pragma=query_only(1)&_pragma=cache_size(-2048)")
	if err != nil {
		callers.Close()
		read.Close()
		db.Close()
		closeOpenLock(openLock)
		return nil, err
	}
	followers.SetMaxOpenConns(followerConnections)
	followers.SetMaxIdleConns(followerConnections)
	followers.SetConnMaxIdleTime(readerIdleTime)
	r := &Registry{db: &writeDB{raw: db}, read: read, callers: callers, followers: followers, openLock: openLock, path: path, now: time.Now, retryBackoff: QueueRetryBackoff}
	r.seen = newStampQueue(r.writeDeviceSeen)
	r.credentialUse = newStampQueue(r.writeCredentialUse)
	return r, nil
}

func closeOpenLock(file *os.File) {
	if file != nil {
		_ = file.Close()
	}
}

func (r *Registry) Path() string     { return r.path }
func (r *Registry) WriteDB() *sql.DB { return r.db.raw }
func (r *Registry) ReadDB() *sql.DB  { return r.read }

func (r *Registry) Close() error {
	r.seen.close()
	r.credentialUse.close()
	defer closeOpenLock(r.openLock)
	return errors.Join(r.journal.close(), r.journalRead.close(), r.followers.Close(), r.callers.Close(), r.read.Close(), r.db.Close())
}
