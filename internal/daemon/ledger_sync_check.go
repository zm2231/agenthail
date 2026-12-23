package daemon

import (
	"context"
	"net/http"
	"net/url"
	"strconv"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
)

type ledgerLogCheck struct {
	At              time.Time
	Through         int64
	Match           bool
	Differs         bool
	FirstDifference int64
	Stopped         string
	Held            string
	Reused          []ledger.ReusedID
	Error           string
	owner, local    ledger.LogDigest
	shared          int64
	localBefore     string
	localAt         string
}

// prefixKnown: this pass already saw the owner's log unchanged through this host's cursor, so an earlier first difference still stands.
func (d *Daemon) checkLedgerLog(ctx context.Context, host *pairedHost, key string, owner *ledger.LogDigest, head int64, prefixKnown bool) ledgerLogCheck {
	check := ledgerLogCheck{At: time.Now()}
	if owner == nil {
		check.Error = host.record.Name + " sent no log digest with its last page"
		return check
	}
	check.Through, check.owner = owner.Through, *owner
	store := d.ledgerStore()
	local, err := d.runningLedgerDigest(key, owner.Through)
	if err == nil && local != *owner {
		local, err = store.LogDigest(key, owner.Through)
	}
	if err != nil {
		check.Error = err.Error()
		return check
	}
	check.local = local
	shared, err := store.LastShared(key)
	if err != nil {
		check.Error = err.Error()
		return check
	}
	check.shared = shared
	if local == *owner && shared <= max(head, owner.Through) {
		check.Match = true
		return check
	}
	check.Differs = true
	last, _ := d.ledgerSync.last(key)
	if was := last.Check; was.Differs && was.FirstDifference > 0 && was.Error == "" {
		if was.owner == *owner && was.local == local && was.shared == shared {
			was.At = check.At
			return was
		}
		if prefixKnown && was.FirstDifference <= owner.Through {
			before, at, err := localAround(store, key, was.FirstDifference)
			if err != nil {
				check.Error = err.Error()
				return check
			}
			if before == was.localBefore && at == was.localAt {
				was.At, was.Through, was.owner, was.local, was.shared = check.At, check.Through, check.owner, check.local, shared
				return was
			}
		}
	}
	through := max(owner.Through, shared)
	first, err := d.firstLedgerDifference(ctx, host, key, through)
	if err != nil {
		check.Error = "the logs differ through owner position " + strconv.FormatInt(through, 10) + "; locating the first difference failed: " + err.Error()
		return check
	}
	check.FirstDifference = first
	if check.localBefore, check.localAt, err = localAround(store, key, first); err != nil {
		check.Error = err.Error()
	}
	return check
}

func (d *Daemon) runningLedgerDigest(key string, through int64) (ledger.LogDigest, error) {
	digest, differed, err := d.ledgerStore().RunningLogDigest(key, through, time.Now())
	if differed {
		d.log.Printf("ledger %s: the running log digest through %d did not match the full one; using the full one", key, through)
	}
	return digest, err
}

// localAround is this host's digest just before and at the first difference.
func localAround(store *ledger.Store, key string, first int64) (string, string, error) {
	before, err := store.LogDigest(key, first-1)
	if err != nil {
		return "", "", err
	}
	at, err := store.LogDigest(key, first)
	return before.SHA256, at.SHA256, err
}

func (d *Daemon) firstLedgerDifference(ctx context.Context, host *pairedHost, key string, through int64) (int64, error) {
	store := d.ledgerStore()
	agree, differ := int64(0), through
	for differ-agree > 1 {
		mid := agree + (differ-agree)/2
		owner, err := d.ownerLedgerDigest(ctx, host, key, mid)
		if err != nil {
			return 0, err
		}
		local, err := store.LogDigest(key, mid)
		if err != nil {
			return 0, err
		}
		if local == owner {
			agree = mid
		} else {
			differ = mid
		}
	}
	return differ, nil
}

func (d *Daemon) ownerLedgerDigest(ctx context.Context, host *pairedHost, key string, through int64) (ledger.LogDigest, error) {
	var owner ledger.LogDigest
	err := d.ledgerHostCall(ctx, host, http.MethodGet, "/api/v1/ledger/sync/digest", url.Values{"projectKey": {key}, "through": {strconv.FormatInt(through, 10)}}, nil, &owner)
	return owner, err
}

func (d *Daemon) apiLedgerSyncDigestHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET for this endpoint.")
		return
	}
	query := r.URL.Query()
	through, err := strconv.ParseInt(query.Get("through"), 10, 64)
	if err != nil || through < 0 {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "through must be an owner position.")
		return
	}
	digest, err := d.ledgerStore().OwnerLogDigest(query.Get("projectKey"), through)
	if err != nil {
		writeLedgerError(w, err)
		return
	}
	writeVerbatimJSON(w, http.StatusOK, digest)
}
