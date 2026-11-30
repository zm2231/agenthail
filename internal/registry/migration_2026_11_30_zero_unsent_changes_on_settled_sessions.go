package registry

func init() {
	registerMigration("2026-11-30-zero-unsent-changes-on-settled-sessions", nil)
}
