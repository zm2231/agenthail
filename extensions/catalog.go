// Package extensions holds the extensions Agenthail ships, which
// agenthail extensions install copies into the person's extensions folder.
package extensions

import (
	"embed"
	"io/fs"
	"slices"
)

//go:embed linear
var shipped embed.FS

// Folder is an extension's files as installed: its tests stay here.
func Folder(id string) (fs.FS, bool) {
	if !slices.Contains(IDs(), id) {
		return nil, false
	}
	sub, err := fs.Sub(shipped, id)
	if err != nil {
		return nil, false
	}
	return withoutTests{sub}, true
}

func IDs() []string {
	entries, _ := fs.ReadDir(shipped, ".")
	ids := []string{}
	for _, entry := range entries {
		if entry.IsDir() {
			ids = append(ids, entry.Name())
		}
	}
	return ids
}

type withoutTests struct{ fs.FS }

func (w withoutTests) Open(name string) (fs.File, error) {
	if name == "test" || len(name) > 5 && name[:5] == "test/" {
		return nil, fs.ErrNotExist
	}
	return w.FS.Open(name)
}

func (w withoutTests) ReadDir(name string) ([]fs.DirEntry, error) {
	entries, err := fs.ReadDir(w.FS, name)
	if err != nil || name != "." {
		return entries, err
	}
	return slices.DeleteFunc(entries, func(entry fs.DirEntry) bool { return entry.Name() == "test" }), nil
}
