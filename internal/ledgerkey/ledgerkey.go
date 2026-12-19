// Package ledgerkey turns what a person or agent names a ledger by into the
// key the ledger is kept under, and refuses a name no ledger answers to, so
// a mistyped project never reads as an empty board.
package ledgerkey

import (
	"fmt"
	"strings"

	"github.com/zm2231/agenthail/internal/broadcast"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
)

const (
	CodeUnknown   = "project_not_found"
	CodeNoLedger  = "no_ledger"
	CodeAmbiguous = "ambiguous_project"
)

type Refusal struct {
	Code    string
	Message string
}

func (r *Refusal) Error() string { return r.Message }

func Unknown(named string) *Refusal {
	return &Refusal{Code: CodeUnknown, Message: fmt.Sprintf("no project or ledger here is named %q; name one by its project name or id, as agenthail project list shows them, or by its ledger key: repo:<host>/<owner>/<repo> or project:<project id>", named)}
}

// Resolve accepts a ledger key, a project id (bare or qualified by this host)
// or a project name. hostID is this host's id.
func Resolve(reg *registry.Registry, store *ledger.Store, hostID, named string) (string, error) {
	named = strings.TrimSpace(named)
	if named == "" {
		return "", Unknown(named)
	}
	if strings.HasPrefix(named, registry.LedgerProjectKey("")) {
		if held, err := store.HoldsHistory(named); err != nil || held {
			return named, err
		}
	}
	keys, err := projectresolve.NewProjectLedgerKeys(reg, hostID)
	if err != nil {
		return "", err
	}
	candidate := named
	if !strings.HasPrefix(named, registry.LedgerProjectKey("")) {
		key, found, listed, err := keys.Listing(named)
		if err != nil {
			return "", err
		}
		if listed && key != "" {
			return key, nil
		}
		if !found {
			if key, found, err = byName(reg, keys, named); err != nil {
				return "", err
			}
		}
		if found && key == "" {
			return "", &Refusal{Code: CodeNoLedger, Message: fmt.Sprintf("%s keeps no ledger: it is a folder Agenthail has not added; add it with agenthail project add", named)}
		}
		if found {
			candidate = key
		}
	}
	if listed, err := keys.Lists(candidate); err != nil || listed {
		return candidate, err
	}
	if held, err := store.HoldsHistory(candidate); err != nil || held {
		return candidate, err
	}
	return "", Unknown(named)
}

func byName(reg *registry.Registry, keys *projectresolve.ProjectLedgerKeys, name string) (string, bool, error) {
	known, err := broadcast.Projects(reg)
	if err != nil {
		return "", false, err
	}
	var matches []broadcast.Project
	for _, project := range known {
		if project.DisplayName == name {
			matches = append(matches, project)
		}
	}
	switch len(matches) {
	case 0:
		return "", false, nil
	case 1:
		return keys.Of(matches[0].ID)
	}
	ids := make([]string, len(matches))
	for i, project := range matches {
		ids[i] = project.ID
	}
	return "", false, &Refusal{Code: CodeAmbiguous, Message: fmt.Sprintf("%q names several projects (%s); name one by its id", name, strings.Join(ids, ", "))}
}
