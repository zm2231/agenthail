package bundleswap

import (
	"os"
	"path/filepath"
	"runtime"
	"testing"
)

func bundle(t *testing.T, path, marker string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Join(path, "Contents", "MacOS"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(path, "Contents", "MacOS", "agenthail"), []byte(marker), 0o755); err != nil {
		t.Fatal(err)
	}
}

func marker(t *testing.T, path string) string {
	t.Helper()
	data, err := os.ReadFile(filepath.Join(path, "Contents", "MacOS", "agenthail"))
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

func TestSwapLeavesTheNewBundleInstalledAndTheOldOneWholeWhereTheNewOneWas(t *testing.T) {
	if runtime.GOOS != "darwin" {
		t.Skip("bundles swap on macOS only")
	}
	dir := t.TempDir()
	staged, installed := filepath.Join(dir, ".staged.noindex", "Agenthail Daemon.app"), filepath.Join(dir, "Agenthail Daemon.app")
	bundle(t, staged, "new")
	bundle(t, installed, "old")
	running, err := os.Stat(filepath.Join(installed, "Contents", "MacOS", "agenthail"))
	if err != nil {
		t.Fatal(err)
	}
	if err := Swap(staged, installed); err != nil {
		t.Fatal(err)
	}
	if got := marker(t, installed); got != "new" {
		t.Fatalf("installed bundle runs %q, want the new one", got)
	}
	moved, err := os.Stat(filepath.Join(staged, "Contents", "MacOS", "agenthail"))
	if err != nil {
		t.Fatal(err)
	}
	if !os.SameFile(running, moved) {
		t.Fatal("the running executable did not move whole with its bundle")
	}
}

func TestSwapMovesTheBundleInWhenNoneIsInstalled(t *testing.T) {
	dir := t.TempDir()
	staged, installed := filepath.Join(dir, ".staged.noindex", "Agenthail Daemon.app"), filepath.Join(dir, "Agenthail Daemon.app")
	bundle(t, staged, "new")
	if err := Swap(staged, installed); err != nil {
		t.Fatal(err)
	}
	if got := marker(t, installed); got != "new" {
		t.Fatalf("installed bundle runs %q, want the new one", got)
	}
	if _, err := os.Stat(staged); !os.IsNotExist(err) {
		t.Fatalf("staged path still holds something: %v", err)
	}
}

func TestSwapRefusesAMissingStagedBundle(t *testing.T) {
	dir := t.TempDir()
	installed := filepath.Join(dir, "Agenthail Daemon.app")
	bundle(t, installed, "old")
	if err := Swap(filepath.Join(dir, "missing"), installed); err == nil {
		t.Fatal("swap without a staged bundle succeeded")
	}
	if got := marker(t, installed); got != "old" {
		t.Fatalf("installed bundle changed to %q", got)
	}
}
