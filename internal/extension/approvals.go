package extension

import (
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"sync"

	"github.com/zm2231/agenthail/internal/atomicfile"
	"github.com/zm2231/agenthail/internal/proxyacct"
)

// An extension holds only what it declares and was granted; declaring more,
// or pointing a mount at another upstream, waits for a new approval.
type Approvals struct {
	path string
	mu   sync.Mutex
	// gate keeps a grant from changing while something acts on it.
	gate sync.RWMutex
}

// Hold keeps every grant as it is until the returned func is called, so what
// is checked under it still holds when it is acted on.
func (a *Approvals) Hold() func() {
	a.gate.RLock()
	return a.gate.RUnlock
}

type Grant struct {
	Capabilities []string              `json:"capabilities,omitempty"`
	Mounts       map[string]MountGrant `json:"mounts,omitempty"`
	// Kept across approvals only while the manifest still declares ledger.
	Ledgers []string `json:"ledgers,omitempty"`
}

const LedgerCapability = "ledger"

// Key names where the key is kept, never the key itself.
type MountGrant struct {
	Upstream string            `json:"upstream"`
	Key      *proxyacct.KeyRef `json:"key,omitempty"`
}

func NewApprovals(home string) *Approvals {
	return &Approvals{path: filepath.Join(DataDir(home), "approvals.json")}
}

func (a *Approvals) read() (map[string]Grant, error) {
	data, err := os.ReadFile(a.path)
	if errors.Is(err, fs.ErrNotExist) {
		return map[string]Grant{}, nil
	}
	if err != nil {
		return nil, err
	}
	granted := map[string]Grant{}
	if err := json.Unmarshal(data, &granted); err != nil {
		return nil, err
	}
	return granted, nil
}

func (a *Approvals) write(granted map[string]Grant) error {
	data, err := json.MarshalIndent(granted, "", "  ")
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(a.path), 0o700); err != nil {
		return err
	}
	return atomicfile.Write(a.path, append(data, '\n'), 0o600)
}

func (a *Approvals) Granted(id string) (Grant, error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	granted, err := a.read()
	if err != nil {
		return Grant{}, err
	}
	return granted[id], nil
}

// A mount keeps its key only while its upstream stays the one the key was
// given for.
func (a *Approvals) Grant(id string, manifest Manifest) error {
	a.gate.Lock()
	defer a.gate.Unlock()
	a.mu.Lock()
	defer a.mu.Unlock()
	granted, err := a.read()
	if err != nil {
		return err
	}
	previous := granted[id]
	next := Grant{Capabilities: slices.Sorted(slices.Values(manifest.Capabilities))}
	if slices.Contains(next.Capabilities, LedgerCapability) {
		next.Ledgers = previous.Ledgers
	}
	for _, mount := range manifest.Mounts {
		if next.Mounts == nil {
			next.Mounts = map[string]MountGrant{}
		}
		grant := MountGrant{Upstream: mount.Upstream}
		if kept, ok := previous.Mounts[mount.Name]; ok && kept.Upstream == mount.Upstream {
			grant.Key = kept.Key
		}
		next.Mounts[mount.Name] = grant
	}
	granted[id] = next
	return a.write(granted)
}

func (a *Approvals) SetKey(id string, mount Mount, key *proxyacct.KeyRef) error {
	a.gate.Lock()
	defer a.gate.Unlock()
	a.mu.Lock()
	defer a.mu.Unlock()
	granted, err := a.read()
	if err != nil {
		return err
	}
	grant := granted[id]
	current, ok := grant.Mounts[mount.Name]
	if !ok || current.Upstream != mount.Upstream {
		return fmt.Errorf("approve extension %s first: its mount %s is not approved for %s", id, mount.Name, mount.Upstream)
	}
	current.Key = key
	grant.Mounts[mount.Name] = current
	granted[id] = grant
	return a.write(granted)
}

func (a *Approvals) SetLedgers(id string, add, remove []string) (Grant, error) {
	a.gate.Lock()
	defer a.gate.Unlock()
	a.mu.Lock()
	defer a.mu.Unlock()
	granted, err := a.read()
	if err != nil {
		return Grant{}, err
	}
	grant := granted[id]
	if !slices.Contains(grant.Capabilities, LedgerCapability) {
		return Grant{}, fmt.Errorf("approve extension %s's %s capability first", id, LedgerCapability)
	}
	ledgers := slices.DeleteFunc(append(slices.Clone(grant.Ledgers), add...), func(key string) bool { return slices.Contains(remove, key) })
	slices.Sort(ledgers)
	grant.Ledgers = slices.Compact(ledgers)
	if len(grant.Ledgers) == 0 {
		grant.Ledgers = nil
	}
	granted[id] = grant
	return grant, a.write(granted)
}

func (g Grant) ReachesLedger(key string) bool {
	return key != "" && slices.Contains(g.Capabilities, LedgerCapability) && slices.Contains(g.Ledgers, key)
}

func (a *Approvals) Forget(id string) error {
	a.gate.Lock()
	defer a.gate.Unlock()
	a.mu.Lock()
	defer a.mu.Unlock()
	granted, err := a.read()
	if err != nil {
		return err
	}
	if _, ok := granted[id]; !ok {
		return nil
	}
	delete(granted, id)
	return a.write(granted)
}

func Effective(declared, granted []string) (held, pending []string) {
	for _, capability := range declared {
		if slices.Contains(granted, capability) {
			held = append(held, capability)
		} else {
			pending = append(pending, capability)
		}
	}
	return held, pending
}

func (g Grant) MountApproved(mount Mount) (MountGrant, bool) {
	grant, ok := g.Mounts[mount.Name]
	return grant, ok && grant.Upstream == mount.Upstream
}
