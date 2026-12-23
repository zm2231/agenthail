package cli

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"os"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/ledger"
)

const ledgerOwnerUsage = `usage: agenthail ledger owner [<host>] [--project <project>]
       agenthail ledger owner --accept [--project <project>]`

type ledgerOwnerRequest struct {
	ProjectKey string `json:"projectKey"`
	Host       string `json:"host"`
}

type ledgerOwnerResult struct {
	ProjectKey string `json:"projectKey"`
	Owner      string `json:"owner"`
	OwnerName  string `json:"ownerName"`
	Adopted    bool   `json:"adopted"`
	Confirmed  bool   `json:"confirmed"`
	Pending    string `json:"pending,omitempty"`
}

func (a *App) ledgerOwner(store *ledger.Store, args []string) error {
	w, err := parseLedgerWrite(args)
	if err != nil {
		return err
	}
	if len(w.positional) > 2 {
		return fmt.Errorf("%s", ledgerOwnerUsage)
	}
	key, err := a.ledgerKey(w.value("--project"))
	if err != nil {
		return err
	}
	if w.bools["--accept"] {
		if len(w.positional) != 1 || w.bools["--json"] {
			return fmt.Errorf("%s", ledgerOwnerUsage)
		}
		return a.ledgerAcceptOwner(key, os.Stdin, os.Stdout)
	}
	if len(w.positional) == 1 {
		status, err := store.Status(key)
		if err != nil {
			return err
		}
		if w.bools["--json"] {
			return emit(status)
		}
		if status.Owner == "" {
			fmt.Printf("%s: this host keeps the ledger; no other host syncs it\n", key)
			return nil
		}
		fmt.Printf("%s: owner %s, pulled through owner seq %d, %d local events waiting to replay\n", key, status.Owner, status.Cursor, status.Unreplayed)
		return nil
	}
	var result ledgerOwnerResult
	if err := a.ledgerPost(context.Background(), key, "/api/v1/ledger/owner", ledgerOwnerRequest{ProjectKey: key, Host: w.positional[1]}, &result); err != nil {
		return err
	}
	if w.bools["--json"] {
		return emit(result)
	}
	line := fmt.Sprintf("%s: the ledger is now kept on %s; writes here go through it and its log syncs back", key, result.OwnerName)
	if result.Adopted {
		line += "; this host's existing ledger history moves to it"
	}
	if !result.Confirmed {
		line = fmt.Sprintf("%s: assigned to %s here, but %s has not confirmed it yet (%s); sync confirms it once %s answers, and agenthail doctor shows the state", key, result.OwnerName, result.OwnerName, result.Pending, result.OwnerName)
	}
	fmt.Println(line)
	return nil
}

const ledgerAcceptTimeout = 2 * time.Minute

func (a *App) ledgerAcceptOwner(key string, in io.Reader, out io.Writer) error {
	plan, err := a.postLedgerAcceptOwner(daemonapi.LedgerAcceptOwnerRequest{ProjectKey: key})
	if err != nil {
		return err
	}
	fmt.Fprintf(out, "%s: from owner position %d on, this host's log differs from %s's.\n", key, plan.First, plan.OwnerName)
	fmt.Fprintf(out, "Going on replaces that part with %s's version:\n", plan.OwnerName)
	fmt.Fprintf(out, "- %d events leave this host's ledger; they are written to %s\n", plan.Events, plan.File)
	fmt.Fprintf(out, "- %d events with your messages from this host are sent to %s again\n", plan.Resent, plan.OwnerName)
	fmt.Fprintf(out, "Take %s's version? [y/N] ", plan.OwnerName)
	answer, _ := bufio.NewReader(in).ReadString('\n')
	if answer = strings.ToLower(strings.TrimSpace(answer)); answer != "y" && answer != "yes" {
		fmt.Fprintf(out, "\nNothing was changed. The copy in %s can be deleted.\n", plan.File)
		return nil
	}
	done, err := a.postLedgerAcceptOwner(daemonapi.LedgerAcceptOwnerRequest{ProjectKey: key, File: plan.File})
	if err != nil {
		return err
	}
	fmt.Fprintf(out, "%s now follows %s's version; %d events are in %s\n", key, done.OwnerName, done.Events, done.File)
	return nil
}

func (a *App) postLedgerAcceptOwner(request daemonapi.LedgerAcceptOwnerRequest) (daemonapi.LedgerAcceptOwnerResult, error) {
	var result daemonapi.LedgerAcceptOwnerResult
	client, err := a.localDaemonAPI()
	if err != nil {
		return result, err
	}
	ctx, cancel := context.WithTimeout(context.Background(), ledgerAcceptTimeout)
	defer cancel()
	data, _, err := client.call(ctx, http.MethodPost, daemonapi.LedgerAcceptOwnerPath, nil, request, nil)
	if err != nil {
		return result, err
	}
	return result, json.Unmarshal(data, &result)
}
