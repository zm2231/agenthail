package daemon

import (
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/zm2231/agenthail/internal/extension"
)

const slowLoadServer = `export default function () { const end = Date.now() + 2000; while (Date.now() < end) {} }`

func TestAnExtensionApprovedWhileItsHostLoadsRunsWithWhatWasApproved(t *testing.T) {
	home := extensionTestHome(t)
	dir := filepath.Join(extension.Workspace(home), "notes")
	writeExtension(t, extension.Workspace(home), "notes", `{"label": "Notes", "capabilities": ["read.all"]}`)
	if err := os.WriteFile(filepath.Join(dir, "server.ts"), []byte(slowLoadServer), 0o600); err != nil {
		t.Fatal(err)
	}
	f := startExtensionDaemon(t, home, extensionDaemonOptions{})
	f.turn(t, "to", "turn-1")
	eventually(t, "the host's first load under way", func() bool {
		f.d.extensions.mu.Lock()
		defer f.d.extensions.mu.Unlock()
		return f.d.extensions.reloading && !f.d.extensions.up
	})
	ask := raiseNotesGrant(t, f)
	if status := f.answer(t, ask, extensionGrantYes); status != http.StatusOK {
		t.Fatalf("approving answered %d", status)
	}
	eventually(t, "the approval in effect", func() bool {
		view := f.d.extensionsView()
		notes := extensionNamed(view, "notes")
		return view.Host == "running" && notes.State == "loaded" && slices.Equal(notes.Capabilities, []string{"read.all"})
	})
}
