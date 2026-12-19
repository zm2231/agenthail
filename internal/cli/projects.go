package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"path/filepath"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
)

const projectUsage = `usage: agenthail project list [--all] [--json]
       agenthail project add <path> [--name <title>] [--host <host>] [--join <name|id|path>] [--json]
       agenthail project unjoin <name|id|path> [--host <host>] [--json]
       agenthail project remove <name|id|path> [--json]
       agenthail project rename <name|id|path> <new name> [--json]
       agenthail project <archive|unarchive> <name|id|path> [--json]
       agenthail project link <joined: name|id|path> <into: name|id|path> [--json]
       agenthail project unlink <name|id|path> [--json]
       agenthail project mcp <name|id|path> on|off [--json]
       agenthail project rules <name|id|path> [--file <md>|- | --clear] [--json]
       agenthail project worktree-base <name|id|path> <ref>|--clear [--json]
       agenthail project worktree-prefix <name|id|path> <prefix>|--clear [--json]
       agenthail project account <name|id|path> <claude|codex> <account id>|--clear [--proxy <name>] [--json]

A project is a folder you add, and it may be a folder inside a repository. A
session belongs to the deepest added project that holds its folder, reading a
worktree as its main checkout. A repository with no added project around the
session is a project of its own.

Adding the root of a linked worktree makes that worktree a project of its own
on this host, with its own lead and ledger: sessions in it, and in worktrees
inside it, belong to it, while worktrees nobody added still belong to their
main checkout's project. It has no key, so on a paired host it is this host's
project, and a session started on another host for its work, such as a
worker, lands in the repository's project there, with that project's lead and
ledger. Removing it returns its sessions to the repository's project. Projects in the same place of a repository
with a remote are one project on every paired host. Archiving hides a project
and its sessions until it is unarchived or one of its sessions shows new
activity; removing an added project moves its sessions to the next project
that holds them.

Joining adds a folder, on this host or a paired one, to an existing project:
'project add <path> --host <host> --join <project>'. The folders are then one
project on every paired host, with one lead, who may run on any of them, and
one ledger, kept by the host that had the project. A project without a
repository key gets a shared key the first time a folder joins it, and keeps
it when renamed. A folder in a repository with a remote, a folder joined to
another project, and a folder whose project has its own lead or ledger cannot
join. Unjoining makes the folder a project of its own again; the project
keeps its lead and ledger.

Linking joins one project into another: its sessions, lead and ledger become
the second project's. A link between two repositories with remotes holds on
every paired host; a link naming a folder without one holds on this host. A
project that already has a lead or a ledger board of its own cannot be joined
into another; link the other way round. Unlinking makes it a project of its
own again.

mcp off keeps the Agenthail tools from the project's Claude sessions that
Agenthail did not start, such as Claude in a plain terminal; sessions
Agenthail starts keep them. Like a link, it holds on every paired host for a
repository with a remote and on this host for a folder without one.

worktree-base is the ref a session started in its own worktree without a base
starts from, such as origin/main; a remote's branch is fetched first, and the
start is refused when the fetch fails. An explicit base still wins. Without
it, the worktree starts from the HEAD of the folder it was started from.
worktree-prefix starts the branch of such a session started without a branch
name, in place of ah/. Both are read on the host that makes the worktree and
hold where mcp off would.

rules are the project's standing rules, at most 4096 bytes of text, read from
--file (- for stdin). Every session in the project is given them when it
starts, after a compaction or /clear, and at its next turn once they change;
a resumed session is given them only if they changed. The person and the
project's lead set them; like mcp, they hold on every paired host for a
repository with a remote. Without --file or --clear it shows them.

account sets the proxy account the project's Claude or Codex sessions use,
from the accounts of the proxy their config root or Codex home goes through
(--proxy names the proxy when several are configured). New sessions start on
it, and a session follows it until 'thread account' pins one of its own;
switching never changes a session's config root. Agenthail gives the account
a model prefix on its proxy if it has none. Like mcp, it holds on every
paired host for a repository with a remote.`

type projectHost struct {
	ID    string `json:"id"`
	Name  string `json:"name"`
	State string `json:"state,omitempty"`
}

type projectCheckout struct {
	Host         projectHost `json:"host"`
	ProjectID    string      `json:"projectId"`
	RootPath     string      `json:"rootPath"`
	Added        bool        `json:"added"`
	SessionCount int         `json:"sessionCount"`
	Archived     bool        `json:"archived"`
	LinkedFrom   *projectRef `json:"linkedFrom,omitempty"`
}

type projectCoordinator struct {
	Host      projectHost `json:"host"`
	Name      string      `json:"name"`
	Surface   string      `json:"surface"`
	SessionID string      `json:"sessionId,omitempty"`
	ChangedBy string      `json:"changedBy,omitempty"`
	ChangedAt time.Time   `json:"changedAt"`
}

type projectRow struct {
	ID             string                        `json:"id"`
	DisplayName    string                        `json:"displayName"`
	Kind           string                        `json:"kind"`
	Checkouts      []projectCheckout             `json:"checkouts"`
	Coordinators   []projectCoordinator          `json:"coordinators"`
	LastActive     time.Time                     `json:"lastActive,omitzero"`
	SessionCount   int                           `json:"sessionCount"`
	Archived       bool                          `json:"archived"`
	Linked         []projectRef                  `json:"linked,omitempty"`
	LinkHeld       string                        `json:"linkHeld,omitempty"`
	SameHistory    []projectRef                  `json:"sameHistory,omitempty"`
	MoveRefused    *registry.ProjectMoveRefusal  `json:"moveRefused,omitempty"`
	MCP            string                        `json:"mcp,omitempty"`
	WorktreeBase   string                        `json:"worktreeBase,omitempty"`
	WorktreePrefix string                        `json:"worktreePrefix,omitempty"`
	Rules          *projectRules                 `json:"rules,omitempty"`
	Accounts       map[string]*projectAccountPin `json:"accounts,omitempty"`
}

// lead names the project's coordinator as this host addresses it, "-" when it
// has none, and marks a conflict when several hosts each have one;
// 'coordinator list' names them.
func (p projectRow) lead() string {
	refs := make([]string, 0, len(p.Coordinators))
	for _, coordinator := range p.Coordinators {
		ref := "@" + coordinator.Name
		if coordinator.Host.State != "local" {
			ref = coordinator.Host.Name + "::" + ref
		}
		refs = append(refs, ref)
	}
	switch len(refs) {
	case 0:
		return "-"
	case 1:
		return refs[0]
	default:
		return fmt.Sprintf("conflict (%d)", len(refs))
	}
}

func (p projectRow) hostNames() string {
	names := make([]string, 0, len(p.Checkouts))
	for _, checkout := range p.Checkouts {
		names = append(names, checkout.Host.Name)
	}
	return strings.Join(names, ",")
}

// checkoutNamed finds the checkout a selector names by its id, or by its
// folder on this host.
func (p projectRow) checkoutNamed(selector string) (projectCheckout, bool) {
	folder, _ := filepath.Abs(selector)
	for _, checkout := range p.Checkouts {
		if checkout.ProjectID == selector || (checkout.Host.State == "local" && checkout.RootPath == folder) {
			return checkout, true
		}
	}
	return projectCheckout{}, false
}

// rootPath is this host's checkout, else the first one listed.
func (p projectRow) rootPath() string {
	for _, checkout := range p.Checkouts {
		if checkout.Host.State == "local" {
			return checkout.RootPath
		}
	}
	if len(p.Checkouts) == 0 {
		return ""
	}
	return p.Checkouts[0].RootPath
}

func (a *App) cmdProject(args []string) error {
	positional := stripFlags(args)
	if hasFlag(args, "--help") || len(positional) == 0 {
		fmt.Println(projectUsage)
		return nil
	}
	ctx, cancel, err := a.deadlineContext(a.DefaultTimeout)
	if err != nil {
		return err
	}
	defer cancel()
	client, err := a.daemonAPI()
	if err != nil {
		return err
	}
	jsonOut := hasFlag(args, "--json")
	switch positional[0] {
	case "list", "ls":
		projects, err := daemonProjects(ctx, client)
		if err != nil {
			return err
		}
		if !hasFlag(args, "--all") {
			visible := projects[:0]
			for _, project := range projects {
				if !project.Archived {
					visible = append(visible, project)
				}
			}
			projects = visible
		}
		if jsonOut {
			return emit(map[string]any{"projects": projects})
		}
		if len(projects) == 0 {
			fmt.Println("no projects found")
			return nil
		}
		fmt.Printf("%-24s %-20s %-24s %-8s %-10s %s\n", "PROJECT", "HOSTS", "LEAD", "SESSIONS", "LAST", "ROOT")
		for _, project := range projects {
			name := project.DisplayName
			if project.Archived {
				name += " (archived)"
			}
			fmt.Printf("%-24s %-20s %-24s %-8d %-10s %s\n", truncate(name, 24), truncate(project.hostNames(), 20), truncate(project.lead(), 24), project.SessionCount, relTime(project.LastActive), project.rootPath())
			for _, note := range append(project.linkNotes(), append(project.worktreeNotes(), project.accountNotes()...)...) {
				fmt.Printf("  %s\n", note)
			}
			if refused := project.MoveRefused; refused != nil {
				fmt.Printf("  kept apart from %s: %s\n", strings.TrimPrefix(refused.To, hosts.RepositoryPrefix), refused.Reason)
			}
		}
		return nil
	case "link", "unlink":
		return a.cmdProjectLink(ctx, client, positional, jsonOut)
	case "mcp":
		return a.cmdProjectSetting(ctx, client, positional, jsonOut)
	case "rules":
		return a.cmdProjectRules(ctx, client, args, positional, jsonOut)
	case "account":
		return a.cmdProjectAccountSetting(ctx, client, args, positional, jsonOut)
	case registry.ProjectSettingWorktreeBase, registry.ProjectSettingWorktreePrefix:
		return a.cmdProjectWorktreeSetting(ctx, client, positional, hasFlag(args, "--clear"), jsonOut)
	case "add":
		if len(positional) != 2 {
			return fmt.Errorf("%s", projectUsage)
		}
		payload := map[string]any{"action": "project-add", "path": positional[1]}
		if title := strings.TrimSpace(flagVal(args, "--name")); title != "" {
			payload["title"] = title
		}
		if host := strings.TrimSpace(flagVal(args, "--host")); host != "" {
			payload["host"] = host
		} else if absolute, err := filepath.Abs(positional[1]); err == nil {
			payload["path"] = absolute
		}
		if join := strings.TrimSpace(flagVal(args, "--join")); join != "" {
			projects, err := daemonProjects(ctx, client)
			if err != nil {
				return err
			}
			target, err := a.linkTarget(projects, join)
			if err != nil {
				return err
			}
			payload["join"] = target.ID
		}
		var answer struct {
			Project struct {
				DisplayName string `json:"displayName"`
				RootPath    string `json:"rootPath"`
				Kind        string `json:"kind"`
			} `json:"project"`
			Created bool `json:"created"`
		}
		if err := a.gatedProjectAction(ctx, client, payload, &answer); err != nil {
			return err
		}
		if jsonOut {
			return emit(answer)
		}
		if !answer.Created {
			fmt.Printf("%s is already project %s\n", answer.Project.RootPath, answer.Project.DisplayName)
			return nil
		}
		fmt.Printf("added project %s (%s)\n", answer.Project.DisplayName, answer.Project.RootPath)
		return nil
	case "unjoin":
		if len(positional) != 2 {
			return fmt.Errorf("%s", projectUsage)
		}
		projects, err := daemonProjects(ctx, client)
		if err != nil {
			return err
		}
		checkout, err := resolveJoinedCheckout(projects, positional[1], strings.TrimSpace(flagVal(args, "--host")))
		if err != nil {
			return err
		}
		var answer map[string]any
		if err := a.gatedProjectAction(ctx, client, map[string]any{"action": "project-unjoin", "projectId": checkout.ProjectID}, &answer); err != nil {
			return err
		}
		if jsonOut {
			return emit(answer)
		}
		fmt.Printf("unjoined %s on %s; it is a project of its own again\n", checkout.RootPath, checkout.Host.Name)
		return nil
	case "remove", "rm":
		if len(positional) != 2 {
			return fmt.Errorf("%s", projectUsage)
		}
		projects, err := daemonProjects(ctx, client)
		if err != nil {
			return err
		}
		checkout, err := resolveAddedCheckout(projects, positional[1])
		if err != nil {
			return err
		}
		var answer map[string]any
		if err := a.gatedProjectAction(ctx, client, map[string]any{"action": "project-remove", "projectId": checkout.ProjectID}, &answer); err != nil {
			return err
		}
		if jsonOut {
			return emit(answer)
		}
		fmt.Printf("removed project %s on %s\n", checkout.RootPath, checkout.Host.Name)
		return nil
	case "rename":
		if len(positional) != 3 {
			return fmt.Errorf("%s", projectUsage)
		}
		projects, err := daemonProjects(ctx, client)
		if err != nil {
			return err
		}
		project, err := resolveProject(projects, positional[1])
		if err != nil {
			return err
		}
		var answer map[string]any
		if err := a.gatedProjectAction(ctx, client, map[string]any{"action": "project-rename", "projectId": project.ID, "title": positional[2]}, &answer); err != nil {
			return err
		}
		if jsonOut {
			return emit(answer)
		}
		fmt.Printf("renamed project %s to %s\n", project.DisplayName, strings.TrimSpace(positional[2]))
		return nil
	case "archive", "unarchive":
		if len(positional) != 2 {
			return fmt.Errorf("%s", projectUsage)
		}
		projects, err := daemonProjects(ctx, client)
		if err != nil {
			return err
		}
		project, err := resolveProject(projects, positional[1])
		if err != nil {
			return err
		}
		var answer map[string]any
		target := project.ID
		if checkout, found := project.checkoutNamed(positional[1]); found {
			target = checkout.ProjectID
		}
		if err := a.gatedProjectAction(ctx, client, map[string]any{"action": "project-" + positional[0], "projectId": target}, &answer); err != nil {
			return err
		}
		if jsonOut {
			return emit(answer)
		}
		fmt.Printf("%sd project %s\n", positional[0], project.DisplayName)
		return nil
	default:
		return fmt.Errorf("%s", projectUsage)
	}
}

func daemonProjects(ctx context.Context, client *daemonAPIClient) ([]projectRow, error) {
	var snapshot struct {
		Projects []projectRow `json:"projects"`
	}
	if err := client.getJSON(ctx, "/api/v1/snapshot", nil, &snapshot); err != nil {
		return nil, fmt.Errorf("read projects: %w", err)
	}
	return snapshot.Projects, nil
}

// resolveProject matches a project id or one of its checkouts' ids exactly,
// then this host's checkout folder, then a display name ignoring case. A name
// shared by several projects is an error, never a pick.
func resolveProject(projects []projectRow, selector string) (projectRow, error) {
	for _, project := range projects {
		if project.ID == selector {
			return project, nil
		}
		if _, found := project.checkoutNamed(selector); found {
			return project, nil
		}
	}
	var named []projectRow
	for _, project := range projects {
		if strings.EqualFold(project.DisplayName, selector) {
			named = append(named, project)
		}
	}
	switch len(named) {
	case 0:
		return projectRow{}, fmt.Errorf("no project matched %q; a project's id can change, for example after its repository's origin changed; see 'agenthail project list --all' for the current ones", selector)
	case 1:
		return named[0], nil
	}
	labels := make([]string, 0, len(named))
	for _, project := range named {
		labels = append(labels, fmt.Sprintf("%s on %s (%s)", project.rootPath(), project.hostNames(), project.ID))
	}
	return projectRow{}, fmt.Errorf("project %q is ambiguous: %s; use its id", selector, strings.Join(labels, ", "))
}

func (a *App) gatedProjectAction(ctx context.Context, client *daemonAPIClient, payload map[string]any, answer any) error {
	if err := a.personAction(ctx, daemonapi.PersonActionAPI, payload); err != nil {
		return err
	}
	return projectAction(ctx, client, payload, answer)
}

func projectAction(ctx context.Context, client *daemonAPIClient, payload map[string]any, answer any) error {
	data, status, err := client.action(ctx, payload)
	if err != nil {
		return err
	}
	if status != http.StatusOK {
		return actionError(data)
	}
	return json.Unmarshal(data, answer)
}

var threadMarks = map[string]string{"archive": "archived", "unarchive": "unarchived", "pin": "pinned", "unpin": "unpinned"}

func (a *App) cmdThreadArchive(args []string) error {
	positional := stripFlags(args)
	if len(positional) != 2 {
		return fmt.Errorf("usage: agenthail thread <archive|unarchive|pin|unpin> <target> [--json]")
	}
	answer, err := a.threadSessionAction(positional[1], map[string]any{"action": "session-" + positional[0]})
	if err != nil {
		return err
	}
	if hasFlag(args, "--json") {
		return emit(answer)
	}
	fmt.Printf("%s %s\n", threadMarks[positional[0]], positional[1])
	if run, _ := answer["run"].(map[string]any); run != nil {
		if leftovers, _ := run["leftovers"].(map[string]any); leftovers != nil {
			if summary, _ := leftovers["summary"].(string); summary != "" {
				fmt.Println(summary)
			}
		}
	}
	return nil
}

func (a *App) threadSessionAction(target string, payload map[string]any) (map[string]any, error) {
	ctx, cancel, err := a.deadlineContext(a.DefaultTimeout)
	if err != nil {
		return nil, err
	}
	defer cancel()
	session, _, remote, err := a.resolveAnyTarget(ctx, target)
	if err != nil {
		return nil, err
	}
	if action, _ := payload["action"].(string); action == "session-archive" || action == "session-unarchive" {
		_, err = a.payloadScope(ctx, "control", map[string]any{"action": action, "sessionId": relayEnd(session, remote)})
	} else {
		err = a.controlScope(ctx, session, remote)
	}
	if err != nil {
		return nil, err
	}
	if remote != nil {
		payload["sessionId"] = remote.ID
	} else {
		payload["sessionId"] = session.ID
	}
	client, err := a.daemonAPI()
	if err != nil {
		return nil, err
	}
	var answer map[string]any
	if err := projectAction(ctx, client, payload, &answer); err != nil {
		return nil, err
	}
	return answer, nil
}

// resolveAddedCheckout picks the one added checkout a selector names: the
// checkout itself by id or folder, else the project's only added checkout,
// preferring this host's.
func resolveJoinedCheckout(projects []projectRow, selector, host string) (projectCheckout, error) {
	project, err := resolveProject(projects, selector)
	if err != nil {
		return projectCheckout{}, err
	}
	if checkout, found := project.checkoutNamed(selector); found && checkout.Added && host == "" {
		return checkout, nil
	}
	var local, remote []projectCheckout
	for _, checkout := range project.Checkouts {
		switch {
		case !checkout.Added:
		case host != "" && !strings.EqualFold(checkout.Host.Name, host) && checkout.Host.ID != host:
		case checkout.Host.State == "local":
			local = append(local, checkout)
		default:
			remote = append(remote, checkout)
		}
	}
	candidates := local
	if len(candidates) == 0 {
		candidates = remote
	}
	switch len(candidates) {
	case 0:
		return projectCheckout{}, fmt.Errorf("project %s has no added folder there to unjoin", project.DisplayName)
	case 1:
		return candidates[0], nil
	}
	labels := make([]string, 0, len(candidates))
	for _, checkout := range candidates {
		labels = append(labels, fmt.Sprintf("%s on %s (%s)", checkout.RootPath, checkout.Host.Name, checkout.ProjectID))
	}
	return projectCheckout{}, fmt.Errorf("project %s is added in several folders: %s; unjoin one by its id, folder or --host", project.DisplayName, strings.Join(labels, ", "))
}

func resolveAddedCheckout(projects []projectRow, selector string) (projectCheckout, error) {
	project, err := resolveProject(projects, selector)
	if err != nil {
		return projectCheckout{}, err
	}
	if checkout, found := project.checkoutNamed(selector); found && checkout.Added {
		return checkout, nil
	}
	var local, remote []projectCheckout
	for _, checkout := range project.Checkouts {
		if !checkout.Added {
			continue
		}
		if checkout.Host.State == "local" {
			local = append(local, checkout)
		} else {
			remote = append(remote, checkout)
		}
	}
	candidates := local
	if len(candidates) == 0 {
		candidates = remote
	}
	switch len(candidates) {
	case 0:
		return projectCheckout{}, fmt.Errorf("project %s was not added, so it cannot be removed; archive it to hide it", project.DisplayName)
	case 1:
		return candidates[0], nil
	}
	labels := make([]string, 0, len(candidates))
	for _, checkout := range candidates {
		labels = append(labels, fmt.Sprintf("%s on %s (%s)", checkout.RootPath, checkout.Host.Name, checkout.ProjectID))
	}
	return projectCheckout{}, fmt.Errorf("project %s is added in several folders: %s; remove one by its id or folder", project.DisplayName, strings.Join(labels, ", "))
}
