package daemon

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

type mcpWakeupInput struct {
	Target  string      `json:"target,omitempty" jsonschema:"Who to wake: me, or a session's @alias or id you may message."`
	At      string      `json:"at,omitempty" jsonschema:"When, with its zone offset, such as 2026-12-14T18:47:00-06:00."`
	After   minutesText `json:"after,omitempty" jsonschema:"Minutes from now, instead of at."`
	Message string      `json:"message,omitempty" jsonschema:"What the wake says; empty wakes with no words of yours."`
	List    bool        `json:"list,omitempty" jsonschema:"List the pending wakeups you set or that are for you."`
	Cancel  int64       `json:"cancel,omitempty" jsonschema:"Cancel the pending wakeup with this id."`
}

type wakeupRow struct {
	ID      int64     `json:"id"`
	From    string    `json:"from"`
	For     string    `json:"for"`
	Due     time.Time `json:"due"`
	Message string    `json:"message,omitempty"`
}

func (d *Daemon) mcpWakeup(ctx context.Context, caller *mcpCaller, input mcpWakeupInput) (any, error) {
	scheduling := strings.TrimSpace(input.Target) != "" || strings.TrimSpace(input.At) != "" || input.After != "" || input.Message != ""
	switch {
	case input.List && (scheduling || input.Cancel != 0), input.Cancel != 0 && scheduling:
		return nil, refuse("invalid", "Give list, cancel, or a wakeup to set (target with at or after), one at a time.")
	case input.List:
		return d.listWakeups(caller.session.ID)
	case input.Cancel != 0:
		return d.cancelWakeup(caller.session.ID, input.Cancel)
	}
	w, err := d.setWakeup(ctx, caller, input, time.Now())
	if err != nil {
		return nil, err
	}
	return map[string]any{"ok": true, "wakeup": d.wakeupRow(w), "then": fmt.Sprintf("It fires at %s. Cancel it with agenthail_wakeup {cancel: %d}.", dueText(w.Due), w.ID)}, nil
}

func (d *Daemon) setWakeup(ctx context.Context, caller *mcpCaller, input mcpWakeupInput, now time.Time) (registry.Wakeup, error) {
	if caller.remote != "" || caller.extension != "" {
		return registry.Wakeup{}, refuse("invalid", "A wakeup is set from a session on its own computer.")
	}
	due, err := scheduledTime(input.At, string(input.After), now)
	if err != nil {
		return registry.Wakeup{}, err
	}
	target := strings.TrimSpace(input.Target)
	switch strings.ToLower(target) {
	case "":
		return registry.Wakeup{}, refuse("invalid", "target is who to wake: me, or a session's @alias or id.")
	case "me", caller.session.ID:
		target = caller.session.ID
	default:
		session, _, err := d.mcpReachTarget(ctx, caller, target, reachMessage)
		if err != nil {
			return registry.Wakeup{}, err
		}
		target = session.ID
		if d.coordinator().Archived(target) {
			return registry.Wakeup{}, refuse("invalid", fmt.Sprintf("%s is archived: nothing would hear the wakeup.", d.answerTarget(target)))
		}
	}
	w, err := d.Registry.AddWakeup(registry.Wakeup{Source: caller.session.ID, Target: target, Message: strings.TrimSpace(input.Message), Due: due, Created: now.UTC()})
	if errors.Is(err, registry.ErrWakeupsFull) {
		return registry.Wakeup{}, refuse("invalid", fmt.Sprintf("You have %d wakeups pending, the most you may: cancel one first; list them with agenthail_wakeup {list: true}.", registry.WakeupsPendingLimit))
	}
	return w, err
}

func (d *Daemon) listWakeups(sessionID string) (any, error) {
	pending, err := d.Registry.PendingWakeups(sessionID)
	if err != nil {
		return nil, err
	}
	rows := make([]wakeupRow, 0, len(pending))
	for _, w := range pending {
		rows = append(rows, d.wakeupRow(w))
	}
	return map[string]any{"wakeups": rows}, nil
}

func (d *Daemon) cancelWakeup(sessionID string, id int64) (any, error) {
	w, err := d.Registry.CancelWakeup(id, sessionID, time.Now())
	switch {
	case errors.Is(err, registry.ErrWakeupNotFound):
		return nil, refuse("not_found", fmt.Sprintf("No pending wakeup has id %d: it fired, was cancelled, or never was. List them with agenthail_wakeup {list: true}.", id))
	case errors.Is(err, registry.ErrWakeupFiring):
		return nil, refuse("conflict", fmt.Sprintf("Wakeup %d is due and being delivered now, so it can no longer be cancelled.", id))
	case errors.Is(err, registry.ErrWakeupNotYours):
		return nil, refuse("refused", fmt.Sprintf("Wakeup %d was set by another session for another session: only the one that set it or the one it is for may cancel it.", id))
	case err != nil:
		return nil, err
	}
	return map[string]any{"ok": true, "cancelled": d.wakeupRow(w)}, nil
}

func (d *Daemon) wakeupRow(w registry.Wakeup) wakeupRow {
	return wakeupRow{ID: w.ID, From: d.answerTarget(w.Source), For: d.answerTarget(w.Target), Due: w.Due, Message: w.Message}
}

// startWakeupSweep fires due wakeups off the scan, one sweep at a time: a send to another host may take a while.
func (d *Daemon) startWakeupSweep() {
	if !d.wakeupSweeping.CompareAndSwap(false, true) {
		return
	}
	if !d.background.start(func(ctx context.Context) {
		defer d.wakeupSweeping.Store(false)
		d.sweepWakeups(ctx, time.Now())
	}) {
		d.wakeupSweeping.Store(false)
	}
}

func (d *Daemon) sweepWakeups(ctx context.Context, now time.Time) {
	due, err := d.Registry.DueWakeups(now, now.Add(-wakeupClaimStale))
	if err != nil {
		d.log.Printf("wakeups: %s", err)
		return
	}
	for _, w := range due {
		claimed, err := d.Registry.ClaimWakeup(w, now)
		if err != nil || !claimed {
			if err != nil {
				d.log.Printf("wakeup %d: claim it: %s", w.ID, err)
			}
			continue
		}
		if err := d.fireWakeup(ctx, w, now); err != nil {
			d.log.Printf("wakeup %d for %s: %s; tried again on the next pass", w.ID, d.resolveDisplay(w.Target), err)
			if err := d.Registry.ReleaseWakeup(w.ID); err != nil {
				d.log.Printf("wakeup %d: release it: %s", w.ID, err)
			}
		}
	}
}

// wakeupClaimStale is how long a claimed wakeup waits for its sweep before another takes it over, as after a stop
// mid-delivery; every delivery is keyed, so the second cannot deliver it twice.
const wakeupClaimStale = 2 * time.Minute

func wakeupKey(id int64) string { return fmt.Sprintf("wakeup:%d", id) }

// fireWakeup delivers a due wakeup once: a wake of one's own, or one whose setter is archived, comes from Agenthail;
// any other goes as a message from its setter through the path agenthail_send takes, its reach checked again. An
// error leaves it pending for the next pass; a refusal ends it and tells the setter.
func (d *Daemon) fireWakeup(ctx context.Context, w registry.Wakeup, now time.Time) error {
	target, setter := d.answerTarget(w.Target), d.answerTarget(w.Source)
	set := fmt.Sprintf("set at %s for %s.%s", dueText(w.Created), dueText(w.Due), lateText(w.Due, now))
	words := ""
	if w.Message != "" {
		words = "\n" + w.Message
	}
	if d.coordinator().Archived(w.Target) {
		return d.endWakeup(w, now, "archived", fmt.Sprintf("[agenthail] Your wakeup for %s wasn't delivered: it's archived.\nIt was wakeup %d, %s", target, w.ID, set))
	}
	if w.Target == w.Source {
		if _, err := d.sendNotice(noticeRecipient{sessionID: w.Target, role: "wakeup"}, "[agenthail] Your wakeup is due: you "+set+words, wakeupKey(w.ID)); err != nil {
			return err
		}
		return d.endWakeup(w, now, "delivered", "")
	}
	if d.coordinator().Archived(w.Source) {
		if _, err := d.sendNotice(noticeRecipient{sessionID: w.Target, role: "wakeup"}, fmt.Sprintf("[agenthail] A wakeup %s %s It is archived now, so Agenthail delivers it.%s", setter, set, words), wakeupKey(w.ID)); err != nil {
			return err
		}
		return d.endWakeup(w, now, "delivered", "")
	}
	record, err := d.Registry.Caller(w.Source)
	if err != nil {
		return err
	}
	caller, err := d.agentCaller(record)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(ctx, surfaceOperationTimeout)
	defer cancel()
	session, notice, err := d.mcpReachTarget(ctx, caller, w.Target, reachMessage)
	if err == nil {
		_, err = d.sendReached(ctx, caller, session, notice, "Wakeup "+set+words, "", mcpWrite{ClientRequestID: wakeupKey(w.ID)})
	}
	var refusal *mcpRefusal
	if errors.As(err, &refusal) {
		return d.endWakeup(w, now, "refused: "+refusal.Message, fmt.Sprintf("[agenthail] Your wakeup for %s wasn't delivered: %s\nIt was wakeup %d, %s", target, refusal.Message, w.ID, set))
	}
	if err != nil {
		return err
	}
	return d.endWakeup(w, now, "delivered", "")
}

func (d *Daemon) endWakeup(w registry.Wakeup, now time.Time, outcome, tell string) error {
	if tell != "" && !d.coordinator().Archived(w.Source) {
		if _, err := d.sendNotice(noticeRecipient{sessionID: w.Source, role: "wakeup"}, tell, wakeupKey(w.ID)+":undelivered"); err != nil {
			return err
		}
	}
	_, err := d.Registry.FinishWakeup(w.ID, now, outcome)
	return err
}

func (d *Daemon) doWakeup(ctx context.Context, p principal, request dashboardActionRequest) (actionResult, error) {
	if _, fromHost := requestingHost(ctx); fromHost || p.Kind != principalPerson {
		return actionResult{}, actionFailed(http.StatusForbidden, "forbidden", "a wakeup is set by a session on this computer, through agenthail wakeup or agenthail_wakeup")
	}
	if request.Wakeup == nil {
		return actionResult{}, invalidRequest("wakeup is required")
	}
	if strings.TrimSpace(request.SourceSessionID) == "" {
		return actionResult{}, invalidRequest("a wakeup is set by an agent session: run agenthail wakeup inside one")
	}
	record, err := d.Registry.Caller(request.SourceSessionID)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusNotFound, "not_found", "the session the wakeup is set from was not found")
	}
	caller, err := d.agentCaller(record)
	if err != nil {
		return actionResult{}, err
	}
	out, err := d.mcpWakeup(ctx, caller, *request.Wakeup)
	var refusal *mcpRefusal
	if errors.As(err, &refusal) {
		status := http.StatusBadRequest
		switch refusal.Code {
		case "not_found":
			status = http.StatusNotFound
		case "refused", "out_of_scope", "exceeds_ceiling":
			status = http.StatusForbidden
		case "conflict":
			status = http.StatusConflict
		}
		return actionResult{}, actionFailed(status, refusal.Code, refusal.Message)
	}
	if err != nil {
		return actionResult{}, err
	}
	return actionOK(out), nil
}
