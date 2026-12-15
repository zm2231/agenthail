package daemon

import (
	"context"
	"errors"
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
	allowed, err := inCallerFolders(caller, parent, filepath.Base(path))
	if err != nil {
		var refusal *mcpRefusal
		if errors.As(err, &refusal) {
			return nil, refusal
		}
		return nil, refuse("invalid", err.Error())
	}
	file, refusal := openInRoot(caller, allowed)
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

func openInRoot(caller *mcpCaller, allowed string) (*os.File, *mcpRefusal) {
	ceiling, err := parseCeiling(caller.ceiling)
	if err != nil {
		return nil, refuse("invalid", err.Error())
	}
	roots := ceiling.Roots
	if len(roots) == 0 && caller.session.Cwd != "" {
		roots = []string{caller.session.Cwd}
	}
	for _, root := range roots {
		real, err := filepath.EvalSymlinks(root)
		if err != nil || !underRoot(allowed, []string{real}) {
			continue
		}
		rel, err := filepath.Rel(real, allowed)
		if err != nil {
			continue
		}
		folder, err := os.OpenRoot(root)
		if err != nil {
			continue
		}
		defer folder.Close()
		if info, err := folder.Lstat(rel); err != nil || !info.Mode().IsRegular() {
			return nil, refuse("invalid", allowed+" is not a regular file in your folders; a link is not followed.")
		}
		file, err := folder.OpenFile(rel, os.O_RDONLY|syscall.O_NOFOLLOW, 0)
		if err != nil {
			return nil, refuse("invalid", allowed+" is not a regular file in your folders; a link is not followed.")
		}
		return file, nil
	}
	return nil, refuse("out_of_scope", "That path is outside the folders you may work in.")
}
