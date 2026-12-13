package registry

import (
	"path/filepath"
	"testing"
	"time"
)

func TestAnUpgradeGivesANeverAddedFolderThatGainedARemoteBackItsLead(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	old, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	for _, root := range []string{"/src/alone", "/src/clash"} {
		if _, err := old.SetCoordinator(CoordinatorSpec{ProjectID: "implicit:" + root, ProjectRoot: root, Name: filepath.Base(root) + "-folder-lead", Surface: "claude", Cwd: root}, CoordinatorChange{}); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := old.SetProjectSetting("implicit:/src/alone", ProjectSettingMCP, ProjectMCPOff, ""); err != nil {
		t.Fatal(err)
	}
	if _, err := old.SetCoordinator(CoordinatorSpec{ProjectID: "repo:github.com/example/clash", ProjectRoot: "/elsewhere/clash", Name: "clash-lead", Surface: "claude", Cwd: "/elsewhere/clash"}, CoordinatorChange{}); err != nil {
		t.Fatal(err)
	}
	for _, statement := range []string{
		`INSERT INTO repository_keys(workspace_root,project_key) VALUES('/src/alone','repo:github.com/example/alone'),('/src/clash','repo:github.com/example/clash')`,
		`DELETE FROM schema_migrations WHERE name='2026-11-30-zero-setup-folders-keep-their-lead'`,
	} {
		if _, err := old.db.Exec(statement); err != nil {
			old.Close()
			t.Fatal(err)
		}
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}

	r, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	if lead, err := r.Coordinator("repo:github.com/example/alone"); err != nil || lead.Name != "alone-folder-lead" {
		t.Fatalf("the folder's lead after the upgrade is %+v (%v), want alone-folder-lead", lead, err)
	}
	settings, err := r.ProjectSettings()
	if err != nil {
		t.Fatal(err)
	}
	carried := false
	for _, setting := range settings {
		carried = carried || setting.Project == "repo:github.com/example/alone" && setting.Name == ProjectSettingMCP && setting.Value == ProjectMCPOff
	}
	if !carried {
		t.Fatalf("the folder's settings after the upgrade are %+v, want mcp off carried", settings)
	}

	if lead, err := r.Coordinator("implicit:/src/clash"); err != nil || lead.Name != "clash-folder-lead" {
		t.Fatalf("the folder whose repository has its own lead lost its lead: %+v (%v)", lead, err)
	}
	refusals, err := r.ProjectMoveRefusalsOf("implicit:/src/clash")
	if err != nil || len(refusals) != 1 || refusals[0].To != "repo:github.com/example/clash" {
		t.Fatalf("the refusal recorded for the clash is %+v (%v)", refusals, err)
	}
	if _, err := r.ClearCoordinator("repo:github.com/example/clash", "test", time.Time{}); err != nil {
		t.Fatal(err)
	}
	if _, err := r.ObserveRepositoryKey("/src/clash", "repo:github.com/example/clash", []string{"c0ffee"}); err != nil {
		t.Fatal(err)
	}
	if lead, err := r.Coordinator("repo:github.com/example/clash"); err != nil || lead.Name != "clash-folder-lead" {
		t.Fatalf("with the repository's own lead cleared, its lead is %+v (%v), want clash-folder-lead carried", lead, err)
	}
}
