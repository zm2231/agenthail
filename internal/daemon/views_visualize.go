package daemon

import (
	"errors"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"strings"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/views"
)

func (d *Daemon) withVisualizations(sessionID string, item surface.TimelineItem) surface.TimelineItem {
	directives, text := surface.VisualizeDirectives(item)
	if len(directives) == 0 || d.views == nil {
		return item
	}
	folders := d.visualizationFolders(sessionID)
	for _, directive := range directives {
		view, err := d.importVisualization(sessionID, folders, directive)
		if err != nil {
			_, statErr := os.Lstat(directive.Path)
			kept, _, keptErr := d.views.Get(sessionID, views.NameFor(directive.Path))
			if !errors.Is(statErr, fs.ErrNotExist) || keptErr != nil || kept.Source != directive.Path {
				text += "\n\nCouldn't show " + filepath.Base(directive.Path) + ": " + err.Error()
				continue
			}
			view = kept
		}
		item.Views = append(item.Views, surface.ViewRef{Name: view.Name, Title: view.Title, Height: view.Height, Version: view.Version})
	}
	item.Shown = text
	return item
}

func (d *Daemon) visualizationFolders(sessionID string) []folder {
	var out []folder
	root := filepath.Join(codexsurface.CodexHomeFromEnv().Codex, "visualizations")
	if real, err := filepath.EvalSymlinks(root); err == nil {
		out = append(out, folder{root: root, real: real})
	}
	record, err := d.Registry.Caller(sessionID)
	if err != nil {
		return out
	}
	caller, err := d.agentCaller(record)
	if err != nil {
		return out
	}
	if session, err := callerFolders(caller); err == nil {
		out = append(out, session...)
	}
	return out
}

func (d *Daemon) importVisualization(sessionID string, folders []folder, directive surface.Visualize) (views.View, error) {
	path := filepath.Clean(directive.Path)
	if path != directive.Path || filepath.Ext(path) != ".html" {
		return views.View{}, errors.New("the path is not a clean path to an .html file")
	}
	parent, err := filepath.EvalSymlinks(filepath.Dir(path))
	if err != nil {
		return views.View{}, errors.New("the file is not there")
	}
	file, refusal := openInFolders(folders, filepath.Join(parent, filepath.Base(path)))
	if refusal != nil {
		return views.View{}, errors.New(refusal.Message)
	}
	defer file.Close()
	html, err := io.ReadAll(io.LimitReader(file, views.MaxBytes+1))
	if err != nil {
		return views.View{}, err
	}
	title := directive.Title
	if title == "" {
		title = strings.TrimSuffix(filepath.Base(path), filepath.Ext(path))
	}
	return d.views.Import(sessionID, views.NameFor(path), title, path, html)
}
