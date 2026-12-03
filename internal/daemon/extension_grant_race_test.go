package daemon

import (
	"context"
	"net/http"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/extension"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func raiseNotesGrant(t *testing.T, f *extensionFixture) registry.Ask {
	t.Helper()
	if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "approve", "id": "notes", "sessionId": "to"}); response.StatusCode != http.StatusForbidden {
		t.Fatalf("approve from a session answered %d %s", response.StatusCode, body)
	}
	asks := openGrantAsks(t, f.d.Registry, "to")
	if len(asks) != 1 {
		t.Fatalf("the approve raised %+v", asks)
	}
	return asks[0]
}

func notesGranted(t *testing.T, f *extensionFixture) bool {
	t.Helper()
	grant, err := f.d.extensions.approvals.Granted("notes")
	if err != nil {
		t.Fatal(err)
	}
	return len(grant.Capabilities) > 0
}

func TestAnApprovalThatLosesToAnotherAnswerGrantsNothing(t *testing.T) {
	f := startExtensionFixture(t)
	writeExtension(t, extension.Workspace(f.home), "notes", `{"label": "Notes", "capabilities": ["read.all"]}`)
	f.turn(t, "to", "turn-1")

	read := raiseNotesGrant(t, f)
	if withdrawn, err := f.d.Registry.WithdrawAsk(read.ID, time.Now()); err != nil || !withdrawn {
		t.Fatalf("withdraw = %v, %v", withdrawn, err)
	}
	person := principal{ID: localDashboardPrincipal, Kind: principalPerson}
	if _, err := f.d.answerExtensionGrant(context.Background(), read, surface.Response{Choices: []string{extensionGrantYes}}, person, registry.AskToPerson); err == nil || !strings.Contains(err.Error(), "already answered") {
		t.Fatalf("an approval of an ask settled after it was read answered %v", err)
	}
	if notesGranted(t, f) {
		t.Fatal("an approval that lost to another answer granted the extension")
	}

	for round := range 5 {
		ask := raiseNotesGrant(t, f)
		statuses := make(chan string, 2)
		var wg sync.WaitGroup
		for _, choice := range []string{extensionGrantYes, extensionGrantNo} {
			wg.Add(1)
			go func() {
				defer wg.Done()
				if f.answer(t, ask, choice) == http.StatusOK {
					statuses <- choice
				}
			}()
		}
		wg.Wait()
		close(statuses)
		var won []string
		for choice := range statuses {
			won = append(won, choice)
		}
		answered, _, err := f.d.Registry.Ask(ask.ID)
		if err != nil || len(won) != 1 || answered.State != registry.AskAnswered || answered.Answer.Answers[ask.Questions[0].Question] != won[0] {
			t.Fatalf("round %d: answers that succeeded %v, ask %+v, %v", round, won, answered, err)
		}
		if granted := notesGranted(t, f); granted != slices.Equal(won, []string{extensionGrantYes}) {
			t.Fatalf("round %d: %s won but granted = %v", round, won[0], granted)
		}
		if granted := notesGranted(t, f); granted {
			if err := f.d.extensions.approvals.Forget("notes"); err != nil {
				t.Fatal(err)
			}
		}
	}
}

func TestAGrantAskLeftAnsweredButNotAppliedIsSettledWhenTheDaemonStarts(t *testing.T) {
	f := startExtensionFixture(t)
	writeExtension(t, extension.Workspace(f.home), "notes", `{"label": "Notes", "capabilities": ["read.all"]}`)
	f.turn(t, "to", "turn-1")
	claim := func(ask registry.Ask, choice string) {
		t.Helper()
		if claimed, err := f.d.Registry.ClaimAsk(ask.ID, registry.AskAnswer{Answers: map[string]string{ask.Questions[0].Question: choice}}, registry.AskToPerson, "the person", time.Now()); err != nil || !claimed {
			t.Fatalf("claim %s = %v, %v", ask.ID, claimed, err)
		}
	}
	state := func(ask registry.Ask) registry.Ask {
		t.Helper()
		current, _, err := f.d.Registry.Ask(ask.ID)
		if err != nil {
			t.Fatal(err)
		}
		return current
	}

	unsaved := raiseNotesGrant(t, f)
	claim(unsaved, extensionGrantYes)
	f.d.settleExtensionGrants()
	if got := state(unsaved); got.State != registry.AskOpen {
		t.Fatalf("an approval that was never saved left its ask %s", got.State)
	}
	if status := f.answer(t, unsaved, extensionGrantNo); status != http.StatusOK || notesGranted(t, f) {
		t.Fatalf("declining the reopened ask answered %d, granted %v", status, notesGranted(t, f))
	}

	saved := raiseNotesGrant(t, f)
	claim(saved, extensionGrantYes)
	ext, err := f.d.onDisk("notes")
	if err != nil {
		t.Fatal(err)
	}
	if err := f.d.extensions.approvals.Grant("notes", ext.Manifest); err != nil {
		t.Fatal(err)
	}
	f.d.settleExtensionGrants()
	if got := state(saved); got.State != registry.AskAnswered || got.AppliedAt.IsZero() || !notesGranted(t, f) {
		t.Fatalf("an approval saved before the daemon stopped left its ask %+v", got)
	}
	grants, err := f.d.extensions.grants.read()
	if err != nil || len(grants) != 0 {
		t.Fatalf("grants left behind %+v, %v", grants, err)
	}
	eventually(t, "the settled ask's notification withdrawn", func() bool {
		pending, err := f.d.Registry.PendingNotificationWithdraws()
		if err != nil {
			t.Fatal(err)
		}
		return !slices.ContainsFunc(pending, func(w registry.NotificationWithdraw) bool { return w.AskID == saved.ID })
	})
}

func TestApprovingAnExtensionOutsideItsAskClosesTheAsk(t *testing.T) {
	f := startExtensionFixture(t)
	writeExtension(t, extension.Workspace(f.home), "notes", `{"label": "Notes", "capabilities": ["read.all"]}`)
	f.turn(t, "to", "turn-1")
	ask := raiseNotesGrant(t, f)

	if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "approve", "id": "notes"}); response.StatusCode != http.StatusOK {
		t.Fatalf("the person's approve answered %d %s", response.StatusCode, body)
	}
	got, _, err := f.d.Registry.Ask(ask.ID)
	if err != nil {
		t.Fatal(err)
	}
	if got.State != registry.AskAnswered || got.AppliedAt.IsZero() || got.Answer.Answers[ask.Questions[0].Question] != extensionGrantYes || got.AnsweredBy != registry.AskToPerson {
		t.Fatalf("the ask for what the person approved was left %+v", got)
	}
	if asks := openGrantAsks(t, f.d.Registry, "to"); len(asks) != 0 {
		t.Fatalf("approving left asks open: %+v", asks)
	}
	if status := f.answer(t, ask, extensionGrantNo); status == http.StatusOK {
		t.Fatal("the closed ask still took a decline")
	}
}

func TestAnOpenGrantAskTheExtensionAlreadyHasIsClosedWhenTheDaemonStarts(t *testing.T) {
	f := startExtensionFixture(t)
	writeExtension(t, extension.Workspace(f.home), "notes", `{"label": "Notes", "capabilities": ["read.all"]}`)
	f.turn(t, "to", "turn-1")
	granted := raiseNotesGrant(t, f)
	ext, err := f.d.onDisk("notes")
	if err != nil {
		t.Fatal(err)
	}
	if err := f.d.extensions.approvals.Grant("notes", ext.Manifest); err != nil {
		t.Fatal(err)
	}
	writeExtension(t, extension.Workspace(f.home), "notes", `{"label": "Notes", "capabilities": ["read.all", "control.all"]}`)
	f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "approve", "id": "notes", "sessionId": "to"})
	asks := openGrantAsks(t, f.d.Registry, "to")
	if len(asks) != 2 {
		t.Fatalf("the second approve raised %+v", asks)
	}
	changed := asks[slices.IndexFunc(asks, func(ask registry.Ask) bool { return ask.ID != granted.ID })]

	f.d.settleExtensionGrants()
	state := func(ask registry.Ask) string {
		t.Helper()
		got, _, err := f.d.Registry.Ask(ask.ID)
		if err != nil {
			t.Fatal(err)
		}
		return got.State
	}
	if got := state(granted); got != registry.AskAnswered {
		t.Fatalf("an ask for an approval already in effect was left %s", got)
	}
	if got := state(changed); got != registry.AskOpen {
		t.Fatalf("an ask for more than was approved was left %s", got)
	}
}
