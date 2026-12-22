package notify

import (
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestDisabledNotificationsAreNoOp(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	if err := Notify("Agenthail", strings.Repeat("x", 10), "", ""); err != nil {
		t.Fatal(err)
	}
}

func TestNotifyPassesSessionToHelper(t *testing.T) {
	if runtime.GOOS != "darwin" {
		t.Skip("desktop notifications are macOS only")
	}
	home := t.TempDir()
	t.Setenv("HOME", home)
	argsPath := filepath.Join(home, "args")
	helper := filepath.Join(home, "helper")
	if err := os.WriteFile(helper, []byte("#!/bin/sh\nprintf '%s\\n' \"$@\" > '"+argsPath+"'\n"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_MAC_APP", helper)
	if err := SaveConfig(Config{Enabled: true}); err != nil {
		t.Fatal(err)
	}
	for _, test := range []struct {
		sessionID string
		want      bool
	}{{"session-1", true}, {"", false}} {
		if err := Notify("Agenthail", "done", test.sessionID, ""); err != nil {
			t.Fatal(err)
		}
		data, err := os.ReadFile(argsPath)
		if err != nil {
			t.Fatal(err)
		}
		if got := strings.Contains(string(data), "--session\nsession-1\n"); got != test.want {
			t.Fatalf("session %q args=%q", test.sessionID, data)
		}
		if !test.want && strings.Contains(string(data), "--session") {
			t.Fatalf("unexpected session flag: %q", data)
		}
	}
}

func TestARequestNotificationPassesItsButtonsToTheHelper(t *testing.T) {
	if runtime.GOOS != "darwin" {
		t.Skip("desktop notifications are macOS only")
	}
	home := t.TempDir()
	t.Setenv("HOME", home)
	argsPath := filepath.Join(home, "args")
	helper := filepath.Join(home, "helper")
	if err := os.WriteFile(helper, []byte("#!/bin/sh\nprintf '%s\\n' \"$@\" > '"+argsPath+"'\n"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_MAC_APP", helper)
	if err := SaveConfig(Config{Enabled: true}); err != nil {
		t.Fatal(err)
	}
	actions := []surface.RequestAction{{ID: "allow", Title: "Allow"}, {ID: "deny", Title: "Deny"}}
	if err := NotifyRequest("Agenthail", "worker: Claude wants to run true", "session-1", "agenthail-key", "request-1", Buttons{Actions: actions}); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(argsPath)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(data), "--request\nrequest-1\n--actions\n[{\"id\":\"allow\",\"title\":\"Allow\"},{\"id\":\"deny\",\"title\":\"Deny\"}]\n") {
		t.Fatalf("args = %q", data)
	}
	if err := NotifyRequest("Agenthail", "done", "session-1", "", "request-1", Buttons{}); err != nil {
		t.Fatal(err)
	}
	if data, _ := os.ReadFile(argsPath); !strings.Contains(string(data), "--request\nrequest-1\n") || strings.Contains(string(data), "--actions") {
		t.Fatalf("a request without buttons = %q", data)
	}
	if err := NotifyRequest("Agenthail", "asks for a token", "session-1", "", "request-1", Buttons{NoReply: true}); err != nil {
		t.Fatal(err)
	}
	if data, _ := os.ReadFile(argsPath); !strings.Contains(string(data), "--request\nrequest-1\n--reply\nfalse\n") {
		t.Fatalf("a request that takes no reply = %q", data)
	}
}

func TestEnableNotificationsPersistsOnlyAuthorizedState(t *testing.T) {
	if runtime.GOOS != "darwin" {
		t.Skip("desktop notifications use the macOS app helper")
	}
	home := t.TempDir()
	helper := filepath.Join(home, "helper")
	if err := os.WriteFile(helper, []byte("#!/bin/sh\nprintf '%s\\n' '{\"available\":true,\"authorization\":\"authorized\",\"authorized\":true,\"alerts\":true,\"sounds\":true}'\n"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("HOME", home)
	t.Setenv("AGENTHAIL_MAC_APP", helper)
	status, err := Enable()
	if err != nil || !status.Enabled {
		t.Fatalf("status=%+v err=%v", status, err)
	}
	config, err := LoadConfig()
	if err != nil || !config.Enabled {
		t.Fatalf("config=%+v", config)
	}
}

func TestNotificationConfigConcurrentWritesRemainValid(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	var group sync.WaitGroup
	for index := 0; index < 100; index++ {
		group.Add(1)
		go func(enabled bool) {
			defer group.Done()
			if err := SaveConfig(Config{Enabled: enabled}); err != nil {
				t.Errorf("save: %v", err)
			}
		}(index%2 == 0)
	}
	group.Wait()
	if _, err := LoadConfig(); err != nil {
		t.Fatal(err)
	}
}

func TestAnOldAppCopyInTheHomeFolderNeverPostsNotifications(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("AGENTHAIL_MAC_APP", "")
	for _, stale := range []string{
		filepath.Join(home, "Applications", "Agenthail.app", "Contents", "MacOS", "Agenthail"),
		filepath.Join(home, ".local", "share", "agenthail", "Agenthail.app", "Contents", "MacOS", "Agenthail"),
	} {
		if err := os.MkdirAll(filepath.Dir(stale), 0700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(stale, []byte("#!/bin/sh\n"), 0700); err != nil {
			t.Fatal(err)
		}
	}
	if path, err := notificationHelperPath(); err == nil && path != installedMacApp {
		t.Fatalf("helper=%s, want only the installed app", path)
	}

	installed := filepath.Join(t.TempDir(), "Agenthail")
	if err := os.WriteFile(installed, []byte("#!/bin/sh\n"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_MAC_APP", installed)
	if path, err := notificationHelperPath(); err != nil || path != installed {
		t.Fatalf("helper=%s err=%v, want the app the installer named", path, err)
	}
}
