package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"slices"
	"strconv"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/buildinfo"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/ledger"
)

const (
	ledgerSyncInterval     = 5 * time.Second
	ledgerReplayBatch      = 200
	ledgerReplayBatchBytes = ledger.MaxEventBytes
)

type ledgerSyncHealth struct {
	mu        sync.Mutex
	byProject map[string]ledgerSyncResult
}

type ledgerSyncResult struct {
	At       time.Time
	Error    string
	SyncedAt time.Time
	Head     int64
	Check    ledgerLogCheck
	News     []ledgerNews
}

type ledgerNews struct {
	deliveryKey, message string
}

func (h *ledgerSyncHealth) addNews(key string, news ledgerNews) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.byProject == nil {
		h.byProject = map[string]ledgerSyncResult{}
	}
	result := h.byProject[key]
	result.News = append(slices.Clone(result.News), news)
	h.byProject[key] = result
}

func (h *ledgerSyncHealth) told(key string, news ledgerNews) {
	h.mu.Lock()
	defer h.mu.Unlock()
	result := h.byProject[key]
	result.News = slices.DeleteFunc(slices.Clone(result.News), func(n ledgerNews) bool { return n == news })
	h.byProject[key] = result
}

func (h *ledgerSyncHealth) recordCheck(key string, check ledgerLogCheck) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.byProject == nil {
		h.byProject = map[string]ledgerSyncResult{}
	}
	result := h.byProject[key]
	changed := result.Check.Differs != check.Differs || result.Check.Stopped != check.Stopped || result.Check.FirstDifference != check.FirstDifference
	result.Check = check
	h.byProject[key] = result
	return changed
}

// record reports whether what a read shows of the sync, its error and the owner's head, changed.
func (h *ledgerSyncHealth) record(key string, head int64, err error) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.byProject == nil {
		h.byProject = map[string]ledgerSyncResult{}
	}
	result := h.byProject[key]
	before := result
	result.At, result.Error = time.Now(), ""
	if err != nil {
		result.Error = err.Error()
	} else {
		result.SyncedAt, result.Head = result.At, head
	}
	h.byProject[key] = result
	return result.Error != before.Error || result.Head != before.Head
}

func (d *Daemon) recordLedgerSync(key string, head int64, err error) {
	if d.ledgerSync.record(key, head, err) {
		d.ledgerChanged(key)
	}
}

func (h *ledgerSyncHealth) last(key string) (ledgerSyncResult, bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	result, ok := h.byProject[key]
	return result, ok
}

func (d *Daemon) wakeLedgerSync(host *pairedHost) {
	select {
	case host.ledgerWake <- struct{}{}:
	default:
	}
}

// A burst of records wakes the owner's sync loop once more at most: the wake
// channel holds one pending wake.
func (d *Daemon) wakeLedgerOwner(key string) {
	owner, err := d.ledger.RemoteOwner(key)
	if err != nil || owner == "" {
		return
	}
	if host, found := d.pairedHost(owner); found {
		d.wakeLedgerSync(host)
	}
}

func (d *Daemon) runHostLedgerSync(ctx context.Context, host *pairedHost) {
	ticker := time.NewTicker(d.federation.ledgerSyncEvery)
	defer ticker.Stop()
	for {
		if state, _ := host.status(); state == hostStateConnected {
			d.syncLedgerHost(ctx, host)
		}
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		case <-host.ledgerWake:
		}
	}
}

func (d *Daemon) syncLedgerHost(ctx context.Context, host *pairedHost) {
	keys, err := d.ledgerStore().SyncedProjects(host.record.ID)
	if err != nil {
		d.log.Printf("ledger sync with %s: list projects: %s", host.record.Name, err)
		return
	}
	for _, key := range keys {
		head, err := d.syncLedgerProject(ctx, host, key)
		d.recordLedgerSync(key, head, err)
		d.tellLedgerLead(host, key)
	}
}

func (d *Daemon) syncLedgerProject(ctx context.Context, host *pairedHost, key string) (int64, error) {
	host.ledgerMu.Lock()
	defer host.ledgerMu.Unlock()
	if !host.ledgerConfirmed[key] {
		if err := d.handOffProjectMoves(ctx, host, key); err != nil {
			return 0, err
		}
		if err := d.confirmLedgerOwnerLocked(ctx, host, key); err != nil {
			return 0, err
		}
	}
	head, err := d.pullLedger(ctx, host, key)
	if last, _ := d.ledgerSync.last(key); last.Check.Differs {
		return head, err
	}
	// Until one pull went through, a restored registry may still give new events numbers the owner knows, and the owner drops those.
	if !host.ledgerPulled[key] {
		return head, err
	}
	sent, sendErr := d.sendRecordedEvents(ctx, host, key)
	if err != nil || sendErr != nil || !sent {
		return head, cmp.Or(err, sendErr)
	}
	return d.pullLedger(ctx, host, key)
}

func (d *Daemon) sendRecordedEvents(ctx context.Context, host *pairedHost, key string) (sent bool, err error) {
	store := d.ledgerStore()
	for {
		pending, err := store.PendingReplay(key, ledgerReplayBatch)
		if err != nil || len(pending) == 0 {
			return sent, err
		}
		batch := replayBatch(pending)
		var answer ledgerReplayResponse
		if err := d.ledgerHostCall(ctx, host, http.MethodPost, "/api/v1/ledger/sync/replay", nil, ledgerReplayRequest{ProjectKey: key, Events: ledger.ToWire(batch)}, &answer); err != nil {
			return sent, err
		}
		if err := store.MarkReplayed(key, batch, answer.OwnerSeqs); err != nil {
			return sent, err
		}
		sent = true
	}
}

func replayBatch(pending []ledger.Event) []ledger.Event {
	size := 0
	for i, e := range pending {
		size += len(e.Payload) + 256
		if i > 0 && size > ledgerReplayBatchBytes {
			return pending[:i]
		}
	}
	return pending
}

func (d *Daemon) pullLedger(ctx context.Context, host *pairedHost, key string) (int64, error) {
	store := d.ledgerStore()
	if last, _ := d.ledgerSync.last(key); last.Check.Stopped != "" {
		theirs, err := d.ownerLedgerDigest(ctx, host, key, last.Check.Through)
		if err != nil {
			return last.Head, err
		}
		if theirs == last.Check.owner {
			return last.Head, ledgerStopped{last.Check.Stopped}
		}
	}
	compared, unchanged, repaired := false, false, false
	for {
		_, cursor, err := store.Owner(key)
		if err != nil {
			return 0, err
		}
		page, err := d.ledgerEventsAfter(ctx, host, key, cursor)
		if err != nil {
			return 0, err
		}
		if len(page.Events) > 0 && !compared && cursor > 0 {
			digest, err := d.ownerLedgerDigest(ctx, host, key, cursor)
			if last, _ := d.ledgerSync.last(key); err != nil && last.Check.Differs {
				return page.Head, err
			}
			if err == nil {
				again, err := d.settleLedgerLog(ctx, host, key, &digest, page.Head, false, repaired)
				if err != nil {
					return page.Head, err
				}
				if again {
					repaired = true
					continue
				}
				unchanged = true
			}
		}
		compared = true
		if err := store.ApplyPulled(key, host.record.ID, ledger.FromWire(key, page.Events)); err != nil {
			return 0, err
		}
		if len(page.Events) < ledgerPullPage {
			if host.ledgerPulled == nil {
				host.ledgerPulled = map[string]bool{}
			}
			host.ledgerPulled[key] = true
			again, err := d.settleLedgerLog(ctx, host, key, page.Digest, page.Head, unchanged, repaired)
			if err != nil || !again {
				return page.Head, err
			}
			compared, unchanged, repaired = false, false, true
		}
	}
}

func (d *Daemon) ledgerEventsAfter(ctx context.Context, host *pairedHost, key string, after int64) (ledgerEventsResponse, error) {
	query := url.Values{"projectKey": {key}, "after": {strconv.FormatInt(after, 10)}, "limit": {strconv.Itoa(ledgerPullPage)}}
	var page ledgerEventsResponse
	err := d.ledgerHostCall(ctx, host, http.MethodGet, "/api/v1/ledger/sync/events", query, nil, &page)
	var status hosts.StatusError
	if errors.As(err, &status) && status.Status == http.StatusConflict {
		delete(host.ledgerConfirmed, key)
	}
	return page, err
}

func (d *Daemon) ledgerHostCall(ctx context.Context, host *pairedHost, method, path string, query url.Values, body, out any) error {
	var data []byte
	header := http.Header{}
	if body != nil {
		var err error
		if data, err = json.Marshal(body); err != nil {
			return err
		}
		header.Set("Content-Type", "application/json")
	}
	response, err := host.client.Do(ctx, method, path, query, data, header)
	if err != nil {
		return err
	}
	answer, err := hosts.ReadResponse(response)
	if err != nil {
		return d.outdatedLedgerHost(host, err)
	}
	if out == nil {
		return nil
	}
	return json.Unmarshal(answer, out)
}

type ledgerHostOutdated struct {
	host, theirs, ours, refusal string
}

func (e ledgerHostOutdated) Error() string {
	return fmt.Sprintf("update Agenthail on %s: it runs %s, older than this host's %s, and does not know what this host sent (%s), so nothing was recorded there", e.host, e.theirs, e.ours, e.refusal)
}

func (d *Daemon) outdatedLedgerHost(host *pairedHost, err error) error {
	var status hosts.StatusError
	if !errors.As(err, &status) || status.Code != ledgerUnknownKeyCode {
		return err
	}
	if outdated, older := d.olderLedgerHost(host, status.Message); older {
		return outdated
	}
	return d.refusedLedgerKey(host, status.Message)
}

type ledgerKeyRefused struct{ message string }

func (e ledgerKeyRefused) Error() string { return e.message }

func (d *Daemon) refusedLedgerKey(host *pairedHost, refusal string) ledgerKeyRefused {
	theirs := "a build it has not named"
	if build := host.reportedBuild(); build != nil {
		theirs = build.String()
	}
	return ledgerKeyRefused{fmt.Sprintf("%s refused a key this host knows (%s); nothing was recorded. %s runs %s and this host runs %s.", host.record.Name, refusal, host.record.Name, theirs, d.build)}
}

func (d *Daemon) olderLedgerHost(host *pairedHost, refusal string) (ledgerHostOutdated, bool) {
	build := host.reportedBuild()
	if build == nil {
		return ledgerHostOutdated{}, false
	}
	if older, known := buildinfo.Older(*build, d.build); !known || !older {
		return ledgerHostOutdated{}, false
	}
	return ledgerHostOutdated{host: host.record.Name, theirs: build.Version, ours: d.build.Version, refusal: refusal}, true
}

func ledgerHostActionError(host *pairedHost, err error) error {
	var refused ledgerKeyRefused
	if errors.As(err, &refused) {
		return actionFailed(http.StatusBadRequest, ledgerUnknownKeyCode, refused.message)
	}
	var outdated ledgerHostOutdated
	if errors.As(err, &outdated) {
		return actionFailed(http.StatusServiceUnavailable, ledgerOwnerOutdatedCode, fmt.Sprintf("Update Agenthail on %s, then retry: it runs %s, older than this host's %s, and does not know what this host sent (%s). Nothing was recorded.", outdated.host, outdated.theirs, outdated.ours, outdated.refusal))
	}
	var status hosts.StatusError
	if errors.As(err, &status) && status.Status == http.StatusConflict {
		return actionFailed(http.StatusConflict, "refused", status.Message)
	}
	return actionFailed(http.StatusBadGateway, "ledger_owner_unreachable", "The ledger owner "+host.record.Name+" could not be reached: "+err.Error())
}
