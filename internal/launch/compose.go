package launch

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strconv"
	"strings"
)

// Compose 2.24 added the !override and !reset tags the port override needs.
const composeMinMajor, composeMinMinor = 2, 24

const composeUsage = "agenthail run compose [-f <file>]... [--profile <name>] [--env-file <file>] [--project-directory <dir>] up [<up flags>]"

// Compose is a compose project as `agenthail run compose` names it: the
// person's compose files and global flags, and the arguments to up.
type Compose struct {
	Files   []string
	Globals []string
	Up      []string
}

var composeValueFlags = map[string]bool{"--profile": true, "--env-file": true, "--project-directory": true}

// ParseCompose reads the arguments after `compose`. The project name is
// Agenthail's, so -p is refused, and the files are found as compose finds
// them, since adding the override file turns compose's own search off.
func ParseCompose(args []string, cwd string, env []string) (Compose, error) {
	var compose Compose
	projectDir := cwd
	index := 0
	for ; index < len(args); index++ {
		arg := args[index]
		if arg == "up" {
			break
		}
		name, value, inline := strings.Cut(arg, "=")
		takeValue := func() (string, error) {
			if inline {
				return value, nil
			}
			if index+1 >= len(args) {
				return "", fmt.Errorf("%s needs a value; usage: %s", name, composeUsage)
			}
			index++
			return args[index], nil
		}
		switch {
		case name == "-f" || name == "--file":
			file, err := takeValue()
			if err != nil {
				return Compose{}, err
			}
			if file == "-" {
				return Compose{}, fmt.Errorf("a compose file read from stdin cannot be run again for down; name a file")
			}
			compose.Files = append(compose.Files, file)
		case name == "-p" || name == "--project-name":
			return Compose{}, fmt.Errorf("agenthail names the compose project itself, so each worktree gets its own; drop %s", name)
		case composeValueFlags[name]:
			flagValue, err := takeValue()
			if err != nil {
				return Compose{}, err
			}
			if name == "--project-directory" {
				projectDir = absolute(flagValue, cwd)
				flagValue = projectDir
			}
			if name == "--env-file" {
				flagValue = absolute(flagValue, cwd)
			}
			compose.Globals = append(compose.Globals, name, flagValue)
		default:
			return Compose{}, fmt.Errorf("unknown compose flag %s before up; usage: %s", arg, composeUsage)
		}
	}
	if index >= len(args) {
		return Compose{}, fmt.Errorf("compose runs only up; usage: %s", composeUsage)
	}
	compose.Up = slices.Clone(args[index+1:])
	if len(compose.Files) == 0 {
		if listed := envValue(env, "COMPOSE_FILE"); listed != "" {
			separator := envValue(env, "COMPOSE_PATH_SEPARATOR")
			if separator == "" {
				separator = string(os.PathListSeparator)
			}
			compose.Files = strings.Split(listed, separator)
		} else {
			found, err := discoverComposeFiles(projectDir)
			if err != nil {
				return Compose{}, err
			}
			compose.Files = found
		}
	}
	for i, file := range compose.Files {
		compose.Files[i] = absolute(file, cwd)
	}
	return compose, nil
}

func absolute(path, cwd string) string {
	if filepath.IsAbs(path) {
		return filepath.Clean(path)
	}
	return filepath.Join(cwd, path)
}

var (
	composeCandidates = []string{"compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml"}
	composeOverrides  = []string{"compose.override.yaml", "compose.override.yml", "docker-compose.override.yaml", "docker-compose.override.yml"}
)

func discoverComposeFiles(dir string) ([]string, error) {
	for current := dir; ; current = filepath.Dir(current) {
		for _, name := range composeCandidates {
			main := filepath.Join(current, name)
			if _, err := os.Stat(main); err != nil {
				continue
			}
			files := []string{main}
			for _, override := range composeOverrides {
				if _, err := os.Stat(filepath.Join(current, override)); err == nil {
					files = append(files, filepath.Join(current, override))
					break
				}
			}
			return files, nil
		}
		if filepath.Dir(current) == current {
			return nil, fmt.Errorf("no compose file in %s or above; pass -f <file>", dir)
		}
	}
}

// Args are the global arguments that name the project: the person's flags,
// each file, the override file when there is one, and the project name.
func (c Compose) Args(project, override string) []string {
	args := slices.Clone(c.Globals)
	for _, file := range c.Files {
		args = append(args, "-f", file)
	}
	if override != "" {
		args = append(args, "-f", override)
	}
	return append(args, "-p", project)
}

var projectUnsafe = regexp.MustCompile(`[^a-z0-9_-]+`)

// ProjectName is the compose project for a session's launch: lowercase
// letters, digits, dashes and underscores, as compose requires.
func ProjectName(sessionID, name string) string {
	session := strings.ToLower(strings.ReplaceAll(sessionID, "-", ""))
	if len(session) > 8 {
		session = session[:8]
	}
	return "ah-" + projectUnsafe.ReplaceAllString(session, "") + "-" + strings.Trim(projectUnsafe.ReplaceAllString(strings.ToLower(name), "-"), "-")
}

func docker(ctx context.Context, env []string, cwd string, args ...string) ([]byte, error) {
	program, err := LookPath("docker", env, cwd)
	if err != nil {
		return nil, err
	}
	command := exec.CommandContext(ctx, program, args...)
	command.Dir, command.Env = cwd, env
	var stderr bytes.Buffer
	command.Stderr = &stderr
	out, err := command.Output()
	if err != nil {
		return out, fmt.Errorf("docker %s: %w: %s", strings.Join(args, " "), err, strings.TrimSpace(stderr.String()))
	}
	return out, nil
}

// CheckComposeVersion refuses a Compose older than the override tags.
func CheckComposeVersion(ctx context.Context, env []string, cwd string) error {
	out, err := docker(ctx, env, cwd, "compose", "version", "--short")
	if err != nil {
		return fmt.Errorf("agenthail run compose needs Docker Compose %d.%d or newer: %w", composeMinMajor, composeMinMinor, err)
	}
	version := strings.TrimPrefix(strings.TrimSpace(string(out)), "v")
	parts := strings.SplitN(version, ".", 3)
	if len(parts) >= 2 {
		major, errMajor := strconv.Atoi(parts[0])
		minor, errMinor := strconv.Atoi(parts[1])
		if errMajor == nil && errMinor == nil && (major > composeMinMajor || major == composeMinMajor && minor >= composeMinMinor) {
			return nil
		}
	}
	return fmt.Errorf("agenthail run compose needs Docker Compose %d.%d or newer, to give each worktree its own ports; this host has %s", composeMinMajor, composeMinMinor, version)
}

type composePort struct {
	Target    int    `json:"target"`
	Published string `json:"published"`
	Protocol  string `json:"protocol"`
	HostIP    string `json:"host_ip"`
}

type composeConfig struct {
	Services map[string]struct {
		Ports         []composePort `json:"ports"`
		ContainerName string        `json:"container_name"`
	} `json:"services"`
	Volumes map[string]struct {
		Name     string `json:"name"`
		External bool   `json:"external"`
	} `json:"volumes"`
}

// Plan is what a compose launch changes and leaves: the ports it publishes,
// each to be given a free host port, and the volumes down removes.
type Plan struct {
	config    composeConfig
	Published []PublishedPort
	Volumes   []string
}

type PublishedPort struct {
	Service string
	Target  int
}

// ReadPlan reads the project's resolved configuration through compose.
func ReadPlan(ctx context.Context, env []string, cwd string, args []string) (Plan, error) {
	out, err := docker(ctx, env, cwd, append(append([]string{"compose"}, args...), "config", "--format", "json")...)
	if err != nil {
		return Plan{}, err
	}
	var plan Plan
	if err := json.Unmarshal(out, &plan.config); err != nil {
		return Plan{}, fmt.Errorf("read compose config: %w", err)
	}
	services := make([]string, 0, len(plan.config.Services))
	for name := range plan.config.Services {
		services = append(services, name)
	}
	sort.Strings(services)
	for _, name := range services {
		for _, port := range plan.config.Services[name].Ports {
			if port.Published == "" {
				continue
			}
			if strings.Contains(port.Published, "-") {
				return Plan{}, fmt.Errorf("service %s publishes the port range %s, which agenthail cannot give each worktree; publish single ports", name, port.Published)
			}
			plan.Published = append(plan.Published, PublishedPort{Service: name, Target: port.Target})
		}
	}
	for key, volume := range plan.config.Volumes {
		if !volume.External {
			name := volume.Name
			if name == "" {
				name = key
			}
			plan.Volumes = append(plan.Volumes, name)
		}
	}
	sort.Strings(plan.Volumes)
	return plan, nil
}

// HasOverride is whether the project needs an override file: a published
// port, or a fixed container name.
func (p Plan) HasOverride() bool {
	if len(p.Published) > 0 {
		return true
	}
	for _, service := range p.config.Services {
		if service.ContainerName != "" {
			return true
		}
	}
	return false
}

// Override is a compose file that publishes each port on its given host port
// in place of the configured one, and drops fixed container names, which two
// worktrees' projects could not both use.
func (p Plan) Override(hostPorts []int) (string, error) {
	if len(hostPorts) != len(p.Published) {
		return "", fmt.Errorf("compose override: %d ports for %d published", len(hostPorts), len(p.Published))
	}
	services := make([]string, 0, len(p.config.Services))
	for name := range p.config.Services {
		services = append(services, name)
	}
	sort.Strings(services)
	var out strings.Builder
	out.WriteString("services:\n")
	next := 0
	for _, name := range services {
		service := p.config.Services[name]
		published := slices.ContainsFunc(service.Ports, func(port composePort) bool { return port.Published != "" })
		if !published && service.ContainerName == "" {
			continue
		}
		fmt.Fprintf(&out, "  %s:\n", strconv.Quote(name))
		if service.ContainerName != "" {
			out.WriteString("    container_name: !reset null\n")
		}
		if !published {
			continue
		}
		out.WriteString("    ports: !override\n")
		for _, port := range service.Ports {
			protocol := port.Protocol
			if protocol == "" {
				protocol = "tcp"
			}
			mapping := fmt.Sprintf("%d/%s", port.Target, protocol)
			if port.Published != "" {
				mapping = fmt.Sprintf("%d:%s", hostPorts[next], mapping)
				next++
				if port.HostIP != "" {
					host := port.HostIP
					if strings.Contains(host, ":") {
						host = "[" + host + "]"
					}
					mapping = host + ":" + mapping
				}
			}
			fmt.Fprintf(&out, "      - %s\n", strconv.Quote(mapping))
		}
	}
	return out.String(), nil
}

// Down removes the project's containers, networks and its own volumes; a
// volume the compose file marks external is never removed. It returns what
// the project still has afterwards.
func Down(ctx context.Context, env []string, cwd, project string, args []string) (string, error) {
	for _, arg := range args {
		if filepath.IsAbs(arg) {
			if _, err := os.Stat(arg); err != nil {
				args = []string{"-p", project}
				break
			}
		}
	}
	if _, err := os.Stat(cwd); err != nil {
		cwd = os.TempDir()
	}
	_, downErr := docker(ctx, env, cwd, append(append([]string{"compose"}, args...), "down", "--volumes", "--remove-orphans")...)
	label := "label=com.docker.compose.project=" + project
	containers, err := docker(ctx, env, cwd, "ps", "-aq", "--filter", label)
	if err != nil {
		return "", err
	}
	volumes, err := docker(ctx, env, cwd, "volume", "ls", "-q", "--filter", label)
	if err != nil {
		return "", err
	}
	var left []string
	if n := len(strings.Fields(string(containers))); n > 0 {
		left = append(left, fmt.Sprintf("%d containers", n))
	}
	if names := strings.Fields(string(volumes)); len(names) > 0 {
		left = append(left, "volumes "+strings.Join(names, ", "))
	}
	if len(left) > 0 {
		return strings.Join(left, " and "), downErr
	}
	return "", nil
}
