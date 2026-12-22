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
// RebuildableAttribute. It also tells which are in a nested repository or
// worktree, a folder with its own .git, whose files are its own work wherever
// it sits: inside a regenerable folder, a tagged one or a marked one.
type marked struct {
	root      string
	attribute map[string]bool
	tagged    map[string]bool
	nested    map[string]bool
}

func newMarked(root string) *marked {
	return &marked{root: root, attribute: map[string]bool{}, tagged: map[string]bool{}, nested: map[string]bool{}}
}

func (m *marked) readAttribute(ctx context.Context, paths []string) error {
	if len(paths) == 0 {
		return nil
	}
	var input strings.Builder
	for _, path := range paths {
		input.WriteString(strings.TrimSuffix(path, "/"))
		input.WriteByte(0)
	}
	out, err := gitInput(ctx, m.root, input.String(), "check-attr", "-z", "--stdin", RebuildableAttribute)
	if err != nil {
		return err
	}
	fields := strings.Split(out, "\x00")
	for i := 0; i+2 < len(fields); i += 3 {
		if fields[i+2] == "set" {
			m.attribute[fields[i]] = true
		}
	}
	return nil
}

func (m *marked) rebuildable(path string) bool {
	for _, dir := range folders(path) {
		if m.isTagged(dir) {
			return true
		}
	}
	return m.attribute[strings.TrimSuffix(path, "/")]
}

// inNested stats one .git per folder of the paths git status listed, once
// each, and walks no folder. Git lists a nested repository as one entry, even
// deep inside an ignored folder, and lists nothing inside it.
func (m *marked) inNested(path string) bool {
	for _, dir := range folders(path) {
		nested, seen := m.nested[dir]
		if !seen {
			_, err := os.Lstat(filepath.Join(m.root, filepath.FromSlash(dir), ".git"))
			nested = !os.IsNotExist(err)
			m.nested[dir] = nested
		}
		if nested {
			return true
		}
	}
	return false
}

// folders are the folders a worktree-relative path is in, outermost first,
// and the path itself when git listed it as a folder.
func folders(path string) []string {
	parts := strings.Split(strings.TrimSuffix(path, "/"), "/")
	if !strings.HasSuffix(path, "/") {
		parts = parts[:len(parts)-1]
	}
	dirs := make([]string, len(parts))
	for i := range parts {
		dirs[i] = strings.Join(parts[:i+1], "/")
	}
	return dirs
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
