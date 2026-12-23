package daemon

import (
	"context"
	"time"
)

type daemonStartup struct {
	launched     time.Time
	began        time.Time
	registryOpen time.Duration
}

// SetStartup records when this process launched, when it began starting the daemon and how long opening its registry took.
func (d *Daemon) SetStartup(launched, began time.Time, registryOpen time.Duration) {
	d.startup = daemonStartup{launched: launched, began: began, registryOpen: registryOpen}
}

func (d *Daemon) logRegistryStartup() {
	if d.startup.began.IsZero() {
		return
	}
	d.log.Printf("process launched at %s", d.startup.launched.Format(stampFormat))
	d.log.Printf("registry open took %s", d.startup.registryOpen.Round(time.Millisecond))
	if d.Registry == nil {
		return
	}
	if migration, migrated := d.Registry.Migration(); migrated {
		d.log.Printf("registry migrated from %s to %s: backup %s, migration %s", migration.From, migration.To, migration.Backup.Round(time.Millisecond), migration.Migrate.Round(time.Millisecond))
	}
}

func (d *Daemon) logStarted() {
	if d.startup.began.IsZero() {
		d.log.Printf("started; %d surfaces", len(d.Surfaces))
		return
	}
	d.log.Printf("started; %d surfaces, %s after launch", len(d.Surfaces), time.Since(d.startup.began).Round(time.Millisecond))
}

// compressMigrationBackups runs on every start, since a CLI command may have
// migrated the registry, or the last run may have stopped before it finished.
func (d *Daemon) compressMigrationBackups(ctx context.Context) {
	began := time.Now()
	compressed, err := d.Registry.CompressMigrationBackups(ctx)
	if compressed > 0 {
		d.log.Printf("compressed %d registry backup(s) in %s", compressed, time.Since(began).Round(time.Millisecond))
	}
	if err != nil {
		d.log.Printf("registry backup left uncompressed: %v", err)
	}
}
