package voice

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func said(sequence int64, text string) Event {
	return Event{Sequence: sequence, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": text}}
}

func TestALongCallKeepsItsFirstLineAndPagesFromAnySequence(t *testing.T) {
	f, _ := fixture(t)
	connectFixture(t, f)
	var lines []Event
	for i := int64(1); i <= 600; i++ {
		lines = append(lines, said(i, fmt.Sprintf("line %d", i)))
	}
	f.observe(lines...)
	all := f.events()
	var kept []string
	for _, e := range all {
		if e.Method == "thread/realtime/transcript/done" {
			kept = append(kept, e.Params["text"].(string))
		}
	}
	if len(kept) != 600 || kept[0] != "line 1" || kept[599] != "line 600" {
		t.Fatalf("the call kept %d lines, first %q", len(kept), kept[:min(1, len(kept))])
	}
	v := f.View()
	page, err := f.service.Log("call-a", v.LogSeq-3, 2)
	if err != nil || len(page.Entries) != 2 || page.Entries[0].Seq != v.LogSeq-2 || page.Last != v.LogSeq || page.Ended || page.Truncated {
		t.Fatalf("a page after %d: %+v err=%v", v.LogSeq-3, page, err)
	}
	if page, _ := f.service.Log("call-a", 0, 10_000); len(page.Entries) != callLogPageMost {
		t.Fatalf("a page held %d entries, more than %d", len(page.Entries), callLogPageMost)
	}
	hangUp(t, f)
	if page, err := f.service.Log("call-a", 0, 1); err != nil || !page.Ended || page.Entries[0].Seq != 1 {
		t.Fatalf("an ended call could not be read from its start: %+v err=%v", page, err)
	}
}

func TestACallLogIsReadableOnlyByTheDaemonsUser(t *testing.T) {
	f, _ := fixture(t)
	connectFixture(t, f)
	f.observe(said(1, "My password is in the notes"))
	f.events()
	dir := filepath.Join(filepath.Dir(f.path), "calls")
	if info, err := os.Stat(dir); err != nil || info.Mode().Perm() != 0o700 {
		t.Fatalf("calls dir: %v %v", info.Mode(), err)
	}
	if info, err := os.Stat(filepath.Join(dir, "call-a.jsonl")); err != nil || info.Mode().Perm() != 0o600 {
		t.Fatalf("call log: %v %v", info.Mode(), err)
	}
}

func TestAFullCallLogSaysSoAndTheCallGoesOn(t *testing.T) {
	f, _ := fixture(t)
	connectFixture(t, f)
	words := strings.Repeat("word ", 3000)
	for i := int64(1); i <= int64(callLogCap/len(words)+10); i++ {
		f.observe(said(i, words))
	}
	v := f.View()
	if v.Phase != "connected" {
		t.Fatalf("a full log ended the call: %+v", v)
	}
	page, err := f.service.Log("call-a", v.LogSeq-1, 0)
	if err != nil || !page.Truncated || len(page.Entries) != 1 || page.Entries[0].Event.Method != callLogTruncate {
		t.Fatalf("the full log did not end with its marker: %+v err=%v", page, err)
	}
	if info, err := os.Stat(filepath.Join(filepath.Dir(f.path), "calls", "call-a.jsonl")); err != nil || info.Size() > callLogCap {
		t.Fatalf("the log grew past its cap: %v %v", info.Size(), err)
	}
	f.observe(said(100_000, "after the cap"))
	if f.View().LogSeq != v.LogSeq {
		t.Fatal("a full log kept growing")
	}
}

func writeOldCall(t *testing.T, dir, attemptID, sessionID string, startedAt time.Time) string {
	t.Helper()
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	header, _ := json.Marshal(callLogHeader{AttemptID: attemptID, SessionID: sessionID, StartedAt: startedAt})
	path := filepath.Join(dir, attemptID+".jsonl")
	if err := os.WriteFile(path, append(header, '\n'), 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

// waitForLogWrites returns once the log writes queued so far have run. A new
// conversation queues the removal of every old log.
func waitForLogWrites(f *voiceFixture) {
	written := make(chan struct{})
	f.service.mu.Lock()
	f.service.logWrites.add(func() { close(written) })
	f.service.mu.Unlock()
	<-written
}

func TestACallStartKeepsOnlyRecentCallsOfThisConversation(t *testing.T) {
	f, _ := fixture(t)
	apply(t, f, Action{Action: "prepare"})
	waitForLogWrites(f)
	dir := filepath.Join(filepath.Dir(f.path), "calls")
	now := f.now
	for i := range 25 {
		writeOldCall(t, dir, fmt.Sprintf("old-%02d", i), "operator", now.Add(-time.Duration(25-i)*time.Hour))
	}
	stale := writeOldCall(t, dir, "stale", "operator", now.Add(-15*24*time.Hour))
	other := writeOldCall(t, dir, "other", "another-conversation", now.Add(-time.Hour))
	torn := filepath.Join(dir, "torn.jsonl")
	if err := os.WriteFile(torn, []byte("{not json"), 0o600); err != nil {
		t.Fatal(err)
	}
	connectFixture(t, f)
	f.events()
	calls, err := f.service.Calls()
	if err != nil || len(calls) != callLogsKept || calls[0].AttemptID != "call-a" || calls[0].Ended || calls[1].AttemptID != "old-24" || !calls[1].Ended || calls[len(calls)-1].AttemptID != "old-06" {
		t.Fatalf("calls=%+v err=%v", calls, err)
	}
	for _, gone := range []string{stale, other, torn, filepath.Join(dir, "old-05.jsonl")} {
		if _, err := os.Stat(gone); !os.IsNotExist(err) {
			t.Fatalf("%s was kept", filepath.Base(gone))
		}
	}
	if _, err := f.service.Log("other", 0, 0); err == nil {
		t.Fatal("another conversation's call could be read")
	}
}

func TestANewConversationDropsTheLastOnesCalls(t *testing.T) {
	f, _ := fixture(t)
	connectFixture(t, f)
	f.observe(said(1, "Remember this"))
	f.events()
	hangUp(t, f)
	apply(t, f, Action{Action: "new"})
	calls, err := f.service.Calls()
	if err != nil || len(calls) != 0 {
		t.Fatalf("the new conversation lists %+v err=%v", calls, err)
	}
	f.service.Close()
	if _, err := os.Stat(filepath.Join(filepath.Dir(f.path), "calls", "call-a.jsonl")); !os.IsNotExist(err) {
		t.Fatalf("the last conversation's call log was kept: %v", err)
	}
}

func TestACallTheDaemonRestartsDuringKeepsLoggingAfterItsLastWholeLine(t *testing.T) {
	f, p := fixture(t)
	connectFixture(t, f)
	f.observe(said(1, "Before the restart"))
	before := f.events()
	f.service.Close()
	path := filepath.Join(filepath.Dir(f.path), "calls", "call-a.jsonl")
	torn, err := os.OpenFile(path, os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		t.Fatal(err)
	}
	_, _ = torn.WriteString(`{"seq":99,"event":{"meth`)
	_ = torn.Close()

	restarted := newService(f.path, p, nil, nil, nil, nil, nil, systemClock)
	t.Cleanup(restarted.Close)
	restarted.mu.Lock()
	restarted.applyBatch(Batch{Cursor: restarted.cursor, Events: []Event{said(2, "After the restart")}})
	restarted.unlock()
	deadline := time.Now().Add(2 * time.Second)
	for {
		page, err := restarted.Log("call-a", 0, 0)
		if err != nil {
			t.Fatal(err)
		}
		if n := len(page.Entries); n == len(before)+1 {
			last := page.Entries[n-1]
			if last.Seq != page.Entries[n-2].Seq+1 || last.Event.Params["text"] != "After the restart" {
				t.Fatalf("the log did not continue after its last whole line: %+v", page.Entries[n-2:])
			}
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("after the restart the log holds %+v", page.Entries)
		}
		time.Sleep(5 * time.Millisecond)
	}
}
