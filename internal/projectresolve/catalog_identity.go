package projectresolve

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/project"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/workspace"
)

const (
	CatalogProjectGit    = "git"
	CatalogProjectFolder = "folder"
)

// CatalogProject is the project a session belongs to. ID is Key when the
// project has one, so every host's checkout of it is one project; otherwise
// it is LocalID, this host's own id for it.
type CatalogProject struct {
	ID          string              `json:"id"`
	LocalID     string              `json:"localId"`
	DisplayName string              `json:"displayName"`
	RootPath    string              `json:"rootPath"`
	Kind        string              `json:"kind"`
	Added       bool                `json:"added,omitempty"`
	Key         string              `json:"key,omitempty"`
	Repository  *project.Repository `json:"repository,omitempty"`
	Archived    bool                `json:"archived,omitempty"`
	History     *CatalogHistory     `json:"history,omitempty"`
	// LinkedFrom is the project this checkout belongs to before a link joins
	// it into ID.
	LinkedFrom *CatalogProjectRef `json:"linkedFrom,omitempty"`
}

// CatalogHistory places a project in its repository's history: two projects
// whose repositories share a root commit, at the same folder, hold the same
// work. MainRoot tells two projects in one repository on a host, such as a
// worktree and its checkout, from two clones of it.
type CatalogHistory struct {
	RootCommits []string `json:"rootCommits"`
	Path        string   `json:"path,omitempty"`
	MainRoot    string   `json:"mainRoot"`
}

func (h *CatalogHistory) RootCommitList() []string {
	if h == nil {
		return nil
	}
	return h.RootCommits
}

type CatalogProjectRef struct {
	ID          string `json:"id"`
	DisplayName string `json:"displayName"`
}

type CatalogCheckout struct {
	ID           string `json:"id"`
	Path         string `json:"path"`
	Branch       string `json:"branch,omitempty"`
	DetachedHead string `json:"detachedHead,omitempty"`
	IsMain       bool   `json:"isMain"`
	Dirty        bool   `json:"dirty"`
}

type CatalogIdentity struct {
	Project  *CatalogProject
	Checkout CatalogCheckout
	Problem  string
	// Carried reports a folder no added project holds that is gone, or whose
	// repository can no longer be read where the git project its session held
	// was: a folder being removed loses its .git before it goes, and a read
	// that starts before the removal can end with neither a remote nor a
	// commit. What surrounds such a folder says nothing of where its session
	// belongs, so Project is the one the session held before, or, for a gone
	// folder of a session never placed, the one of the nearest folder that
	// remains.
	Carried bool
}

const (
	problemWorkspaceUnavailable  = "workspace path is unavailable"
	problemRepositoryUnavailable = "repository identity is unavailable"
	// problemRepositoryUnanswered is a repository read git did not finish in
	// time, which says nothing of the folder, so it is read again soon.
	problemRepositoryUnanswered = "repository did not answer in time"
	// problemCheckoutUnanswered is a checkout read git did not finish in
	// time: its branch and status are unknown, not absent.
	problemCheckoutUnanswered = "repository head did not answer in time"
)

// ProjectResolved reports that Project was read from the folder, not carried
// over from what a session held before because the folder could not be read.
func (identity CatalogIdentity) ProjectResolved() bool {
	return identity.Problem != problemWorkspaceUnavailable && identity.Problem != problemRepositoryUnavailable && identity.Problem != problemRepositoryUnanswered
}

// catalogIdentityTTL bounds how long a resolved workspace identity is reused.
// A change to the git state it was read from invalidates it sooner; working
// tree edits that touch none of it show up in Dirty once the entry expires.
const catalogIdentityTTL = 2 * time.Minute

const CatalogIdentityGitTimeout = 3 * time.Second

const catalogIdentityRetryBackoff = 5 * time.Second

// catalogIdentityRefreshes bounds the git work re-resolving expired
// identities in the background at once.
const catalogIdentityRefreshes = 4

// CatalogIdentityCache resolves each workspace path once, then serves it
// while at most one background refresh per path re-reads an entry that
// expired or whose HEAD or index changed. A discovery pass runs git only for
// a path it has never seen or whose repository config changed.
type CatalogIdentityCache struct {
	mu      sync.Mutex
	entries map[string]catalogIdentityEntry
	// known keeps the last resolved project per path past the TTL, so a git
	// failure that is not "not a repository" never moves a session.
	known        map[string]*CatalogProject
	projects     []registry.ProjectRecord
	remembered   map[string]registry.RememberedRepositoryKey
	links        ProjectLinkSet
	generation   uint64
	repositories *CatalogRepositoryCache
	roots        map[string]catalogRootEntry
	leadStamps   map[string]string
	refreshing   map[string]struct{}
	slots        chan struct{}
	inflight     sync.WaitGroup
	// Changed runs after a background refresh changed a path's identity.
	Changed     func()
	ObserveRoot func(root, key string, rootCommits []string)
}

type catalogRootEntry struct {
	key        string
	repository []byte
	history    *CatalogHistory
	gitDirs    catalogGitDirs
	gitStamp   string
	resolvedAt time.Time
}

type catalogIdentityEntry struct {
	identity CatalogIdentity
	gitDirs  catalogGitDirs
	gitStamp string
	// configStamp fingerprints the repository config alone: a remote change
	// moves the session to another project, so it re-resolves at once.
	configStamp string
	resolvedAt  time.Time
	usedAt      time.Time
	// retryAt is when an entry git did not finish reading is read again;
	// zero for an entry that waits out the TTL.
	retryAt time.Time
}

func NewCatalogIdentityCache() *CatalogIdentityCache {
	return &CatalogIdentityCache{entries: map[string]catalogIdentityEntry{}, known: map[string]*CatalogProject{}, repositories: &CatalogRepositoryCache{entries: map[string]catalogRepositoryEntry{}}, roots: map[string]catalogRootEntry{}, leadStamps: map[string]string{}, refreshing: map[string]struct{}{}, slots: make(chan struct{}, catalogIdentityRefreshes)}
}

// Generation changes whenever the added projects or links change, so a
// project a session was given before it may now be wrong.
func (c *CatalogIdentityCache) Generation() uint64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.generation
}

// Wait returns once no background refresh is running.
func (c *CatalogIdentityCache) Wait() { c.inflight.Wait() }

// SetProjects replaces the added projects. A changed set drops the cached
// identities, since a path may now belong to another project.
func (c *CatalogIdentityCache) SetProjects(records []registry.ProjectRecord) {
	added := make([]registry.ProjectRecord, 0, len(records))
	for _, record := range records {
		if record.Added {
			added = append(added, record)
		}
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if slices.EqualFunc(c.projects, added, func(left, right registry.ProjectRecord) bool {
		return left.ID == right.ID && left.WorkspaceRoot == right.WorkspaceRoot && left.Title == right.Title && left.Key == right.Key && left.Worktree == right.Worktree
	}) {
		return
	}
	c.projects = added
	c.generation++
	c.entries = map[string]catalogIdentityEntry{}
}

// SetRememberedKeys replaces the keys folders keep after losing their
// remote. A change drops the cached identities and folder reads.
func (c *CatalogIdentityCache) SetRememberedKeys(keys map[string]registry.RememberedRepositoryKey) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if maps.Equal(c.remembered, keys) {
		return
	}
	c.remembered = keys
	c.generation++
	c.entries = map[string]catalogIdentityEntry{}
	c.roots = map[string]catalogRootEntry{}
	c.leadStamps = map[string]string{}
}

func (c *CatalogIdentityCache) SetLinks(links ProjectLinkSet) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.links.equal(links) {
		c.links = links
		return
	}
	c.links = links
	c.generation++
	c.entries = map[string]catalogIdentityEntry{}
	c.known = map[string]*CatalogProject{}
}

// RootRepository reads the key and repository of an added project's folder.
// ok is false when git failed for a reason other than the folder being
// outside a repository, so the stored key is kept.
func (c *CatalogIdentityCache) RootRepository(ctx context.Context, root string, now time.Time) (key string, repository []byte, ok bool) {
	c.mu.Lock()
	entry, found := c.roots[root]
	c.mu.Unlock()
	if found && now.Sub(entry.resolvedAt) < catalogIdentityTTL && catalogRootStamp(entry.gitDirs) == entry.gitStamp {
		return entry.key, entry.repository, true
	}
	return c.readRoot(ctx, root, now)
}

// LeadRootKey reads the key and history of a lead's folder, a repository's
// main checkout no added project holds, running git only for a folder it has
// not read or whose git config or history files changed since. A folder
// without a remote gets the key it keeps.
func (c *CatalogIdentityCache) LeadRootKey(ctx context.Context, root string, now time.Time) (key string, history *CatalogHistory, ok bool) {
	c.mu.Lock()
	entry, found := c.roots[root]
	stamp, stamped := c.leadStamps[root]
	c.mu.Unlock()
	if !found || !stamped || leadRootStamp(root, entry.gitDirs) != stamp {
		if _, _, ok = c.readRoot(ctx, root, now); !ok {
			return "", nil, false
		}
		c.mu.Lock()
		entry = c.roots[root]
		c.leadStamps[root] = leadRootStamp(root, entry.gitDirs)
		c.mu.Unlock()
	}
	key = entry.key
	if key == "" && entry.history != nil && entry.history.MainRoot == root {
		c.mu.Lock()
		key = rememberedKey(c.remembered, root, entry.history.RootCommits)
		c.mu.Unlock()
	}
	return key, entry.history, true
}

// leadRootStamp watches the folder's own .git while it is not a repository,
// so a git init there is read.
func leadRootStamp(root string, dirs catalogGitDirs) string {
	if dirs.common == "" {
		dirs.common = filepath.Join(root, ".git")
	}
	return catalogRootStamp(dirs)
}

func (c *CatalogIdentityCache) readRoot(ctx context.Context, root string, now time.Time) (key string, repository []byte, ok bool) {
	resolved, notRepository, err := ResolveCatalogRepository(ctx, root, c.repositories, CatalogIdentityGitTimeout)
	if err != nil && !notRepository {
		return "", nil, false
	}
	var dirs catalogGitDirs
	var history *CatalogHistory
	if err == nil {
		dirs.common = resolved.commonDir
		key = resolved.Key(root)
		if key != "" {
			repository, _ = json.Marshal(resolved.Repository)
		}
		history = resolved.history(root)
	}
	c.mu.Lock()
	c.roots[root] = catalogRootEntry{key: key, repository: repository, history: history, gitDirs: dirs, gitStamp: catalogRootStamp(dirs), resolvedAt: now}
	c.mu.Unlock()
	return key, repository, true
}

// RootHistory is where the repository's history places an added project's
// folder, as RootRepository last read it; nil before it has.
func (c *CatalogIdentityCache) RootHistory(root string) *CatalogHistory {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.roots[root].history
}

// Identity resolves a session's project and checkout. prior reads the project
// last stored for the session; it is used when git fails and this cache has
// never resolved the path.
func (c *CatalogIdentityCache) Identity(ctx context.Context, session surface.Session, now time.Time, prior func() *CatalogProject) CatalogIdentity {
	path, err := catalogSessionPath(session.Cwd)
	if err != nil || path == "" {
		return CatalogIdentity{Project: prior(), Problem: problemWorkspaceUnavailable}
	}
	c.mu.Lock()
	entry, found := c.entries[path]
	if found {
		entry.usedAt = now
		c.entries[path] = entry
	}
	c.mu.Unlock()
	if !found || catalogConfigStamp(entry.gitDirs) != entry.configStamp {
		return c.resolve(ctx, path, now, prior)
	}
	moved := catalogGitStamp(entry.gitDirs) != entry.gitStamp
	retrying := !entry.retryAt.IsZero() && !now.Before(entry.retryAt)
	if moved || retrying || now.Sub(entry.resolvedAt) >= catalogIdentityTTL {
		c.refreshLater(ctx, path, now, prior, !moved && entry.gitDirs.checkout != "" && entry.identity.Problem == "")
	}
	return entry.identity
}

// resolve reads path's identity with git and caches it, a failed read too,
// so a workspace whose git fails is retried once per TTL rather than on
// every discovery pass. A checkout read git did not finish in time keeps the
// checkout last read when none of the git state it was read from has moved,
// and is retried on the next use.
func (c *CatalogIdentityCache) resolve(ctx context.Context, path string, now time.Time, prior func() *CatalogProject) CatalogIdentity {
	c.mu.Lock()
	projects, remembered, links, generation := c.projects, c.remembered, c.links, c.generation
	c.mu.Unlock()
	identity, gitDirs, transient := resolveUnlinkedCatalogIdentity(ctx, path, projects, remembered, c.repositories)
	if project := identity.Project; !transient && project != nil && !project.Added && project.Key != "" && c.ObserveRoot != nil {
		c.ObserveRoot(project.RootPath, project.Key, project.History.RootCommitList())
	}
	switch {
	case transient:
		identity.Project = c.lastProject(path, prior)
	case identity.Carried:
		if held := c.lastProject(path, prior); held != nil {
			identity.Project = held
		}
	case unreadRepository(identity):
		if held := c.lastProject(path, prior); keepsHeldProject(held, identity.Project, path) {
			identity.Project, identity.Carried = held, true
		}
	}
	identity.Project = links.applyOwn(identity.Project)
	c.mu.Lock()
	defer c.mu.Unlock()
	unanswered := identity.Problem == problemCheckoutUnanswered
	gitStamp := catalogGitStamp(gitDirs)
	if last, found := c.entries[path]; unanswered && found && last.gitDirs == gitDirs && last.gitStamp == gitStamp && last.identity.Checkout.Path == identity.Checkout.Path {
		identity.Checkout = last.identity.Checkout
	}
	if generation != c.generation {
		return identity
	}
	if !transient {
		c.known[path] = identity.Project
	}
	var retryAt time.Time
	switch identity.Problem {
	case problemCheckoutUnanswered:
		retryAt = now
	case problemRepositoryUnanswered:
		retryAt = now.Add(catalogIdentityRetryBackoff)
	}
	c.entries[path] = catalogIdentityEntry{identity: identity, gitDirs: gitDirs, gitStamp: gitStamp, configStamp: catalogConfigStamp(gitDirs), resolvedAt: now, usedAt: now, retryAt: retryAt}
	return identity
}

// unreadRepository is a folder in no repository, or in one whose remote,
// commits and head git could not read. A new repository has no remote or
// commit either, but its head reads.
func unreadRepository(identity CatalogIdentity) bool {
	found := identity.Project
	return found == nil || found.Kind == CatalogProjectGit && !found.Added && found.Key == "" && found.History == nil && identity.Problem != ""
}

func keepsHeldProject(held, found *CatalogProject, path string) bool {
	if held == nil || held.Kind != CatalogProjectGit || held.Added || !catalogWithin(held.RootPath, path) {
		return false
	}
	return found == nil || found.RootPath == held.RootPath
}

// lastProject is the project path last resolved to, or the one the session
// last stored when this cache has not resolved path.
func (c *CatalogIdentityCache) lastProject(path string, prior func() *CatalogProject) *CatalogProject {
	c.mu.Lock()
	known, found := c.known[path]
	c.mu.Unlock()
	if found {
		return known
	}
	return prior()
}

// refreshLater re-resolves path in the background unless a refresh of it is
// already running or every refresh slot is taken; a later pass retries. With
// dirtyOnly, git state the stamp covers has not moved, so only Dirty is read.
func (c *CatalogIdentityCache) refreshLater(ctx context.Context, path string, now time.Time, prior func() *CatalogProject, dirtyOnly bool) {
	c.mu.Lock()
	if _, running := c.refreshing[path]; running {
		c.mu.Unlock()
		return
	}
	select {
	case c.slots <- struct{}{}:
	default:
		c.mu.Unlock()
		return
	}
	c.refreshing[path] = struct{}{}
	before := c.entries[path].identity
	c.inflight.Add(1)
	c.mu.Unlock()
	go func() {
		defer c.inflight.Done()
		after, refreshed := CatalogIdentity{}, false
		if dirtyOnly {
			after, refreshed = c.refreshDirty(context.WithoutCancel(ctx), path, now)
		}
		if !refreshed {
			after = c.resolve(context.WithoutCancel(ctx), path, now, prior)
		}
		c.mu.Lock()
		delete(c.refreshing, path)
		<-c.slots
		changed := c.Changed
		c.mu.Unlock()
		if changed != nil && !reflect.DeepEqual(before, after) {
			changed()
		}
	}()
}

// refreshDirty rereads whether path's checkout is dirty and renews its entry;
// false when anything else may have changed, so path is resolved in full.
func (c *CatalogIdentityCache) refreshDirty(ctx context.Context, path string, now time.Time) (CatalogIdentity, bool) {
	c.mu.Lock()
	entry, found := c.entries[path]
	generation := c.generation
	c.mu.Unlock()
	stamp := catalogGitStamp(entry.gitDirs)
	if !found || stamp != entry.gitStamp || catalogNestedRepository(path, entry.identity.Checkout.Path) {
		return CatalogIdentity{}, false
	}
	gitCtx, cancel := context.WithTimeout(ctx, CatalogIdentityGitTimeout)
	defer cancel()
	dirty, err := catalogCheckoutDirty(gitCtx, entry.identity.Checkout.Path)
	if err != nil {
		return CatalogIdentity{}, false
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	current, found := c.entries[path]
	if !found || generation != c.generation || current.resolvedAt != entry.resolvedAt {
		return current.identity, found
	}
	current.identity.Checkout.Dirty = dirty
	current.gitStamp, current.resolvedAt = stamp, now
	c.entries[path] = current
	return current.identity, true
}

// catalogNestedRepository reports a .git between path and its checkout root,
// which makes path part of another repository from the one it resolved to.
func catalogNestedRepository(path, root string) bool {
	inside := root
	if !strings.HasSuffix(inside, string(filepath.Separator)) {
		inside += string(filepath.Separator)
	}
	for dir := path; dir != root && strings.HasPrefix(dir, inside); dir = filepath.Dir(dir) {
		if _, err := os.Lstat(filepath.Join(dir, ".git")); err == nil {
			return true
		}
	}
	return false
}

// Prune forgets the paths no listed session asked for within the TTL.
func (c *CatalogIdentityCache) Prune(now time.Time) {
	c.mu.Lock()
	defer c.mu.Unlock()
	for path, entry := range c.entries {
		if now.Sub(entry.usedAt) >= catalogIdentityTTL {
			delete(c.entries, path)
		}
	}
	for root, entry := range c.roots {
		if now.Sub(entry.resolvedAt) >= catalogIdentityTTL {
			delete(c.roots, root)
		}
	}
}

// catalogGitDirs names the git state an identity was read from: the
// checkout's own git directory, when the identity includes its checkout, and
// the repository's common directory.
type catalogGitDirs struct {
	checkout string
	common   string
}

// catalogGitStamp fingerprints every file an identity's git reads depend on:
// HEAD for the branch or detached commit, the index, the config holding the
// remotes, origin's HEAD, which decides whether the branch is the main one,
// and the refs and files the repository's root commits are read from.
func catalogGitStamp(dirs catalogGitDirs) string {
	files := []catalogGitFile{{dirs.checkout, "HEAD"}, {dirs.checkout, "index"}, {dirs.common, "config"}, {dirs.common, filepath.Join("refs", "remotes", "origin", "HEAD")}}
	return catalogFileStamp(append(files, catalogHistoryFiles(dirs.common)...)...)
}

// catalogHistoryFiles are the files that move when the commit the common
// directory's HEAD reaches, or the parents git sees, change: a reset or
// update-ref of the branch can leave HEAD, the index and the config as they
// were.
func catalogHistoryFiles(common string) []catalogGitFile {
	if common == "" {
		return nil
	}
	files := []catalogGitFile{{common, "HEAD"}, {common, "packed-refs"}, {common, filepath.Join("reftable", "tables.list")}, {common, filepath.Join("refs", "replace")}, {common, "shallow"}, {common, filepath.Join("info", "grafts")}}
	head, err := os.ReadFile(filepath.Join(common, "HEAD"))
	if err != nil {
		return files
	}
	if ref, ok := strings.CutPrefix(strings.TrimSpace(string(head)), "ref: "); ok && strings.HasPrefix(ref, "refs/") && filepath.IsLocal(ref) {
		files = append(files, catalogGitFile{common, filepath.FromSlash(ref)})
	}
	return files
}

// catalogConfigStamp fingerprints the repository config, which holds the
// remote the project key comes from.
func catalogConfigStamp(dirs catalogGitDirs) string {
	return catalogFileStamp(catalogGitFile{dirs.common, "config"})
}

// catalogRootStamp fingerprints what an added folder's key and history are
// read from.
func catalogRootStamp(dirs catalogGitDirs) string {
	return catalogFileStamp(append([]catalogGitFile{{dirs.common, "config"}}, catalogHistoryFiles(dirs.common)...)...)
}

type catalogGitFile struct{ dir, name string }

func catalogFileStamp(files ...catalogGitFile) string {
	readAt := time.Now()
	var stamp strings.Builder
	for _, file := range files {
		if file.dir == "" {
			continue
		}
		if info, err := os.Stat(filepath.Join(file.dir, file.name)); err == nil {
			fmt.Fprintf(&stamp, "%s:%s;", file.name, surface.SettledStamp(info, readAt))
		} else {
			fmt.Fprintf(&stamp, "%s:missing;", file.name)
		}
	}
	return stamp.String()
}

// resolveCatalogIdentity returns the workspace's identity, the git
// directories it was read from (empty outside a repository), and whether the project could not
// be resolved for a reason other than the path not being in a repository.
//
// A session belongs to the deepest added project containing its folder, or
// the same place in the repository's main checkout, so a linked worktree's
// session finds the projects added in the main checkout. Without one, a
// repository is an implicit project at its main checkout.
func resolveCatalogIdentity(ctx context.Context, path string, projects []registry.ProjectRecord, remembered map[string]registry.RememberedRepositoryKey, links ProjectLinkSet, repositories *CatalogRepositoryCache) (CatalogIdentity, catalogGitDirs, bool) {
	identity, dirs, transient := resolveUnlinkedCatalogIdentity(ctx, path, projects, remembered, repositories)
	identity.Project = links.Apply(identity.Project)
	return identity, dirs, transient
}

func resolveUnlinkedCatalogIdentity(ctx context.Context, path string, projects []registry.ProjectRecord, remembered map[string]registry.RememberedRepositoryKey, repositories *CatalogRepositoryCache) (CatalogIdentity, catalogGitDirs, bool) {
	identity := CatalogIdentity{Checkout: CatalogCheckout{ID: catalogPathID("checkout", path), Path: path}}
	existing := nearestExistingDirectory(path)
	repository, notRepository, err := ResolveCatalogRepository(ctx, existing, repositories, CatalogIdentityGitTimeout)
	repository.RememberKey(remembered)
	if err != nil && !notRepository {
		identity.Problem = problemRepositoryUnavailable
		if catalogGitUnanswered(ctx, err) {
			identity.Problem = problemRepositoryUnanswered
		}
		return identity, catalogGitDirs{}, true
	}
	inRepository := err == nil
	if worktree := WorktreeProjectHolding(projects, path); worktree != nil {
		identity.Project = AddedCatalogProject(*deepestCatalogProject(projectsWithin(projects, worktree.WorkspaceRoot), []string{path}), inRepository)
	} else if added := deepestCatalogProject(outsideWorktreeProjects(projects), translatedCandidates(path, repository, inRepository)); added != nil {
		identity.Project = AddedCatalogProject(*added, inRepository && catalogWithin(repository.MainRoot, added.WorkspaceRoot))
	} else if inRepository {
		identity.Project = repository.implicitProject()
	}
	identity.Carried = existing != path && (identity.Project == nil || !identity.Project.Added)
	if !inRepository {
		return identity, catalogGitDirs{}, false
	}
	if identity.Project.Added {
		identity.Project.History = repository.history(identity.Project.RootPath)
	}
	if existing != path || repository.Bare {
		return identity, catalogGitDirs{common: repository.commonDir}, false
	}
	identity.Checkout.Path = repository.Toplevel
	identity.Checkout.ID = catalogPathID("checkout", repository.Toplevel)
	checkoutCtx, cancel := context.WithTimeout(ctx, CatalogIdentityGitTimeout)
	defer cancel()
	if reason := resolveCatalogCheckout(checkoutCtx, &identity.Checkout); reason != "" {
		identity.Problem = reason
	}
	return identity, catalogGitDirs{checkout: repository.gitDir, common: repository.commonDir}, false
}

type CatalogRepository struct {
	Bare bool
	// CommonBare is a bare repository behind the checkout, which then has no
	// main checkout: its linked worktrees are peers.
	CommonBare  bool
	Toplevel    string
	commonDir   string
	gitDir      string
	MainRoot    string
	Repository  *project.Repository
	rootCommits []string
}

// history places root, a folder in this checkout or the main one, in the
// repository's history; nil without commits or outside the repository.
func (repository CatalogRepository) history(root string) *CatalogHistory {
	if len(repository.rootCommits) == 0 {
		return nil
	}
	rel, err := filepath.Rel(repository.MainRoot, repository.Translate(root))
	if err != nil || !filepath.IsLocal(rel) && rel != "." {
		return nil
	}
	path := filepath.ToSlash(rel)
	if path == "." {
		path = ""
	}
	return &CatalogHistory{RootCommits: repository.rootCommits, Path: path, MainRoot: repository.MainRoot}
}

// Translate maps a folder in this checkout to the same folder in the main
// checkout.
func (repository CatalogRepository) Translate(path string) string {
	if !catalogWithin(repository.Toplevel, path) {
		return path
	}
	rel, err := filepath.Rel(repository.Toplevel, catalogFolder(path))
	if err != nil {
		return path
	}
	return filepath.Join(repository.MainRoot, rel)
}

// LinkedWorktreeRoot reports that path is the root of a linked worktree of a
// repository with a main checkout, which is added as a project of its own.
func (repository CatalogRepository) LinkedWorktreeRoot(path string) bool {
	return !repository.Bare && !repository.CommonBare && repository.gitDir != repository.commonDir && repository.Toplevel == path
}

// Key names root, a folder in the main checkout, on every host. A repository
// without a remote has no key.
func (repository CatalogRepository) Key(root string) string {
	if repository.Repository == nil || !catalogWithin(repository.MainRoot, root) {
		return ""
	}
	rel, err := filepath.Rel(repository.MainRoot, catalogFolder(root))
	if err != nil {
		return ""
	}
	return project.Key(repository.Repository.CanonicalKey, filepath.ToSlash(rel))
}

// RememberKey gives a repository without a remote the key this host last
// saw for its main checkout, while its root commits are the ones seen with
// it. A repository without commits, or another repository at that folder,
// gets none.
func (repository *CatalogRepository) RememberKey(keys map[string]registry.RememberedRepositoryKey) {
	if repository.Repository != nil {
		return
	}
	canonical, keyed := strings.CutPrefix(rememberedKey(keys, repository.MainRoot, repository.rootCommits), hosts.RepositoryPrefix)
	if !keyed {
		return
	}
	repository.Repository = &project.Repository{CanonicalKey: canonical, Name: path.Base(canonical)}
}

func rememberedKey(keys map[string]registry.RememberedRepositoryKey, mainRoot string, rootCommits []string) string {
	remembered, found := keys[mainRoot]
	if len(rootCommits) == 0 || !found || remembered.RootCommits != registry.RootCommitsKey(rootCommits) {
		return ""
	}
	canonical, keyed := strings.CutPrefix(remembered.Key, hosts.RepositoryPrefix)
	if !keyed || canonical == "" || strings.Contains(canonical, hosts.Separator) {
		return ""
	}
	return remembered.Key
}

func (repository CatalogRepository) implicitProject() *CatalogProject {
	name := CatalogProjectName(repository.MainRoot)
	if repository.Repository != nil {
		name = repository.Repository.Name
	}
	found := &CatalogProject{LocalID: CatalogImplicitProjectID(repository.MainRoot), DisplayName: name, RootPath: repository.MainRoot, Kind: CatalogProjectGit, Key: repository.Key(repository.MainRoot), Repository: repository.Repository, History: repository.history(repository.MainRoot)}
	found.ID = found.LocalID
	if found.Key != "" {
		found.ID = found.Key
	}
	return found
}

func CatalogImplicitProjectID(mainRoot string) string { return "implicit:" + mainRoot }

func AddedCatalogProject(record registry.ProjectRecord, inRepository bool) *CatalogProject {
	found := &CatalogProject{ID: record.ID, LocalID: record.ID, DisplayName: record.Title, RootPath: record.WorkspaceRoot, Kind: CatalogProjectFolder, Added: true}
	if inRepository || record.Worktree {
		found.Kind = CatalogProjectGit
	}
	if record.Key != "" {
		found.ID, found.Key = record.Key, record.Key
		var repository project.Repository
		if json.Unmarshal(record.Repository, &repository) == nil && repository.CanonicalKey != "" {
			found.Repository = &repository
		}
	}
	return found
}

func translatedCandidates(path string, repository CatalogRepository, inRepository bool) []string {
	if !inRepository {
		return []string{path}
	}
	return []string{path, repository.Translate(path)}
}

// WorktreeProjectHolding is the deepest added worktree project whose folder
// holds path as it is, without reading it as the main checkout.
func WorktreeProjectHolding(projects []registry.ProjectRecord, path string) *registry.ProjectRecord {
	var deepest *registry.ProjectRecord
	for index := range projects {
		if projects[index].Added && projects[index].Worktree && catalogWithin(projects[index].WorkspaceRoot, path) && (deepest == nil || len(projects[index].WorkspaceRoot) > len(deepest.WorkspaceRoot)) {
			deepest = &projects[index]
		}
	}
	return deepest
}

func projectsWithin(projects []registry.ProjectRecord, root string) []registry.ProjectRecord {
	var within []registry.ProjectRecord
	for _, record := range projects {
		if catalogWithin(root, record.WorkspaceRoot) {
			within = append(within, record)
		}
	}
	return within
}

func outsideWorktreeProjects(projects []registry.ProjectRecord) []registry.ProjectRecord {
	var outside []registry.ProjectRecord
	for _, record := range projects {
		if WorktreeProjectHolding(projects, record.WorkspaceRoot) == nil {
			outside = append(outside, record)
		}
	}
	return outside
}

func deepestCatalogProject(projects []registry.ProjectRecord, paths []string) *registry.ProjectRecord {
	var deepest *registry.ProjectRecord
	for index := range projects {
		for _, path := range paths {
			if catalogWithin(projects[index].WorkspaceRoot, path) && (deepest == nil || len(projects[index].WorkspaceRoot) > len(deepest.WorkspaceRoot)) {
				deepest = &projects[index]
			}
		}
	}
	return deepest
}

// catalogFolder is path with its symlinks resolved, as git reports the
// repository's folders; path itself when it cannot be resolved.
func catalogFolder(path string) string {
	if canonical, err := CanonicalCatalogPath(path); err == nil {
		return canonical
	}
	return path
}

func catalogWithin(root, path string) bool {
	within, err := workspace.IsWithin(root, path)
	return err == nil && within
}

// CatalogRepositoryCache holds each repository's identity by its common
// directory: its remote until the config changes, and its root commits while
// the history HEAD reaches only grows. A nil cache reads every time.
type CatalogRepositoryCache struct {
	mu      sync.Mutex
	entries map[string]catalogRepositoryEntry
}

type catalogRepositoryEntry struct {
	repository  *project.Repository
	rootCommits []string
	configStamp string
	history     catalogHistory
}

// catalogHistory is what rev-list's roots depend on beyond HEAD's commit: the
// replace refs, by name and target, and the shallow and graft files that cut
// or rewrite parents.
type catalogHistory struct {
	head     string
	replaced string
	files    string
}

// A repository without commits yet is read again next time, so its first
// commit's root is found without waiting for a change. When HEAD has moved,
// the cached roots still hold if the old HEAD is an ancestor of the new one.
func (repositories *CatalogRepositoryCache) repository(ctx context.Context, commonDir string) (*project.Repository, []string, error) {
	configStamp := catalogFileStamp(catalogGitFile{commonDir, "config"})
	history, err := readCatalogHistory(ctx, commonDir)
	if err != nil {
		return nil, nil, err
	}
	var entry catalogRepositoryEntry
	found := false
	if repositories != nil {
		repositories.mu.Lock()
		entry, found = repositories.entries[commonDir]
		repositories.mu.Unlock()
	}
	repository, roots := entry.repository, entry.rootCommits
	if !found || entry.configStamp != configStamp {
		if repository, err = readCatalogRepository(ctx, commonDir); err != nil {
			return nil, nil, err
		}
	}
	keep := false
	if found && len(roots) > 0 {
		if keep, err = entry.history.extends(ctx, commonDir, history); err != nil {
			return nil, nil, err
		}
	}
	if !keep {
		if roots, err = readCatalogRootCommits(ctx, commonDir); err != nil {
			return nil, nil, err
		}
	}
	if repositories != nil {
		repositories.mu.Lock()
		repositories.entries[commonDir] = catalogRepositoryEntry{repository: repository, rootCommits: roots, configStamp: configStamp, history: history}
		repositories.mu.Unlock()
	}
	return repository, roots, nil
}

func readCatalogHistory(ctx context.Context, commonDir string) (catalogHistory, error) {
	history := catalogHistory{files: catalogFileStamp(catalogGitFile{commonDir, "shallow"}, catalogGitFile{commonDir, filepath.Join("info", "grafts")})}
	output, err := CatalogGit(ctx, commonDir, "rev-parse", "HEAD", "--glob=refs/replace", "--symbolic-full-name", "--glob=refs/replace")
	if err != nil {
		if catalogGitStopped(ctx, err) {
			return catalogHistory{}, err
		}
		return history, nil
	}
	history.head, history.replaced, _ = strings.Cut(output, "\n")
	return history, nil
}

func (cached catalogHistory) extends(ctx context.Context, commonDir string, next catalogHistory) (bool, error) {
	if cached.head == "" || next.head == "" || cached.replaced != next.replaced || cached.files != next.files {
		return false, nil
	}
	if cached.head == next.head {
		return true, nil
	}
	if _, err := CatalogGit(ctx, commonDir, "merge-base", "--is-ancestor", cached.head, next.head); err != nil {
		if catalogGitStopped(ctx, err) {
			return false, err
		}
		return false, nil
	}
	return true, nil
}

// A repository without commits has no roots; running out of time is an error.
func readCatalogRootCommits(ctx context.Context, commonDir string) ([]string, error) {
	output, err := CatalogGit(ctx, commonDir, "rev-list", "--max-parents=0", "HEAD")
	if err != nil {
		if catalogGitStopped(ctx, err) {
			return nil, err
		}
		return nil, nil
	}
	roots := strings.Fields(output)
	slices.Sort(roots)
	return roots, nil
}

// readCatalogRepository reads the remote that names the repository: origin,
// else the first remote by name. It is nil when no remote names one.
func readCatalogRepository(ctx context.Context, commonDir string) (*project.Repository, error) {
	output, err := CatalogGit(ctx, commonDir, "config", "--null", "--get-regexp", `^remote\..*\.url$`)
	if err != nil {
		if isCatalogNoMatch(err) {
			return nil, nil
		}
		return nil, err
	}
	urls := map[string]string{}
	for _, entry := range strings.Split(output, "\x00") {
		name, value, found := strings.Cut(entry, "\n")
		if !found {
			continue
		}
		name = strings.TrimSuffix(strings.TrimPrefix(name, "remote."), ".url")
		if _, seen := urls[name]; !seen {
			urls[name] = value
		}
	}
	repository, ok := project.PickRemote(urls)
	if !ok {
		return nil, nil
	}
	return &repository, nil
}

// nearestExistingDirectory returns path, or its closest ancestor that still
// exists. A session whose worktree was removed keeps the project of the
// repository the worktree lived in.
func nearestExistingDirectory(path string) string {
	for candidate := path; ; candidate = filepath.Dir(candidate) {
		if info, err := os.Stat(candidate); err == nil && info.IsDir() {
			return candidate
		}
		if parent := filepath.Dir(candidate); parent == candidate {
			return candidate
		}
	}
}

// ResolveCatalogRepository reads the checkout root, the shared repository
// directory and the checkout's own git directory. Each is its own git call
// because a path may contain a newline. The main root is the main
// checkout: the parent of a ".git" common directory, the checkout itself
// when it owns its git directory (a submodule), and the common directory of
// a bare repository.
func ResolveCatalogRepository(ctx context.Context, path string, repositories *CatalogRepositoryCache, budget time.Duration) (repository CatalogRepository, notRepository bool, err error) {
	gitCtx, cancel := context.WithTimeout(ctx, budget)
	defer cancel()
	defer func() {
		var gitErr *catalogGitError
		if err != nil && ctx.Err() == nil && errors.Is(gitCtx.Err(), context.DeadlineExceeded) && errors.As(err, &gitErr) && !gitErr.answered() {
			err = &CatalogGitTimeoutError{Path: path, Budget: budget, Step: strings.Join(gitErr.args, " ")}
		}
	}()
	toplevel, err := CatalogGit(gitCtx, path, "rev-parse", "--show-toplevel")
	if err != nil {
		bare, bareErr := isCatalogBare(gitCtx, path, err)
		switch {
		case bareErr != nil:
			err = bareErr
		case bare:
			repository.Bare = true
			toplevel, err = CatalogGit(gitCtx, path, "rev-parse", "--path-format=absolute", "--git-common-dir")
		}
	}
	if err != nil {
		return CatalogRepository{}, isCatalogNonGit(err), err
	}
	if repository.Toplevel, err = CanonicalCatalogPath(toplevel); err != nil {
		return CatalogRepository{}, false, err
	}
	for _, read := range []struct {
		target *string
		args   []string
	}{
		{&repository.commonDir, []string{"rev-parse", "--path-format=absolute", "--git-common-dir"}},
		{&repository.gitDir, []string{"rev-parse", "--absolute-git-dir"}},
	} {
		value, err := CatalogGit(gitCtx, repository.Toplevel, read.args...)
		if err != nil {
			return CatalogRepository{}, false, err
		}
		if *read.target, err = CanonicalCatalogPath(value); err != nil {
			return CatalogRepository{}, false, err
		}
	}
	switch {
	case filepath.Base(repository.commonDir) == ".git":
		repository.MainRoot = filepath.Dir(repository.commonDir)
	case repository.gitDir == repository.commonDir:
		repository.MainRoot = repository.Toplevel
	default:
		repository.MainRoot = repository.commonDir
		bare, err := CatalogGit(gitCtx, repository.commonDir, "rev-parse", "--is-bare-repository")
		if err != nil {
			return CatalogRepository{}, false, err
		}
		repository.CommonBare = bare == "true"
	}
	if repository.Repository, repository.rootCommits, err = repositories.repository(gitCtx, repository.commonDir); err != nil {
		return CatalogRepository{}, false, err
	}
	return repository, false, nil
}

func resolveCatalogCheckout(ctx context.Context, checkout *CatalogCheckout) string {
	root := checkout.Path
	branch, err := CatalogGit(ctx, root, "symbolic-ref", "--quiet", "--short", "HEAD")
	if catalogGitStopped(ctx, err) {
		return problemCheckoutUnanswered
	}
	if err == nil {
		checkout.Branch = branch
		upstream, upstreamErr := CatalogGit(ctx, root, "symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD")
		switch {
		case catalogGitStopped(ctx, upstreamErr):
			return problemCheckoutUnanswered
		case upstreamErr == nil:
			checkout.IsMain = strings.TrimPrefix(upstream, "origin/") == branch
		default:
			checkout.IsMain = branch == "main" || branch == "master"
		}
	} else if head, headErr := CatalogGit(ctx, root, "rev-parse", "HEAD"); headErr == nil {
		checkout.DetachedHead = head
	} else if catalogGitStopped(ctx, headErr) {
		return problemCheckoutUnanswered
	} else {
		return "repository head is unavailable"
	}
	dirty, err := catalogCheckoutDirty(ctx, root)
	if catalogGitStopped(ctx, err) {
		return problemCheckoutUnanswered
	}
	if err != nil {
		return "repository status is unavailable"
	}
	checkout.Dirty = dirty
	return ""
}

func catalogCheckoutDirty(ctx context.Context, root string) (bool, error) {
	porcelain, err := CatalogGit(ctx, root, "status", "--porcelain=v1", "-z", "--untracked-files=normal")
	return porcelain != "", err
}

func CatalogProjectName(root string) string {
	name := filepath.Base(root)
	if trimmed := strings.TrimSuffix(name, ".git"); trimmed != "" {
		return trimmed
	}
	return name
}

func CatalogGit(ctx context.Context, dir string, args ...string) (string, error) {
	command := GitCommand(ctx, dir, args...)
	var stderr strings.Builder
	command.Stderr = &stderr
	output, err := command.Output()
	if err != nil {
		return "", &catalogGitError{args: args, stderr: stderr.String(), err: err}
	}
	return strings.TrimSuffix(string(output), "\n"), nil
}

// catalogSessionPath makes a discovered working directory absolute and
// canonical. Unlike typed input, its bytes are exact, so nothing is trimmed.
// A directory that no longer exists is canonical through its nearest existing
// ancestor, so a removed worktree keeps the same path form as its repository.
func catalogSessionPath(cwd string) (string, error) {
	if cwd == "" {
		return "", nil
	}
	abs, err := filepath.Abs(cwd)
	if err != nil {
		return "", err
	}
	abs = filepath.Clean(abs)
	existing := nearestExistingDirectory(abs)
	resolved, err := filepath.EvalSymlinks(existing)
	if err != nil {
		return abs, nil
	}
	rest, err := filepath.Rel(existing, abs)
	if err != nil {
		return abs, nil
	}
	return filepath.Join(resolved, rest), nil
}

func CanonicalCatalogPath(path string) (string, error) {
	if path == "" {
		return "", fmt.Errorf("empty path")
	}
	cleaned := filepath.Clean(path)
	if resolved, err := filepath.EvalSymlinks(cleaned); err == nil {
		return filepath.Clean(resolved), nil
	}
	if _, err := os.Stat(cleaned); err != nil {
		return "", err
	}
	return cleaned, nil
}

func catalogPathID(prefix, path string) string {
	digest := sha256.Sum256([]byte(path))
	return prefix + "-" + hex.EncodeToString(digest[:12])
}

// CatalogGitTimeoutError is a repository lookup that ran out of time, which
// git itself reports only as being killed.
type CatalogGitTimeoutError struct {
	Path   string
	Budget time.Duration
	Step   string
}

func (e *CatalogGitTimeoutError) Error() string {
	return fmt.Sprintf("git took longer than %s reading %s (git %s)", e.Budget, e.Path, e.Step)
}

type catalogGitError struct {
	args   []string
	stderr string
	err    error
}

func (e *catalogGitError) Error() string {
	return fmt.Sprintf("git %s: %s", strings.Join(e.args, " "), strings.TrimSpace(e.stderr+" "+e.err.Error()))
}

func (e *catalogGitError) Unwrap() error { return e.err }

// answered: git exited on its own, so its error stands even past the budget.
func (e *catalogGitError) answered() bool {
	var exitErr *exec.ExitError
	return errors.As(e.err, &exitErr) && exitErr.Exited()
}

// catalogGitUnanswered is a git read that ran out of its own budget or its
// caller's: git was stopped, or never started because the time was spent. A
// git that answered with an error, or that could not be found, did answer.
func catalogGitUnanswered(ctx context.Context, err error) bool {
	var timeout *CatalogGitTimeoutError
	if errors.As(err, &timeout) {
		return true
	}
	if ctx.Err() == nil {
		return false
	}
	var exitErr *exec.ExitError
	return errors.As(err, &exitErr) && !exitErr.Exited() || errors.Is(err, context.Canceled) || errors.Is(err, context.DeadlineExceeded)
}

func catalogGitStopped(ctx context.Context, err error) bool {
	var gitErr *catalogGitError
	return err != nil && ctx.Err() != nil && !(errors.As(err, &gitErr) && gitErr.answered())
}

// isCatalogNoMatch reports "git config --get-regexp" finding no entry, which
// it says with exit status 1 and nothing on stderr.
func isCatalogNoMatch(err error) bool {
	var gitErr *catalogGitError
	var exitErr *exec.ExitError
	return errors.As(err, &gitErr) && strings.TrimSpace(gitErr.stderr) == "" && errors.As(err, &exitErr) && exitErr.ExitCode() == 1
}

// isCatalogBare reports that git refused --show-toplevel because path is in
// a bare repository, which has no work tree; its common directory stands in
// for the checkout root.
func isCatalogBare(ctx context.Context, path string, err error) (bool, error) {
	var gitErr *catalogGitError
	if !errors.As(err, &gitErr) || !strings.Contains(gitErr.stderr, "must be run in a work tree") {
		return false, nil
	}
	bare, bareErr := CatalogGit(ctx, path, "rev-parse", "--is-bare-repository")
	if catalogGitStopped(ctx, bareErr) {
		return false, bareErr
	}
	return bareErr == nil && bare == "true", nil
}

// isCatalogNonGit reports git's answer that the folder is outside any
// repository. Other failures, such as unreadable metadata or a dubious
// ownership refusal, are transient for identity and keep the last project.
func isCatalogNonGit(err error) bool {
	var gitErr *catalogGitError
	return errors.As(err, &gitErr) && strings.Contains(gitErr.stderr, "not a git repository")
}
