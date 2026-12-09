package registry

import (
	"path/filepath"
	"testing"
	"time"
)

func TestAnUpgradeGivesAProjectThatGainedARemoteBackItsLead(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	old, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"p-alone", "p-clash"} {
		if _, err := old.AddProject(ProjectRecord{ID: id, WorkspaceRoot: "/src/" + id, Title: id, CreatedAt: time.Now()}, ""); err != nil {
			t.Fatal(err)
		}
		if _, err := old.SetCoordinator(CoordinatorSpec{ProjectID: id, ProjectRoot: "/src/" + id, Name: id + "-lead", Surface: "claude", Cwd: "/src/" + id}, CoordinatorChange{}); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := old.SetProjectSetting("p-alone", ProjectSettingMCP, ProjectMCPOff, ""); err != nil {
		t.Fatal(err)
	}
	if _, err := old.SetCoordinator(CoordinatorSpec{ProjectID: "repo:github.com/example/clash", ProjectRoot: "/src/clash", Name: "clash-lead", Surface: "claude", Cwd: "/src/clash"}, CoordinatorChange{}); err != nil {
		t.Fatal(err)
	}
	for _, statement := range []string{
		`UPDATE projects SET project_key='repo:github.com/example/alone' WHERE id='p-alone'`,
		`UPDATE projects SET project_key='repo:github.com/example/clash' WHERE id='p-clash'`,
		`DELETE FROM schema_migrations WHERE name='2026-11-30-your-leads-follow-a-folder-that-gains-a-remote'`,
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
	if lead, err := r.Coordinator("repo:github.com/example/alone"); err != nil || lead.Name != "p-alone-lead" {
		t.Fatalf("the keyed project's lead after the upgrade is %+v (%v), want p-alone-lead", lead, err)
	}
	settings, err := r.ProjectSettings()
	if err != nil {
		t.Fatal(err)
	}
	carried := false
	for _, setting := range settings {
		if setting.Project == "p-alone" {
			t.Fatalf("a setting stayed under the project's own id: %+v", setting)
		}
		carried = carried || setting.Project == "repo:github.com/example/alone" && setting.Name == ProjectSettingMCP && setting.Value == ProjectMCPOff
	}
	if !carried {
		t.Fatalf("the keyed project's settings after the upgrade are %+v, want mcp off carried", settings)
	}

	if lead, err := r.Coordinator("p-clash"); err != nil || lead.Name != "p-clash-lead" {
		t.Fatalf("the project whose repository has its own lead lost its lead: %+v (%v)", lead, err)
	}
	records, err := r.ListProjects()
	if err != nil {
		t.Fatal(err)
	}
	for _, record := range records {
		if record.ID == "p-clash" && record.Key != "" {
			t.Fatalf("the project whose repository has its own lead kept the key %q, want its own id back", record.Key)
		}
	}
	refusals, err := r.ProjectMoveRefusalsOf("p-clash")
	if err != nil || len(refusals) != 1 || refusals[0].To != "repo:github.com/example/clash" {
		t.Fatalf("the refusal recorded for the clash is %+v (%v)", refusals, err)
	}
}
