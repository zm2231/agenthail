package claudesurface

import (
	"context"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/claudehost/claudehosttest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
)

func TestClaudeSessionInASecondConfigRootIsListedReadSentStoppedAndResumed(t *testing.T) {
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	fixture, host, c := hostResume(t)
	root := fixture.AddRoot("claude-work")
	fixture.Listen()
	transcript := fixture.Transcript(fixtureConversation, fixture.Home)
	fixture.Record(fixtureConversation, fixture.Home, "")
	peers := claudetest.ListenPeerManager(t, fixture.Home)
	ctx := context.Background()

	sessions, err := c.List(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var session *surface.Session
	for i := range sessions {
		if sessions[i].ID == fixtureConversation {
			session = &sessions[i]
		}
	}
	if session == nil || session.Transcript != transcript || session.PID != fixture.PID {
		t.Fatalf("sessions=%+v, want the second root's session with its transcript", sessions)
	}

	read, err := c.ReadSession(ctx, &surface.Session{ID: fixtureConversation}, surface.SessionReadRequest{Limit: 5})
	if err != nil || read.Reply == nil || read.Reply.Text != "fixture answer" {
		t.Fatalf("read=%+v err=%v", read, err)
	}

	if err := surface.EnsureWritableSession(ctx, c, session); err != nil {
		t.Fatal(err)
	}
	if _, err := c.Send(ctx, session, "to the second root"); err != nil || peers.Count("to the second root") != 1 {
		t.Fatalf("send err=%v messages=%v", err, peers.Messages())
	}

	fixture.Job("fe758937", fixtureConversation, fixture.Home, "working", fixture.PID)
	if _, err := c.SessionAction(ctx, &surface.Session{ID: fixtureConversation}, "stop"); err != nil {
		t.Fatal(err)
	}
	if fixture.InvocationsIn(root, "stop", "fe758937") != 1 {
		t.Fatal("stop did not run against the session's config root")
	}

	fixture.RemoveRecord()
	fixture.Job("fe758937", fixtureConversation, fixture.Home, "done", 0)
	result, err := c.SessionAction(ctx, &surface.Session{ID: fixtureConversation}, "resume")
	if err != nil || result["unchanged"] != false {
		t.Fatalf("result=%v err=%v", result, err)
	}
	spawns := host.Spawns(t, fixtureConversation)
	if len(spawns) != 1 || spawns[0].ConfigDir == nil || *spawns[0].ConfigDir != root {
		t.Fatalf("spawns=%+v, want one resume in %s", spawns, root)
	}
	for _, dir := range fixture.ConfigDirs() {
		if dir != (claudetest.ConfigDir{Set: true, Dir: root}) {
			t.Fatalf("claude ran with CLAUDE_CONFIG_DIR %+v, want %s", fixture.ConfigDirs(), root)
		}
	}
}

// The primary root is never named to a Claude Agenthail starts: Claude Code
// on macOS reads a different keychain credential once CLAUDE_CONFIG_DIR is
// set, even to the default directory. A primary the daemon was configured
// with is inherited as it is, and a blank one is dropped.
func TestClaudeSessionInThePrimaryConfigRootIsStoppedAndResumedWithoutNamingIt(t *testing.T) {
	for _, env := range []string{"unset", "blank", "configured"} {
		t.Run(env, func(t *testing.T) {
			t.Setenv("CLAUDE_CONFIG_DIR", "")
			fixture := claudetest.New(t)
			want := claudetest.ConfigDir{}
			switch env {
			case "unset":
				os.Unsetenv("CLAUDE_CONFIG_DIR")
			case "configured":
				fixture.Root = filepath.Join(fixture.Home, "claude-main")
				t.Setenv("CLAUDE_CONFIG_DIR", fixture.Root)
				want = claudetest.ConfigDir{Set: true, Dir: fixture.Root}
			}
			fixture.AddRoot("claude-work")
			fixture.Root = surface.ClaudeConfigDir(fixture.Home)
			host := claudehosttest.New(t, fixture.Home)
			host.Start(t)
			c := surfacetest.InDaemon(NewClaude(nil, fixture.Home))
			fixture.Transcript(fixtureConversation, fixture.Home)
			fixture.Record(fixtureConversation, fixture.Home, "")
			ctx := context.Background()

			fixture.Job("fe758937", fixtureConversation, fixture.Home, "working", fixture.PID)
			if _, err := c.SessionAction(ctx, &surface.Session{ID: fixtureConversation}, "stop"); err != nil {
				t.Fatal(err)
			}
			if fixture.InvocationsIn(fixture.Root, "stop", "fe758937") != 1 {
				t.Fatal("stop did not run against the primary config root")
			}

			fixture.RemoveRecord()
			fixture.Job("fe758937", fixtureConversation, fixture.Home, "done", 0)
			result, err := c.SessionAction(ctx, &surface.Session{ID: fixtureConversation}, "resume")
			if err != nil || result["unchanged"] != false {
				t.Fatalf("result=%v err=%v", result, err)
			}
			spawns := host.Spawns(t, fixtureConversation)
			if len(spawns) != 1 || (spawns[0].ConfigDir != nil) != want.Set || want.Set && *spawns[0].ConfigDir != want.Dir {
				t.Fatalf("spawns=%+v, want one resume with CLAUDE_CONFIG_DIR %+v", spawns, want)
			}
			dirs := fixture.ConfigDirs()
			if len(dirs) == 0 {
				t.Fatal("claude never ran")
			}
			for _, dir := range dirs {
				if dir != want {
					t.Fatalf("claude ran with CLAUDE_CONFIG_DIR %+v, want %+v", dirs, want)
				}
			}
		})
	}
}

func TestClaudeConversationInTwoConfigRootsIsRefused(t *testing.T) {
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	fixture := claudetest.New(t)
	fixture.Transcript(fixtureConversation, fixture.Home)
	fixture.AddRoot("claude-work")
	fixture.Transcript(fixtureConversation, fixture.Home)
	fixture.Record(fixtureConversation, fixture.Home, "session_fixture")
	c := surfacetest.InDaemon(NewClaude(nil, fixture.Home))
	ctx := context.Background()
	session := &surface.Session{ID: fixtureConversation, Surface: surface.KindClaude, Bridge: "session_fixture", PID: fixture.PID}
	ambiguous := func(err error) bool {
		return err != nil && strings.Contains(err.Error(), "more than one Claude config directory")
	}
	if err := surface.EnsureWritableSession(ctx, c, session); !ambiguous(err) {
		t.Fatalf("send check err=%v", err)
	}
	if _, err := c.ReadSession(ctx, session, surface.SessionReadRequest{Limit: 5}); !ambiguous(err) {
		t.Fatalf("read err=%v", err)
	}
	if _, err := c.SessionAction(ctx, session, "stop"); !ambiguous(err) {
		t.Fatalf("stop err=%v", err)
	}
	if _, err := c.Send(ctx, session, "hello"); !ambiguous(err) {
		t.Fatalf("send err=%v", err)
	}
	if _, err := c.SendHumanTurn(ctx, session, "hello", nil); !ambiguous(err) {
		t.Fatalf("human turn err=%v", err)
	}
	if err := c.Steer(ctx, session, "hello"); !ambiguous(err) {
		t.Fatalf("steer err=%v", err)
	}
	if err := c.Interrupt(ctx, session); !ambiguous(err) {
		t.Fatalf("interrupt err=%v", err)
	}
	if err := c.Compact(ctx, session); !ambiguous(err) {
		t.Fatalf("compact err=%v", err)
	}
	if _, err := c.Model(ctx, session, "opus"); !ambiguous(err) {
		t.Fatalf("model err=%v", err)
	}
	if _, err := c.Model(ctx, session, ""); !ambiguous(err) {
		t.Fatalf("model read err=%v", err)
	}
	for _, action := range []string{"status", "context", "usage"} {
		if _, err := c.Control(ctx, session, surface.ControlRequest{Action: action}); !ambiguous(err) {
			t.Fatalf("%s control err=%v", action, err)
		}
	}
}

// Claude rewrites its session record in place, so a read can find it empty.
// The conversation that live process holds may be in that root too, so the
// copy in another root is not acted on until the record reads.
func TestClaudeConversationIsNotPlacedPastALiveRecordThatDoesNotRead(t *testing.T) {
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	fixture := claudetest.New(t)
	fixture.Record(fixtureConversation, fixture.Home, "")
	record := filepath.Join(fixture.Root, "sessions", strconv.Itoa(fixture.PID)+".json")
	written, err := os.ReadFile(record)
	if err != nil {
		t.Fatal(err)
	}
	fixture.AddRoot("claude-work")
	fixture.Transcript(fixtureConversation, fixture.Home)
	if err := os.WriteFile(record, nil, 0600); err != nil {
		t.Fatal(err)
	}
	c := surfacetest.InDaemon(NewClaude(nil, fixture.Home))
	session := &surface.Session{ID: fixtureConversation, Surface: surface.KindClaude}

	_, err = c.SessionAction(context.Background(), session, "status")
	if !surface.IsDeliveryUnavailable(err) || !strings.Contains(err.Error(), record) {
		t.Fatalf("status with the holder's record empty: err=%v, want it held naming %s", err, record)
	}

	if err := os.WriteFile(record, written, 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := c.SessionAction(context.Background(), session, "status"); err == nil || !strings.Contains(err.Error(), "more than one Claude config directory") {
		t.Fatalf("status once the record reads: err=%v", err)
	}
}

func TestClaudeHostedConversationInTwoConfigRootsIsRefused(t *testing.T) {
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	host := claudehosttest.New(t, "")
	claudetest.New(t)
	host.Start(t)
	c := surfacetest.InDaemon(NewClaude(nil, host.Home))
	ctx := context.Background()
	session, _, err := c.StartSession(ctx, surface.SessionStartOptions{Message: "build it", Cwd: host.Cwd})
	if err != nil {
		t.Fatal(err)
	}
	listedSession(t, c, session.ID)
	second := filepath.Join(host.Home, "claude-work")
	duplicate := filepath.Join(second, "projects", "copied", session.ID+".jsonl")
	if err := os.MkdirAll(filepath.Dir(duplicate), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(duplicate, []byte("{}\n"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(host.Home, ".agenthail", "config.json"), []byte(`{"claudeConfigDirs":["`+second+`"]}`), 0600); err != nil {
		t.Fatal(err)
	}
	for _, action := range []string{"status", "stop", "resume"} {
		if _, err := c.SessionAction(ctx, session, action); err == nil || !strings.Contains(err.Error(), "more than one Claude config directory") {
			t.Fatalf("%s err=%v", action, err)
		}
	}
	if err := c.Interrupt(ctx, session); err == nil || !strings.Contains(err.Error(), "more than one Claude config directory") {
		t.Fatalf("interrupt err=%v", err)
	}
	if _, err := c.Control(ctx, session, surface.ControlRequest{Action: "status"}); err == nil || !strings.Contains(err.Error(), "more than one Claude config directory") {
		t.Fatalf("status control err=%v", err)
	}
	if !claudehosttest.Alive(session.PID) || len(host.Spawns(t, session.ID)) != 1 {
		t.Fatal("a refused lifecycle action reached the host")
	}
}

func TestClaudeBadAgenthailConfigFailsDiscovery(t *testing.T) {
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	for name, config := range map[string]string{
		"not json":     `{"claudeConfigDirs":`,
		"null":         `null`,
		"array":        `["/tmp/claude"]`,
		"wrong type":   `{"claudeConfigDirs":"/tmp/claude"}`,
		"null list":    `{"claudeConfigDirs":null}`,
		"relative":     `{"claudeConfigDirs":["claude-work"]}`,
		"empty":        `{"claudeConfigDirs":[""]}`,
		"oversized":    `{"claudeConfigDirs":[],"padding":"` + strings.Repeat("x", 64*1024) + `"}`,
		"not a folder": `{"claudeConfigDirs":["/etc/hosts"]}`,
	} {
		t.Run(name, func(t *testing.T) {
			home := t.TempDir()
			if err := os.MkdirAll(filepath.Join(home, ".agenthail"), 0700); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(filepath.Join(home, ".agenthail", "config.json"), []byte(config), 0600); err != nil {
				t.Fatal(err)
			}
			c := NewClaude(nil, home)
			sessions, err := surfacetest.InDaemon(c).List(context.Background())
			if err == nil || !strings.Contains(err.Error(), filepath.Join(home, ".agenthail", "config.json")) {
				t.Fatalf("sessions=%v err=%v", sessions, err)
			}
			session := &surface.Session{ID: fixtureConversation, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}
			c.PeerHoldDeadline(session)
			if c.SessionCapabilities(session).Respond {
				t.Fatal("a session whose root cannot be read answers prompts")
			}
		})
	}
}

func TestResumingAConversationNoRecordNamesRefusesOneInTwoConfigRoots(t *testing.T) {
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	fixture := claudetest.New(t)
	fixture.Transcript(fixtureConversation, fixture.Home)
	fixture.AddRoot("claude-work")
	fixture.Transcript(fixtureConversation, fixture.Home)
	c := surfacetest.InDaemon(NewClaude(nil, fixture.Home))
	if _, err := c.resumeAs(context.Background(), fixtureConversation, fixture.Home, "", claudehost.OpenRequest{}); err == nil || !strings.Contains(err.Error(), "more than one Claude config directory") {
		t.Fatalf("err=%v", err)
	}
}
