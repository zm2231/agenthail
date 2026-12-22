package launch

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestComposeFindsTheFilesComposeWouldAndRefusesItsOwnProjectName(t *testing.T) {
	root := t.TempDir()
	sub := filepath.Join(root, "app")
	if err := os.Mkdir(sub, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"compose.yaml", "compose.override.yaml"} {
		if err := os.WriteFile(filepath.Join(root, name), []byte("services: {}\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	compose, err := ParseCompose([]string{"--profile", "dev", "up", "--build"}, sub, nil)
	if err != nil {
		t.Fatal(err)
	}
	if want := []string{filepath.Join(root, "compose.yaml"), filepath.Join(root, "compose.override.yaml")}; !slices.Equal(compose.Files, want) {
		t.Fatalf("files = %v, want %v", compose.Files, want)
	}
	if args := compose.Args("ah-1-web", "/o.yml"); !slices.Equal(args, []string{"--profile", "dev", "-f", compose.Files[0], "-f", compose.Files[1], "-f", "/o.yml", "-p", "ah-1-web"}) {
		t.Fatalf("args = %v", args)
	}
	if !slices.Equal(compose.Up, []string{"--build"}) {
		t.Fatalf("up = %v", compose.Up)
	}
	named, err := ParseCompose([]string{"-f", "other.yml", "up"}, sub, nil)
	if err != nil || !slices.Equal(named.Files, []string{filepath.Join(sub, "other.yml")}) {
		t.Fatalf("named file = %v, %v", named.Files, err)
	}
	for _, args := range [][]string{{"-p", "mine", "up"}, {"--project-name=mine", "up"}, {"down"}, {"-f", "-", "up"}} {
		if _, err := ParseCompose(args, sub, nil); err == nil {
			t.Fatalf("%v was accepted", args)
		}
	}
}

func TestProjectNamesAreValidForComposeAndDistinctPerSession(t *testing.T) {
	a := ProjectName("d37a0812-4488-4203", "Web App")
	b := ProjectName("0a35a199-97f9-55ef", "Web App")
	if a == b || a != "ah-d37a0812-web-app" {
		t.Fatalf("names %q %q", a, b)
	}
}

func composeAvailable(t *testing.T) {
	t.Helper()
	if err := CheckComposeVersion(context.Background(), os.Environ(), t.TempDir()); err != nil {
		t.Skip(err)
	}
}

func TestTheOverridePublishesEachPortOnTheGivenHostPort(t *testing.T) {
	composeAvailable(t)
	dir := t.TempDir()
	file := filepath.Join(dir, "compose.yaml")
	if err := os.WriteFile(file, []byte(`services:
  web:
    image: nginx
    container_name: fixed
    ports: ["8080:80", "127.0.0.1:9090:90/udp", "3000"]
  db:
    image: postgres
    ports: ["5432:5432"]
    volumes: ["data:/var/lib/postgresql/data", "shared:/shared"]
volumes:
  data: {}
  shared:
    external: true
`), 0o644); err != nil {
		t.Fatal(err)
	}
	compose, err := ParseCompose([]string{"up"}, dir, nil)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	plan, err := ReadPlan(ctx, os.Environ(), dir, compose.Args("ah-test-web", ""))
	if err != nil {
		t.Fatal(err)
	}
	if want := []PublishedPort{{"db", 5432}, {"web", 80}, {"web", 90}}; !slices.Equal(plan.Published, want) {
		t.Fatalf("published = %v", plan.Published)
	}
	if !slices.Equal(plan.Volumes, []string{"ah-test-web_data"}) {
		t.Fatalf("volumes down removes = %v; an external volume must never be one", plan.Volumes)
	}
	override, err := plan.Override([]int{24010, 24011, 24012})
	if err != nil {
		t.Fatal(err)
	}
	overridePath := filepath.Join(dir, "override.yml")
	if err := os.WriteFile(overridePath, []byte(override), 0o600); err != nil {
		t.Fatal(err)
	}
	out, err := docker(ctx, os.Environ(), dir, append(append([]string{"compose"}, compose.Args("ah-test-web", overridePath)...), "config", "--format", "json")...)
	if err != nil {
		t.Fatal(err)
	}
	var merged composeConfig
	if err := json.Unmarshal(out, &merged); err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, name := range []string{"db", "web"} {
		for _, port := range merged.Services[name].Ports {
			got = append(got, strings.Join([]string{name, port.HostIP, port.Published, port.Protocol}, "|"))
		}
	}
	want := []string{"db||24010|tcp", "web||24011|tcp", "web|127.0.0.1|24012|udp", "web|||tcp"}
	if !slices.Equal(got, want) {
		t.Fatalf("merged ports = %v, want %v", got, want)
	}
	if merged.Services["web"].ContainerName != "" {
		t.Fatalf("container_name %q kept; two worktrees could not both run it", merged.Services["web"].ContainerName)
	}
}
