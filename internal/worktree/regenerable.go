package worktree

import (
	"bytes"
	"context"
	"io"
	"os"
	"path/filepath"
	"strings"
)

// regenerableDirs hold what a build or package manager makes again, so
// ignored files inside them never keep a worktree.
var regenerableDirs = map[string]bool{
	"node_modules": true, ".build": true, "build": true, "dist": true, "target": true,
	"bin": true, "obj": true, "DerivedData": true, "__pycache__": true, ".venv": true,
	".gradle": true, ".next": true, "coverage": true,
}

// Regenerable reports whether a worktree-relative path is inside one of the
// regenerable folders, at any depth.
func Regenerable(path string) bool {
	parts := strings.Split(strings.TrimSuffix(path, "/"), "/")
	for _, part := range parts[:len(parts)-1] {
		if regenerableDirs[part] {
			return true
		}
	}
	return strings.HasSuffix(path, "/") && regenerableDirs[parts[len(parts)-1]]
}

// RebuildableAttribute is the git attribute a repository sets, in
// .gitattributes or .git/info/attributes, on ignored output its own build
// makes again.
const RebuildableAttribute = "agenthail-rebuildable"

// cacheDirSignature opens a CACHEDIR.TAG, per the Cache Directory Tagging
// Specification (https://bford.info/cachedir/): the folder holding it is
// cache a tool regenerates.
var cacheDirSignature = []byte("Signature: 8a477f597d28d172789f06886806bc55")

// marked tells which ignored files a tool or the repository marked as
// rebuildable: a CACHEDIR.TAG in a folder below the worktree root, or the
// RebuildableAttribute. Neither covers anything inside a nested repository
// or worktree, whose files are its own work.
type marked struct {
	root      string
	attribute map[string]bool
	tagged    map[string]bool
	nested    map[string]bool
}

func markedIn(ctx context.Context, root string, paths []string) (*marked, error) {
	m := &marked{root: root, attribute: map[string]bool{}, tagged: map[string]bool{}, nested: map[string]bool{}}
	if len(paths) == 0 {
		return m, nil
	}
	var input strings.Builder
	for _, path := range paths {
		input.WriteString(strings.TrimSuffix(path, "/"))
		input.WriteByte(0)
	}
	out, err := gitInput(ctx, root, input.String(), "check-attr", "-z", "--stdin", RebuildableAttribute)
	if err != nil {
		return nil, err
	}
	fields := strings.Split(out, "\x00")
	for i := 0; i+2 < len(fields); i += 3 {
		if fields[i+2] == "set" {
			m.attribute[fields[i]] = true
		}
	}
	return m, nil
}

func (m *marked) rebuildable(path string) bool {
	dirs := strings.Split(strings.TrimSuffix(path, "/"), "/")
	if !strings.HasSuffix(path, "/") {
		dirs = dirs[:len(dirs)-1]
	}
	tagged := false
	for i := range dirs {
		dir := strings.Join(dirs[:i+1], "/")
		if m.inNested(dir) {
			return false
		}
		tagged = tagged || m.isTagged(dir)
	}
	return tagged || m.attribute[strings.TrimSuffix(path, "/")]
}

func (m *marked) inNested(dir string) bool {
	nested, seen := m.nested[dir]
	if !seen {
		_, err := os.Lstat(filepath.Join(m.root, filepath.FromSlash(dir), ".git"))
		nested = !os.IsNotExist(err)
		m.nested[dir] = nested
	}
	return nested
}

func (m *marked) isTagged(dir string) bool {
	tagged, seen := m.tagged[dir]
	if !seen {
		tagged = hasCacheDirTag(filepath.Join(m.root, filepath.FromSlash(dir), "CACHEDIR.TAG"))
		m.tagged[dir] = tagged
	}
	return tagged
}

func hasCacheDirTag(path string) bool {
	if info, err := os.Lstat(path); err != nil || !info.Mode().IsRegular() {
		return false
	}
	file, err := os.Open(path)
	if err != nil {
		return false
	}
	defer file.Close()
	head := make([]byte, len(cacheDirSignature))
	if _, err := io.ReadFull(file, head); err != nil {
		return false
	}
	return bytes.Equal(head, cacheDirSignature)
}
