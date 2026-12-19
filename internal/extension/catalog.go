package extension

import (
	"crypto/sha1"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path"
	"path/filepath"
	"slices"
	"strings"

	"github.com/zm2231/agenthail/internal/atomicfile"
	"github.com/zm2231/agenthail/internal/gitstore"
)

type CatalogCopy struct {
	Rev string
	// Differs is set when the copy was changed since Agenthail last wrote it
	// and is not the shipped version, so it was left as it is.
	Differs bool
	// Stale is set when only comparing found a copy Agenthail would update.
	Stale   bool
	Shipped string
}

func installSubject(id string) string { return "Install " + id + " from Agenthail" }
func updateSubject(id string) string  { return "Update " + id + " from Agenthail" }

func Installed(home, id string) bool {
	_, err := os.Stat(filepath.Join(Workspace(home), id, ManifestFile))
	return err == nil
}

// UpdateCatalogCopy brings id's folder to the shipped files when it is still
// exactly what Agenthail last installed or updated it to, recorded as
// Agenthail's change so it can be undone. A copy changed since then is left
// alone and reported as differing. With update false it only compares.
func (h *History) UpdateCatalogCopy(id string, files fs.FS, update bool) (CatalogCopy, error) {
	if !ValidID(id) {
		return CatalogCopy{}, errors.New("not an extension id: " + id)
	}
	unlock, err := h.repo.Lock()
	if err != nil {
		return CatalogCopy{}, err
	}
	defer unlock()
	format, err := h.repo.Git("rev-parse", "--show-object-format")
	if err != nil {
		return CatalogCopy{}, err
	}
	shipped, contents, err := shippedBlobs(files, strings.TrimSpace(format))
	if err != nil {
		return CatalogCopy{}, err
	}
	result := CatalogCopy{Shipped: shippedVersion(shipped)}
	trees, err := h.FolderTrees()
	if err != nil {
		return CatalogCopy{}, err
	}
	onDisk, err := h.blobs(trees[id])
	if err != nil {
		return CatalogCopy{}, err
	}
	if maps.Equal(onDisk, shipped) {
		return result, nil
	}
	base, err := h.lastWrittenByAgenthail(id)
	if err != nil {
		return CatalogCopy{}, err
	}
	written := map[string]string{}
	if base != "" {
		tree, err := h.subtree(base, id)
		if err != nil {
			return CatalogCopy{}, err
		}
		if written, err = h.blobs(tree); err != nil {
			return CatalogCopy{}, err
		}
	}
	if base == "" || !maps.Equal(onDisk, written) {
		result.Differs = true
		return result, nil
	}
	if !update {
		result.Stale = true
		return result, nil
	}
	dir := filepath.Join(h.repo.Dir(), id)
	for name := range onDisk {
		if _, ok := shipped[name]; !ok {
			if err := os.Remove(filepath.Join(dir, filepath.FromSlash(name))); err != nil && !errors.Is(err, fs.ErrNotExist) {
				return CatalogCopy{}, err
			}
		}
	}
	for _, name := range slices.Sorted(maps.Keys(contents)) {
		target := filepath.Join(dir, filepath.FromSlash(name))
		if err := os.MkdirAll(filepath.Dir(target), 0o700); err != nil {
			return CatalogCopy{}, err
		}
		if err := atomicfile.Write(target, contents[name], 0o600); err != nil {
			return CatalogCopy{}, err
		}
	}
	if err := h.repo.Stage(id); err != nil {
		return CatalogCopy{}, err
	}
	if _, err := h.repo.CommitStaged(gitstore.Agenthail, updateSubject(id)); err != nil {
		return CatalogCopy{}, err
	}
	change, err := h.changeAt("HEAD")
	if err != nil {
		return CatalogCopy{}, err
	}
	result.Rev = change.Rev
	return result, nil
}

func (h *History) lastWrittenByAgenthail(id string) (string, error) {
	out, err := h.repo.Git("log", "--format=%H%x1f%an%x1f%s", "--", id+"/")
	if err != nil {
		return "", err
	}
	for _, line := range strings.Split(out, "\n") {
		fields := strings.Split(line, "\x1f")
		if len(fields) == 3 && fields[1] == gitstore.Agenthail && (fields[2] == installSubject(id) || fields[2] == updateSubject(id)) {
			return fields[0], nil
		}
	}
	return "", nil
}

func (h *History) blobs(tree string) (map[string]string, error) {
	files := map[string]string{}
	if tree == "" {
		return files, nil
	}
	out, err := h.repo.Git("ls-tree", "-r", tree)
	if err != nil {
		return nil, err
	}
	for _, line := range strings.Split(out, "\n") {
		meta, name, ok := strings.Cut(line, "\t")
		fields := strings.Fields(meta)
		if ok && len(fields) == 3 && fields[1] == "blob" {
			files[name] = fields[2]
		}
	}
	return files, nil
}

func shippedBlobs(files fs.FS, format string) (map[string]string, map[string][]byte, error) {
	blobs := map[string]string{}
	contents := map[string][]byte{}
	err := fs.WalkDir(files, ".", func(name string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() {
			return err
		}
		content, err := fs.ReadFile(files, name)
		if err != nil {
			return err
		}
		id, err := blobID(content, format)
		if err != nil {
			return err
		}
		name = path.Clean(name)
		blobs[name] = id
		contents[name] = content
		return nil
	})
	return blobs, contents, err
}

func blobID(content []byte, format string) (string, error) {
	header := fmt.Appendf(nil, "blob %d\x00", len(content))
	switch format {
	case "sha1":
		sum := sha1.Sum(append(header, content...))
		return hex.EncodeToString(sum[:]), nil
	case "sha256":
		sum := sha256.Sum256(append(header, content...))
		return hex.EncodeToString(sum[:]), nil
	}
	return "", fmt.Errorf("unknown git object format %q", format)
}

func shippedVersion(blobs map[string]string) string {
	sum := sha256.New()
	for _, name := range slices.Sorted(maps.Keys(blobs)) {
		fmt.Fprintf(sum, "%s\x00%s\n", name, blobs[name])
	}
	return hex.EncodeToString(sum.Sum(nil))[:16]
}
