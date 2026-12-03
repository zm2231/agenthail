package registry

import (
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestALimitStopHoldsTheQueueUntilItIsReleased(t *testing.T) {
	r := openTestRegistry(t)
	session := surface.Session{ID: "limited", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	if _, err := r.QueueMessageWithKey(session.ID, "next step", ""); err != nil {
		t.Fatal(err)
	}
	resets := time.Date(2026, 10, 23, 3, 20, 0, 0, time.UTC)
	stop := surface.LimitStop{TurnID: "u1", RefusedAt: resets.Add(-time.Hour), ResetsAt: resets}
	if err := r.RecordLimitStop(session, "/roots/work", stop); err != nil {
		t.Fatal(err)
	}
	now := resets.Add(-time.Minute)
	if claimed, err := r.ClaimNextMessage(session.ID, now); err != nil || claimed != nil {
		t.Fatalf("a limited session's queue was claimed: %+v err=%v", claimed, err)
	}
	rows, err := r.ListQueue(false, nil)
	if err != nil || len(rows) != 1 || rows[0].HeldBy != QueueHeldLimited {
		t.Fatalf("rows=%+v err=%v", rows, err)
	}
	resumes, err := r.LimitResumes()
	if err != nil || len(resumes) != 1 || resumes[0].AccountKey != "/roots/work" || resumes[0].State != LimitResumeWaiting || !resumes[0].ResetsAt.Equal(resets) || resumes[0].TurnID != "u1" {
		t.Fatalf("resumes=%+v err=%v", resumes, err)
	}

	if err := r.RecordLimitStop(session, "/roots/work", stop); err != nil {
		t.Fatal(err)
	}
	if released, err := r.ReleaseLimitStop(session.ID, "u1", "", "", now); err != nil || !released {
		t.Fatalf("released=%v err=%v", released, err)
	}
	if err := r.RecordLimitStop(session, "/roots/work", stop); err != nil {
		t.Fatal(err)
	}
	if resumes, _ := r.LimitResumes(); resumes[0].State != LimitResumeReleased {
		t.Fatalf("observing the same stop again reset its state: %+v", resumes)
	}
	if claimed, err := r.ClaimNextMessage(session.ID, now); err != nil || claimed == nil || claimed.Message != "next step" {
		t.Fatalf("a released session's queue was not claimed: %+v err=%v", claimed, err)
	}
}

func TestANewRefusalStartsANewStopAndAClearedStopIsGone(t *testing.T) {
	r := openTestRegistry(t)
	session := surface.Session{ID: "limited", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	first := surface.LimitStop{TurnID: "u1", RefusedAt: time.Unix(1000, 0)}
	if err := r.RecordLimitStop(session, "", first); err != nil {
		t.Fatal(err)
	}
	if released, err := r.ReleaseLimitStop(session.ID, "u1", "", "", time.Unix(2000, 0)); err != nil || !released {
		t.Fatalf("released=%v err=%v", released, err)
	}
	if released, err := r.ReleaseLimitStop(session.ID, "other", "", "", time.Unix(2000, 0)); err != nil || released {
		t.Fatalf("a release for another turn applied: released=%v err=%v", released, err)
	}
	second := surface.LimitStop{TurnID: "u2", RefusedAt: time.Unix(3000, 0), ResetsAt: time.Unix(9000, 0)}
	if err := r.RecordLimitStop(session, "", second); err != nil {
		t.Fatal(err)
	}
	resumes, err := r.LimitResumes()
	if err != nil || len(resumes) != 1 || resumes[0].TurnID != "u2" || resumes[0].State != LimitResumeWaiting || resumes[0].Attempts != 0 {
		t.Fatalf("resumes=%+v err=%v", resumes, err)
	}
	if err := r.ClearLimitStop(session.ID, "u1"); err != nil {
		t.Fatal(err)
	}
	if resumes, _ := r.LimitResumes(); len(resumes) != 1 {
		t.Fatalf("clearing an older turn removed the current stop: %+v", resumes)
	}
	if err := r.ClearLimitStop(session.ID, "u2"); err != nil {
		t.Fatal(err)
	}
	if resumes, _ := r.LimitResumes(); len(resumes) != 0 {
		t.Fatalf("resumes=%+v", resumes)
	}
}

func TestAReleasedStopIsNotReleasedAgain(t *testing.T) {
	r := openTestRegistry(t)
	session := surface.Session{ID: "limited", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	if err := r.RecordLimitStop(session, "/roots/work", surface.LimitStop{TurnID: "u1", RefusedAt: time.Unix(1000, 0), ResetsAt: time.Unix(5000, 0)}); err != nil {
		t.Fatal(err)
	}
	if released, err := r.ReleaseLimitStop(session.ID, "u1", "", "", time.Unix(5000, 0)); err != nil || !released {
		t.Fatalf("released=%v err=%v", released, err)
	}
	if released, err := r.ReleaseLimitStop(session.ID, "u1", "notice", "k", time.Unix(6000, 0)); err != nil || released {
		t.Fatalf("a released stop was released again: released=%v err=%v", released, err)
	}
	if count := r.QueueCount(session.ID); count != 0 {
		t.Fatalf("a refused release queued its notice: %d", count)
	}
}

func TestAStopThatNamedNoResetHoldsNothing(t *testing.T) {
	r := openTestRegistry(t)
	session := surface.Session{ID: "limited", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	if _, err := r.QueueMessageWithKey(session.ID, "next step", ""); err != nil {
		t.Fatal(err)
	}
	if err := r.RecordLimitStop(session, "/roots/work", surface.LimitStop{TurnID: "u1", RefusedAt: time.Unix(1000, 0)}); err != nil {
		t.Fatal(err)
	}
	if claimed, err := r.ClaimNextMessage(session.ID, time.Unix(2000, 0)); err != nil || claimed == nil {
		t.Fatalf("a stop with no reset held the queue: %+v err=%v", claimed, err)
	}
}

func TestEachStopKeepsTheResetItsOwnRefusalNamed(t *testing.T) {
	r := openTestRegistry(t)
	for _, id := range []string{"first", "second", "elsewhere"} {
		if err := r.RecordObservedSession(surface.Session{ID: id, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}); err != nil {
			t.Fatal(err)
		}
	}
	early, late := time.Unix(5000, 0), time.Unix(9000, 0)
	for _, row := range []struct{ id, account string }{{"first", "work"}, {"second", "work"}, {"elsewhere", "home"}} {
		if err := r.RecordLimitStop(surface.Session{ID: row.id}, row.account, surface.LimitStop{TurnID: "t", RefusedAt: time.Unix(1000, 0), ResetsAt: early}); err != nil {
			t.Fatal(err)
		}
	}
	if err := r.RecordLimitStop(surface.Session{ID: "first"}, "work", surface.LimitStop{TurnID: "t2", RefusedAt: time.Unix(6000, 0), ResetsAt: late}); err != nil {
		t.Fatal(err)
	}
	resumes, err := r.LimitResumes()
	if err != nil {
		t.Fatal(err)
	}
	for _, resume := range resumes {
		want := early
		if resume.SessionID == "first" {
			want = late
		}
		if !resume.ResetsAt.Equal(want) {
			t.Fatalf("%s resets at %s, want %s", resume.SessionID, resume.ResetsAt, want)
		}
	}
}

func TestReleasingAStopQueuesTheNoticeOnlyWhenNothingElseIs(t *testing.T) {
	r := openTestRegistry(t)
	for _, id := range []string{"idle", "busy"} {
		session := surface.Session{ID: id, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}
		if err := r.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
		if err := r.RecordLimitStop(session, "/roots/work", surface.LimitStop{TurnID: "u1", RefusedAt: time.Unix(1000, 0)}); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := r.QueueMessageWithKey("busy", "next step", ""); err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"idle", "busy"} {
		if released, err := r.ReleaseLimitStop(id, "u1", "notice", "limit-resume:"+id, time.Unix(2000, 0)); err != nil || !released {
			t.Fatalf("%s: released=%v err=%v", id, released, err)
		}
	}
	rows, err := r.ListQueue(false, nil)
	if err != nil {
		t.Fatal(err)
	}
	messages := map[string][]string{}
	for _, row := range rows {
		messages[row.SessionID] = append(messages[row.SessionID], row.Message)
	}
	if len(messages["idle"]) != 1 || messages["idle"][0] != "notice" || len(messages["busy"]) != 1 || messages["busy"][0] != "next step" {
		t.Fatalf("queued=%v", messages)
	}
	if resume, _, _ := r.LimitResumeFor("idle"); resume.Attempts != 0 || resume.State != LimitResumeReleased {
		t.Fatalf("resume=%+v", resume)
	}
}
