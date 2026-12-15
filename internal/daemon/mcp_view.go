package daemon

import (
	"context"
	"io"
	"os"
	"path/filepath"
	"strings"
	"syscall"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/views"
)

type mcpViewInput struct {
	Name   string `json:"name" jsonschema:"The view's name in your session: lowercase letters, digits and dashes. Showing a name again replaces that view wherever it shows."`
	Title  string `json:"title" jsonschema:"What the view shows, in a few words."`
	HTML   string `json:"html,omitempty" jsonschema:"The page: a full HTML document or a fragment, with its styles and scripts inline."`
	Path   string `json:"path,omitempty" jsonschema:"Instead of html: an absolute path to an .html file in your folders."`
	Height int    `json:"height,omitempty" jsonschema:"Frame height in CSS pixels until the page reports its own, 80 to 2000."`
}

const viewThen = "Shown to the person where this call sits in the conversation. Don't describe or restate it in your reply."

func (d *Daemon) mcpView(_ context.Context, caller *mcpCaller, input mcpViewInput) (any, error) {
	name := strings.TrimSpace(input.Name)
	if !views.ValidName(name) {
		return nil, refuse("invalid", views.ErrInvalidName.Error()+".")
	}
	html, refusal := viewHTML(caller, input)
	if refusal != nil {
		return nil, refusal
	}
	if err := views.Check(html); err != nil {
		return nil, refuse("invalid", err.Error()+".")
	}
	view, err := d.views.Put(caller.session.ID, name, input.Title, input.Height, html)
	if err != nil {
		return nil, err
	}
	return surface.ViewResult{View: surface.ViewRef{Name: view.Name, Title: view.Title, Height: view.Height, Version: view.Version}, Then: viewThen}, nil
}

func viewHTML(caller *mcpCaller, input mcpViewInput) ([]byte, *mcpRefusal) {
	path := strings.TrimSpace(input.Path)
	switch {
	case path != "" && input.HTML != "":
		return nil, refuse("invalid", "Give html or path, not both.")
	case path == "":
		return []byte(input.HTML), nil
	case !filepath.IsAbs(path) || filepath.Clean(path) != path || !strings.EqualFold(filepath.Ext(path), ".html"):
		return nil, refuse("invalid", "path must be an absolute, clean path to an .html file.")
	}
	parent, err := filepath.EvalSymlinks(filepath.Dir(path))
	if err != nil {
		return nil, refuse("not_found", "No file is at "+path+".")
	}
	folders, err := callerFolders(caller)
	if err != nil {
		return nil, refuse("invalid", err.Error())
	}
	file, refusal := openInFolders(folders, filepath.Join(parent, filepath.Base(path)))
	if refusal != nil {
		return nil, refusal
	}
	defer file.Close()
	if info, err := file.Stat(); err != nil || !info.Mode().IsRegular() {
		return nil, refuse("invalid", path+" is not a regular file.")
	}
	html, err := io.ReadAll(io.LimitReader(file, views.MaxBytes+1))
	if err != nil {
		return nil, refuse("invalid", "Reading "+path+" failed.")
	}
	return html, nil
}

type folder struct {
	root string
	real string
}

func callerFolders(caller *mcpCaller) ([]folder, error) {
	ceiling, err := parseCeiling(caller.ceiling)
	if err != nil {
		return nil, err
	}
	roots := ceiling.Roots
	if len(roots) == 0 && caller.session.Cwd != "" {
		roots = []string{caller.session.Cwd}
	}
	out := make([]folder, 0, len(roots))
	for _, root := range roots {
		if real, err := filepath.EvalSymlinks(root); err == nil {
			out = append(out, folder{root: root, real: real})
		}
	}
	return out, nil
}

func openInFolders(folders []folder, path string) (*os.File, *mcpRefusal) {
	reals := make([]string, len(folders))
	for i, f := range folders {
		reals[i] = f.real
	}
	for _, f := range folders {
		if !underRoot(path, []string{f.real}) {
			continue
		}
		rel, err := filepath.Rel(f.real, path)
		if err != nil {
			continue
		}
		root, err := os.OpenRoot(f.root)
		if err != nil {
			continue
		}
		named, err := root.Lstat(rel)
		if err != nil || !named.Mode().IsRegular() {
			root.Close()
			return nil, refuse("invalid", path+" is not a regular file in your folders; a link is not followed.")
		}
		file, err := root.OpenFile(rel, os.O_RDONLY|syscall.O_NOFOLLOW|syscall.O_NONBLOCK, 0)
		root.Close()
		if err != nil {
			return nil, refuse("invalid", path+" is not a regular file in your folders; a link is not followed.")
		}
		if opened, err := file.Stat(); err != nil || !os.SameFile(named, opened) {
			file.Close()
			return nil, refuse("invalid", path+" changed while it was opened.")
		}
		if !insideFolders(file, reals) {
			file.Close()
			return nil, refuse("out_of_scope", "That file is not a single-linked regular file inside the folders you may work in.")
		}
		return file, nil
	}
	return nil, refuse("out_of_scope", "That path is outside the folders you may work in.")
}

func insideFolders(file *os.File, reals []string) bool {
	info, err := file.Stat()
	if err != nil || !info.Mode().IsRegular() {
		return false
	}
	if stat, ok := info.Sys().(*syscall.Stat_t); !ok || stat.Nlink != 1 {
		return false
	}
	at, err := openedPath(file)
	return err == nil && underRoot(at, reals)
}
