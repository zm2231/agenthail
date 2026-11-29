package daemon

import (
	"bufio"
	"bytes"
	"cmp"
	"context"
	"errors"
	"io/fs"
	"net/http"
	"os"
	"path"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/junegunn/fzf/src/algo"
	"github.com/junegunn/fzf/src/util"
	"github.com/zm2231/agenthail/internal/projectresolve"
)

const (
	sessionFilesListDeadline = 30 * time.Second
	sessionFilesFresh        = 10 * time.Second
	sessionFilesDefaultLimit = 50
	sessionFilesMaxLimit     = 200
	sessionFilesCachedLists  = 8
)

var (
	sessionFilesMaxEntries = 50000
	sessionFilesWait       = 2 * time.Second
)

var initFileScoring = sync.OnceFunc(func() { algo.Init("path") })

type sessionFile struct {
	Path string `json:"path"`
	Dir  bool   `json:"dir"`
}

type sessionFileList struct {
	files     []sessionFile
	truncated bool
	built     time.Time
	indexPath string
	index     time.Time
}

// A listing in progress. A request that stops waiting for it answers with
// the entries found so far.
type pendingFileList struct {
	done chan struct{}
	list *sessionFileList

	mu    sync.Mutex
	files []sessionFile
}

func newPendingFileList() *pendingFileList {
	return &pendingFileList{done: make(chan struct{})}
}

func (p *pendingFileList) add(file sessionFile) bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	if len(p.files) >= sessionFilesMaxEntries {
		return false
	}
	p.files = append(p.files, file)
	return true
}

func (p *pendingFileList) reset() {
	p.mu.Lock()
	p.files = nil
	p.mu.Unlock()
}

func (p *pendingFileList) listed() []sessionFile {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.files
}

func (p *pendingFileList) found() *sessionFileList {
	p.mu.Lock()
	defer p.mu.Unlock()
	return &sessionFileList{files: append([]sessionFile(nil), p.files...), truncated: true}
}

// Only the most recently used checkouts are kept, and concurrent requests for
// one checkout share a single listing. A listing runs to completion, bounded
// by deadline, even when the requests waiting on it stop after wait.
type sessionFileLists struct {
	wait     time.Duration
	deadline time.Duration

	mu       sync.Mutex
	lists    map[string]*sessionFileList
	recent   []string
	building map[string]*pendingFileList
}

func (l *sessionFileLists) get(ctx context.Context, cwd string, now time.Time) *sessionFileList {
	wait := cmp.Or(l.wait, sessionFilesWait)
	l.mu.Lock()
	cached := l.lists[cwd]
	if cached != nil && now.Sub(cached.built) < sessionFilesFresh && modTime(cached.indexPath).Equal(cached.index) {
		l.touch(cwd)
		l.mu.Unlock()
		return cached
	}
	pending := l.building[cwd]
	if pending == nil {
		if l.building == nil {
			l.building = map[string]*pendingFileList{}
		}
		pending = newPendingFileList()
		l.building[cwd] = pending
		buildCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), cmp.Or(l.deadline, sessionFilesListDeadline))
		go func() {
			defer cancel()
			l.build(buildCtx, cwd, pending)
		}()
	}
	l.mu.Unlock()

	timer := time.NewTimer(wait)
	defer timer.Stop()
	select {
	case <-pending.done:
		return pending.list
	case <-timer.C:
		return pending.found()
	case <-ctx.Done():
		return pending.found()
	}
}

func (l *sessionFileLists) build(ctx context.Context, cwd string, pending *pendingFileList) {
	list := buildFileList(ctx, cwd, pending)
	list.built = time.Now()
	l.mu.Lock()
	defer l.mu.Unlock()
	pending.list = list
	delete(l.building, cwd)
	if l.lists == nil {
		l.lists = map[string]*sessionFileList{}
	}
	l.lists[cwd] = list
	l.touch(cwd)
	for len(l.recent) > sessionFilesCachedLists {
		delete(l.lists, l.recent[0])
		l.recent = l.recent[1:]
	}
	close(pending.done)
}

func (l *sessionFileLists) touch(cwd string) {
	for i, recent := range l.recent {
		if recent == cwd {
			l.recent = append(l.recent[:i], l.recent[i+1:]...)
			break
		}
	}
	l.recent = append(l.recent, cwd)
}

var buildFileList = buildSessionFileList

func buildSessionFileList(ctx context.Context, cwd string, out *pendingFileList) *sessionFileList {
	indexPath := gitIndexPath(ctx, cwd)
	index := modTime(indexPath)
	truncated, ok := listGitFiles(ctx, cwd, out)
	if !ok {
		out.reset()
		truncated = walkSessionFiles(ctx, cwd, out)
	}
	return &sessionFileList{files: out.listed(), truncated: truncated, indexPath: indexPath, index: index}
}

func gitIndexPath(ctx context.Context, cwd string) string {
	out, err := projectresolve.GitCommand(ctx, cwd, "rev-parse", "--git-path", "index").Output()
	if err != nil {
		return ""
	}
	index := strings.TrimSpace(string(out))
	if !filepath.IsAbs(index) {
		index = filepath.Join(cwd, index)
	}
	return index
}

func modTime(name string) time.Time {
	if name == "" {
		return time.Time{}
	}
	info, err := os.Stat(name)
	if err != nil {
		return time.Time{}
	}
	return info.ModTime()
}

func listGitFiles(ctx context.Context, cwd string, out *pendingFileList) (truncated, ok bool) {
	if err := projectresolve.GitCommand(ctx, cwd, "rev-parse", "--is-inside-work-tree").Run(); err != nil {
		return false, false
	}
	cmd := projectresolve.GitCommand(ctx, cwd, "ls-files", "--cached", "--others", "--exclude-standard", "-z")
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return false, false
	}
	if err := cmd.Start(); err != nil {
		return false, false
	}
	seen := map[string]bool{}
	scanner := bufio.NewScanner(stdout)
	scanner.Buffer(make([]byte, 64*1024), 1024*1024)
	scanner.Split(splitNUL)
scan:
	for scanner.Scan() {
		name := scanner.Text()
		if name == "" || seen[name] {
			continue
		}
		seen[name] = true
		if !out.add(sessionFile{Path: name}) {
			truncated = true
			break
		}
		for dir := path.Dir(name); dir != "." && !seen[dir+"/"]; dir = path.Dir(dir) {
			seen[dir+"/"] = true
			if !out.add(sessionFile{Path: dir, Dir: true}) {
				truncated = true
				break scan
			}
		}
	}
	_ = cmd.Process.Kill()
	waitErr := cmd.Wait()
	if errors.Is(ctx.Err(), context.DeadlineExceeded) {
		return true, true
	}
	if waitErr != nil && !truncated {
		return false, false
	}
	return truncated, true
}

func splitNUL(data []byte, atEOF bool) (int, []byte, error) {
	if i := bytes.IndexByte(data, 0); i >= 0 {
		return i + 1, data[:i], nil
	}
	if atEOF && len(data) > 0 {
		return len(data), data, nil
	}
	return 0, nil, nil
}

// WalkDir never follows a symlinked directory, so the walk stays inside cwd.
func walkSessionFiles(ctx context.Context, cwd string, out *pendingFileList) (truncated bool) {
	_ = filepath.WalkDir(cwd, func(full string, entry fs.DirEntry, err error) error {
		if full == cwd {
			return err
		}
		if ctx.Err() != nil {
			truncated = true
			return filepath.SkipAll
		}
		if err != nil {
			if entry != nil && entry.IsDir() {
				return filepath.SkipDir
			}
			return nil
		}
		name := entry.Name()
		if entry.IsDir() && (strings.HasPrefix(name, ".") || name == "node_modules") {
			return filepath.SkipDir
		}
		rel, relErr := filepath.Rel(cwd, full)
		if relErr != nil {
			return nil
		}
		if !out.add(sessionFile{Path: filepath.ToSlash(rel), Dir: entry.IsDir()}) {
			truncated = true
			return filepath.SkipAll
		}
		return nil
	})
	return truncated
}

type scoredFile struct {
	file  sessionFile
	score int
}

func matchSessionFiles(files []sessionFile, query string, limit int) []sessionFile {
	query = strings.TrimSpace(query)
	var scored []scoredFile
	if query == "" {
		scored = make([]scoredFile, 0, len(files))
		for _, file := range files {
			scored = append(scored, scoredFile{file: file, score: -strings.Count(file.Path, "/")})
		}
	} else {
		initFileScoring()
		pattern := []rune(strings.ToLower(query))
		slab := util.MakeSlab(100*1024, 2048)
		for _, file := range files {
			chars := util.ToChars([]byte(file.Path))
			result, _ := algo.FuzzyMatchV2(false, true, true, &chars, pattern, false, slab)
			if result.Start >= 0 && result.Score > 0 {
				scored = append(scored, scoredFile{file: file, score: result.Score})
			}
		}
	}
	sort.Slice(scored, func(i, j int) bool {
		if scored[i].score != scored[j].score {
			return scored[i].score > scored[j].score
		}
		if len(scored[i].file.Path) != len(scored[j].file.Path) {
			return len(scored[i].file.Path) < len(scored[j].file.Path)
		}
		return scored[i].file.Path < scored[j].file.Path
	})
	if len(scored) > limit {
		scored = scored[:limit]
	}
	out := make([]sessionFile, len(scored))
	for i, entry := range scored {
		out[i] = entry.file
	}
	return out
}

func (d *Daemon) sessionFilesHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "method not allowed")
		return
	}
	query := r.URL.Query()
	session, err := d.Registry.Session(query.Get("id"))
	if err != nil {
		writeAPIError(w, http.StatusNotFound, "not_found", "No such session.")
		return
	}
	limit := sessionFilesDefaultLimit
	if raw := query.Get("limit"); raw != "" {
		parsed, err := strconv.Atoi(raw)
		if err != nil || parsed < 1 {
			writeAPIError(w, http.StatusBadRequest, "invalid_limit", "limit must be a positive number.")
			return
		}
		limit = min(parsed, sessionFilesMaxLimit)
	}
	cwd := session.Cwd
	if cwd == "" {
		writeAPIError(w, http.StatusNotFound, "no_cwd", "This session has no working directory to list.")
		return
	}
	if info, err := os.Stat(cwd); err != nil || !info.IsDir() {
		writeAPIError(w, http.StatusNotFound, "no_cwd", "This session's working directory is not on this computer.")
		return
	}
	list := d.sessionFiles.get(r.Context(), cwd, time.Now())
	writeDashboardJSON(w, http.StatusOK, map[string]any{"files": matchSessionFiles(list.files, query.Get("q"), limit), "truncated": list.truncated})
}
