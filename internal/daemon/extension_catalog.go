package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"

	"github.com/zm2231/agenthail/internal/atomicfile"
	"github.com/zm2231/agenthail/internal/extension"

	shippedextensions "github.com/zm2231/agenthail/extensions"
)

type extensionCatalog interface {
	IDs() []string
	Folder(id string) (fs.FS, bool)
}

type shippedCatalog struct{}

func (shippedCatalog) IDs() []string                  { return shippedextensions.IDs() }
func (shippedCatalog) Folder(id string) (fs.FS, bool) { return shippedextensions.Folder(id) }

// updateCatalogExtensions runs before the extension host first loads, so no
// code or job of a copy older than this build ever runs against it. A copy
// that could not be checked is kept from loading until it can be.
func (d *Daemon) updateCatalogExtensions(ctx context.Context) {
	r := d.extensions
	history, historyErr := d.extensionHistory()
	unchecked := map[string]string{}
	differs := map[string]bool{}
	updated := map[string]string{}
	var news []string
	noticed := d.readCatalogNotices()
	for _, id := range r.catalog.IDs() {
		if !extension.Installed(r.home, id) {
			continue
		}
		files, _ := r.catalog.Folder(id)
		var found extension.CatalogCopy
		err := historyErr
		if err == nil && history == nil {
			err = errors.New("the extensions folder has no history")
		}
		if err == nil {
			found, err = history.UpdateCatalogCopy(id, files, true)
		}
		if err != nil {
			d.log.Printf("extensions: update %s to the version Agenthail ships: %s", id, err)
			unchecked[id] = "Agenthail couldn't update it to the version it ships, so it is not loaded: " + err.Error()
			continue
		}
		if found.Rev != "" {
			updated[found.Rev] = id
		}
		if found.Differs {
			differs[id] = true
			if noticed[id] != found.Shipped {
				noticed[id] = found.Shipped
				news = append(news, id)
			}
		}
	}
	r.mu.Lock()
	r.unchecked = unchecked
	r.differs = differs
	r.mu.Unlock()
	if len(news) > 0 {
		if err := d.writeCatalogNotices(noticed); err != nil {
			d.log.Printf("extensions: record differing copies: %s", err)
		}
		for _, id := range news {
			d.tellPerson(ctx, "Agenthail", samePersonMessage(id+" was changed in your extensions folder, so Agenthail left it as it is instead of updating it to the version it ships. agenthail extensions install "+id+" restores the shipped files; files you added stay until you remove them."), "", "extension.differs")
		}
	}
	for rev, id := range updated {
		d.publishEvent("extension.changed", "", map[string]any{"rev": rev, "extensions": []string{id}})
	}
}

// refreshCatalogDiffers compares again after a change to the folder, without
// updating anything; a copy still older than this build stays unloaded.
func (d *Daemon) refreshCatalogDiffers() {
	r := d.extensions
	history, err := d.extensionHistory()
	if err != nil || history == nil {
		return
	}
	for _, id := range r.catalog.IDs() {
		differs, stale := false, false
		if extension.Installed(r.home, id) {
			files, _ := r.catalog.Folder(id)
			found, err := history.UpdateCatalogCopy(id, files, false)
			if err != nil {
				d.log.Printf("extensions: compare %s with the version Agenthail ships: %s", id, err)
				continue
			}
			differs, stale = found.Differs, found.Stale
		}
		r.mu.Lock()
		if !stale {
			delete(r.unchecked, id)
		}
		if differs {
			r.differs[id] = true
		} else {
			delete(r.differs, id)
		}
		r.mu.Unlock()
	}
}

func (d *Daemon) catalogNoticesPath() string {
	return filepath.Join(extension.DataDir(d.extensions.home), "catalog-notices.json")
}

func (d *Daemon) readCatalogNotices() map[string]string {
	noticed := map[string]string{}
	data, err := os.ReadFile(d.catalogNoticesPath())
	if err == nil {
		err = json.Unmarshal(data, &noticed)
	}
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		d.log.Printf("extensions: read differing copies: %s", err)
	}
	return noticed
}

func (d *Daemon) writeCatalogNotices(noticed map[string]string) error {
	data, err := json.MarshalIndent(noticed, "", "  ")
	if err != nil {
		return err
	}
	if err := os.MkdirAll(extension.DataDir(d.extensions.home), 0o700); err != nil {
		return err
	}
	return atomicfile.Write(d.catalogNoticesPath(), append(data, '\n'), 0o600)
}
