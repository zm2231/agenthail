package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/broadcast"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/projectresolve"
)

const (
	ledgerTellRetry   = 10 * time.Minute
	ledgerNoticeNames = 40
)

type ledgerStopped struct{ message string }

func (e ledgerStopped) Error() string { return e.message }

var errLedgerRepairOvertaken = errors.New("the logs changed while a repair was being prepared, so nothing was changed; the next sync tries again")

var ledgerAcceptOvertaken = actionFailed(http.StatusConflict, "changed", "The logs changed since you were asked, so nothing was changed. Run the command again.")

func (d *Daemon) settleLedgerLog(ctx context.Context, host *pairedHost, key string, owner *ledger.LogDigest, head int64, prefixKnown, repaired bool) (again bool, err error) {
	check := d.checkLedgerLog(ctx, host, key, owner, head, prefixKnown)
	if check.Differs && check.Error == "" && check.Stopped == "" && check.Held == "" {
		if repaired {
			err = fmt.Errorf("the logs still differ at owner position %d after this host took %s's version", check.FirstDifference, host.record.Name)
		} else {
			again, err = d.resolveLedgerDifference(ctx, host, key, &check)
		}
		if err != nil {
			check.Error = err.Error()
		}
	}
	if again {
		check = ledgerLogCheck{}
	}
	if d.ledgerSync.recordCheck(key, check) {
		d.ledgerChanged(key)
	}
	switch {
	case check.Stopped != "":
		return false, ledgerStopped{check.Stopped}
	case check.Differs && check.Error != "":
		return false, errors.New(check.Error)
	}
	return again, nil
}

func (d *Daemon) resolveLedgerDifference(ctx context.Context, host *pairedHost, key string, check *ledgerLogCheck) (bool, error) {
	found, err := d.ledgerDivergence(ctx, host, key, check.FirstDifference)
	if err != nil {
		return false, err
	}
	if found.None() {
		return false, errLedgerRepairOvertaken
	}
	name := host.record.Name
	if hidden := found.Hidden; len(hidden.Events) > 0 {
		if err := d.ledgerStore().SendHiddenAgain(key, host.record.ID, hidden); err != nil {
			return false, err
		}
		d.log.Printf("ledger sync with %s: this host's registry went back to an earlier copy; sending %d events of %s that %s never recorded again", name, len(hidden.Events), key, name)
		d.ledgerSync.addNews(key, hiddenNews(d.hostIdentity().Name, name, key, check, hidden))
		return true, nil
	}
	switch reason := found.PastRepair(time.Now()); {
	case found.Unexplained > 0:
		check.Held = fmt.Sprintf("At owner position %d both hosts hold an event from the same moment with different content, which a restore on %s does not explain. This host sends nothing to %s until that is settled.", found.Unexplained, name, name)
		return false, nil
	case !found.OwnerWentBack():
		check.Held = fmt.Sprintf("From owner position %d on, %s holds events this host lacks, though this host already pulled past them. This host sends nothing to %s until that is settled.", check.FirstDifference, name, name)
		return false, nil
	case reason != "":
		check.Stopped = fmt.Sprintf("Syncing the ledger for %s with %s is stopped: %s's copy went back and %s. This host keeps its own copy as it is and still records messages.", key, name, name, reason)
		check.Reused = found.Reused()
		return false, nil
	}
	repair := found.Repair()
	file, err := d.writeLedgerSetAside(key, host, repair)
	if err != nil {
		return false, err
	}
	if err := d.takeOwnerLedger(ctx, host, key, repair); err != nil {
		return false, err
	}
	d.log.Printf("ledger sync with %s: %s went back to an earlier copy of %s; took its version from owner position %d, set %d events aside in %s and send %d again", host.record.Name, name, key, repair.First, len(repair.SetAside), file, len(repair.Resend))
	return true, nil
}

func (d *Daemon) ledgerDivergence(ctx context.Context, host *pairedHost, key string, first int64) (ledger.Divergence, error) {
	var theirs []ledger.Event
	for after := first - 1; ; {
		page, err := d.ledgerEventsAfter(ctx, host, key, after)
		if err != nil {
			return ledger.Divergence{}, err
		}
		theirs = append(theirs, ledger.FromWire(key, page.Events)...)
		if len(page.Events) < ledgerPullPage {
			return d.ledgerStore().Diverge(key, first, theirs)
		}
		after = page.Events[len(page.Events)-1].Seq
	}
}

func (d *Daemon) writeLedgerSetAside(key string, host *pairedHost, repair ledger.Repair) (string, error) {
	return ledger.WriteSetAside(ledger.SetAsideDir(d.Registry.Path()), key, host.record.ID, repair)
}

func (d *Daemon) takeOwnerLedger(ctx context.Context, host *pairedHost, key string, planned ledger.Repair) error {
	found, err := d.ledgerDivergence(ctx, host, key, planned.First)
	if err != nil {
		return err
	}
	theirs, err := d.ownerLedgerDigest(ctx, host, key, planned.First-1)
	if err != nil {
		return err
	}
	ours, err := d.ledgerStore().LogDigest(key, planned.First-1)
	if err != nil {
		return err
	}
	if ours != theirs || !found.Repair().Equal(planned) {
		return errLedgerRepairOvertaken
	}
	return d.ledgerStore().TakeOwnerLog(key, host.record.ID, planned)
}

func (d *Daemon) ledgerSetAsides(key string) ([]ledger.SetAside, error) {
	return d.ledgerStore().SetAsides(ledger.SetAsideDir(d.Registry.Path()), key, nil)
}

type ledgerTold struct {
	mu     sync.Mutex
	keys   map[string]bool
	files  map[string]map[string]bool
	failed map[string]time.Time
}

// The delivery key keeps each message to once, across restarts too; ledgerTold only spares the lookups.
func (d *Daemon) tellLedgerLead(host *pairedHost, key string) {
	last, _ := d.ledgerSync.last(key)
	told := &d.ledgerTold
	told.mu.Lock()
	defer told.mu.Unlock()
	if told.keys == nil {
		told.keys, told.files, told.failed = map[string]bool{}, map[string]map[string]bool{}, map[string]time.Time{}
	}
	if time.Since(told.failed[key]) < ledgerTellRetry {
		return
	}
	tell := func(deliveryKey, message string) bool {
		if told.keys[deliveryKey] {
			return true
		}
		if err := d.sendLedgerNotice(key, deliveryKey, message); err != nil {
			if told.failed[key].IsZero() {
				d.log.Printf("ledger sync with %s: tell the lead of %s: %s", host.record.Name, key, err)
			}
			told.failed[key] = time.Now()
			return false
		}
		told.keys[deliveryKey] = true
		delete(told.failed, key)
		return true
	}
	check := last.Check
	if news := check.Stopped + check.Held; news != "" {
		kind := "held"
		if check.Stopped != "" {
			kind = "stopped"
		}
		tell(ledgerNoticeKey(kind, key, fmt.Sprint(check.FirstDifference), check.localAt), "[agenthail] "+news+ledgerWayOut(key, host.record.Name, check)+reusedNote(check.Reused, ""))
	}
	for _, news := range last.News {
		if tell(news.deliveryKey, news.message) {
			d.ledgerSync.told(key, news)
		}
	}
	if !check.Match {
		return
	}
	files, err := d.ledgerStore().SetAsides(ledger.SetAsideDir(d.Registry.Path()), key, told.files[key])
	if err != nil {
		told.failed[key] = time.Now()
		d.log.Printf("ledger sync with %s: read what was set aside of %s: %s", host.record.Name, key, err)
		return
	}
	for _, aside := range files {
		if tell(ledgerNoticeKey("repaired", key, filepath.Base(aside.File)), "[agenthail] "+repairedNews(d.hostIdentity().Name, host.record.Name, key, aside)) {
			if told.files[key] == nil {
				told.files[key] = map[string]bool{}
			}
			told.files[key][aside.File] = true
		}
	}
}

func ledgerNoticeKey(kind string, parts ...string) string {
	sum := sha256.Sum256([]byte(strings.Join(parts, "\x00")))
	return "ledger-" + kind + "-" + hex.EncodeToString(sum[:12])
}

func ledgerWayOut(key, owner string, check ledgerLogCheck) string {
	out := "\nIf " + owner + "'s version is the right one, the person can take it from a terminal on this host: agenthail ledger owner --accept --project " + key
	if check.Stopped != "" {
		out = "\nWrites that need " + owner + " are refused here meanwhile. If a newer copy of its registry exists, restoring that there ends this." + out
	}
	return out
}

func repairedNews(here, owner, key string, aside ledger.SetAside) string {
	news := fmt.Sprintf("%s went back to an earlier copy of the ledger for %s, so %s now follows %s's version.", owner, key, here, owner)
	if aside.Events > 0 {
		news += fmt.Sprintf("\nEvents only %s still had were set aside in %s there: %d.", here, aside.File, aside.Events)
	}
	if aside.Resent > 0 {
		news += fmt.Sprintf("\nEvents with the person's messages sent to %s again: %d.", owner, aside.Resent)
	}
	return news + reusedNote(aside.Reused, aside.File)
}

func hiddenNews(here, owner, key string, check *ledgerLogCheck, hidden ledger.Hidden) ledgerNews {
	messages := hidden.Messages()
	message := fmt.Sprintf("[agenthail] %s went back to an earlier copy of its registry, and %s then dropped events that %s recorded in the ledger for %s. They are sent again now: messages from the person: %d.", here, owner, here, key, messages)
	if others := len(hidden.Events) - messages; others > 0 {
		message += fmt.Sprintf(" Other events: %d.", others)
	}
	return ledgerNews{
		deliveryKey: ledgerNoticeKey("sent-again", key, fmt.Sprint(check.FirstDifference), check.localAt),
		message:     message + "\nNothing was lost. A message that was already filed under a goal can show as unfiled; attach it again.",
	}
}

func reusedNote(ids []ledger.ReusedID, file string) string {
	if len(ids) == 0 {
		return ""
	}
	note := "\nThese ids no longer name what they did, so check held items, PR links and notes that use them:"
	for i, id := range ids {
		if i == ledgerNoticeNames {
			note += fmt.Sprintf("\n- and %d more", len(ids)-i)
			if file != "" {
				note += ", in the file"
			}
			break
		}
		note += "\n- " + id.String()
	}
	return note
}

func (d *Daemon) sendLedgerNotice(key, deliveryKey, message string) error {
	lead, err := d.ledgerLead(key)
	if err != nil {
		return err
	}
	_, err = d.sendNotice(noticeRecipient{sessionID: lead, role: "lead"}, message, deliveryKey)
	return err
}

func (d *Daemon) ledgerLead(key string) (string, error) {
	known, err := broadcast.Projects(d.Registry)
	if err != nil {
		return "", err
	}
	keys, err := projectresolve.NewProjectLedgerKeys(d.Registry, d.hostIdentity().ID)
	if err != nil {
		return "", err
	}
	service := d.coordinator()
	for _, project := range known {
		if found, _, err := keys.Of(project.ID); err != nil || found != key {
			continue
		}
		if spec, ok := service.HearingLead(project.ID); ok {
			if lead := service.LeadSession(spec); lead != "" && !service.Archived(lead) {
				return lead, nil
			}
		}
	}
	return "", errors.New("the project has no lead to tell")
}

func (d *Daemon) localLedgerAcceptOwnerHandler(w http.ResponseWriter, r *http.Request) {
	if !d.fromThePerson(w, r, ledgerAccept) {
		return
	}
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST for this endpoint.")
		return
	}
	var request daemonapi.LedgerAcceptOwnerRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, apiRequestBodyLimit)).Decode(&request); err != nil || request.ProjectKey == "" {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "projectKey is required.")
		return
	}
	result, err := d.acceptLedgerOwner(r.Context(), request)
	if err != nil {
		writeActionResult(w, actionResult{}, err)
		return
	}
	writeDashboardJSON(w, http.StatusOK, result)
}

func (d *Daemon) acceptLedgerOwner(ctx context.Context, request daemonapi.LedgerAcceptOwnerRequest) (daemonapi.LedgerAcceptOwnerResult, error) {
	key, store := request.ProjectKey, d.ledgerStore()
	owner, err := store.RemoteOwner(key)
	if err != nil {
		return daemonapi.LedgerAcceptOwnerResult{}, ledgerActionError(err)
	}
	host, found := d.pairedHost(owner)
	if owner == "" || !found {
		return daemonapi.LedgerAcceptOwnerResult{}, actionFailed(http.StatusConflict, "no_remote_owner", "No paired host keeps the ledger for "+key+".")
	}
	result, err := d.acceptLedgerOwnerLocked(ctx, host, request)
	if err != nil || !result.Done {
		return result, err
	}
	head, err := d.syncLedgerProject(ctx, host, key)
	d.recordLedgerSync(key, head, err)
	d.tellLedgerLead(host, key)
	return result, nil
}

func (d *Daemon) acceptLedgerOwnerLocked(ctx context.Context, host *pairedHost, request daemonapi.LedgerAcceptOwnerRequest) (daemonapi.LedgerAcceptOwnerResult, error) {
	host.ledgerMu.Lock()
	defer host.ledgerMu.Unlock()
	key, store := request.ProjectKey, d.ledgerStore()
	none := daemonapi.LedgerAcceptOwnerResult{}
	_, cursor, err := store.Owner(key)
	if err != nil {
		return none, ledgerActionError(err)
	}
	shared, err := store.LastShared(key)
	if err != nil {
		return none, ledgerActionError(err)
	}
	through := max(cursor, shared)
	theirs, err := d.ownerLedgerDigest(ctx, host, key, through)
	if err != nil {
		return none, ledgerHostActionError(host, err)
	}
	ours, err := store.LogDigest(key, through)
	if err != nil {
		return none, ledgerActionError(err)
	}
	if ours == theirs {
		return none, actionFailed(http.StatusConflict, "logs_match", "This host's log matches "+host.record.Name+"'s; there is nothing to accept.")
	}
	first, err := d.firstLedgerDifference(ctx, host, key, through)
	if err != nil {
		return none, ledgerHostActionError(host, err)
	}
	found, err := d.ledgerDivergence(ctx, host, key, first)
	if err != nil {
		return none, ledgerHostActionError(host, err)
	}
	if found.None() {
		return none, ledgerAcceptOvertaken
	}
	repair := found.Repair()
	file, err := d.writeLedgerSetAside(key, host, repair)
	if err != nil {
		return none, err
	}
	result := daemonapi.LedgerAcceptOwnerResult{ProjectKey: key, OwnerName: host.record.Name, First: first, Events: len(repair.SetAside), Resent: len(repair.Resend), File: file}
	if request.File == "" {
		return result, nil
	}
	if request.File != file {
		return none, ledgerAcceptOvertaken
	}
	if err := d.takeOwnerLedger(ctx, host, key, repair); err != nil {
		if errors.Is(err, errLedgerRepairOvertaken) || errors.Is(err, ledger.ErrLogMoved) {
			return none, ledgerAcceptOvertaken
		}
		return none, ledgerHostActionError(host, err)
	}
	d.ledgerSync.recordCheck(key, ledgerLogCheck{})
	d.log.Printf("ledger sync with %s: the person took its version of %s from owner position %d; %d events are in %s", host.record.Name, key, first, len(repair.SetAside), file)
	result.Done = true
	return result, nil
}
