package voice

import (
	"strings"
	"testing"
)

// A scripted call that starts with the orchestrator, moves to a session and
// comes back: everything the realtime model is told has it speak in the first
// person as whoever the person is talking to, and never about the plumbing.
func TestTheVoiceSpeaksAsWhoeverThePersonIsTalkingTo(t *testing.T) {
	target := sessionTarget()
	f := newFixture(t, fixtureOptions{target: target})
	apply(t, f, Action{Action: "prepare"})
	connectFixture(t, f)
	apply(t, f, Action{Action: "transfer", AttemptID: "call-a", TargetID: target.session.ID})
	apply(t, f, Action{Action: "transfer", AttemptID: "call-a", TargetID: ""})

	var told []string
	f.provider.mu.Lock()
	for i, method := range f.provider.requests {
		params := f.provider.params[i]
		switch {
		case method == "thread/realtime/start":
			for _, item := range params["initialItems"].([]map[string]any) {
				told = append(told, item["text"].(string))
			}
		case method == "thread/realtime/appendText" && params["role"] == "developer":
			told = append(told, params["text"].(string))
		}
	}
	f.provider.mu.Unlock()
	bound := StartParams("operator", "call", "offer", true, "")
	told = append(told, bound["prompt"].(string))
	type instruction struct{ when, text string }
	var script []instruction
	for i, when := range []string{"start, with the orchestrator", "moved to the session", "back with the orchestrator", "start, bound to a session"} {
		if i < len(told) {
			script = append(script, instruction{when, told[i]})
		}
	}
	if len(told) != 4 {
		t.Fatalf("the call was told %d things, want the orchestrator start, the move to the session, the return and the bound start: %q", len(told), told)
	}

	for _, said := range script {
		t.Logf("%s:\n%s\n", said.when, said.text)
		lower := strings.ToLower(said.text)
		if !strings.Contains(lower, "in the first person") || !strings.Contains(lower, "never say something was received") {
			t.Errorf("%s: the voice is not told to speak in the first person and never about receiving: %q", said.when, said.text)
		}
		for _, plumbing := range []string{"asking the orchestrator", "passed it on", "say only that you are asking", "handoff received"} {
			if strings.Contains(lower, plumbing) {
				t.Errorf("%s: the voice is still taught to say %q", said.when, plumbing)
			}
		}
		withSession := strings.Contains(said.text, "Speak as the session")
		if withSession && !strings.Contains(said.text, `"On it"`) {
			t.Errorf("%s: a session's voice has no first-person acknowledgement: %q", said.when, said.text)
		}
		if !withSession {
			for _, wait := range []string{`"Checking"`, `"One sec, looking"`, `"Let me find out"`} {
				if !strings.Contains(said.text, wait) {
					t.Errorf("%s: the orchestrator's voice is not given %s to say while it waits", said.when, wait)
				}
			}
			if !strings.Contains(said.text, "must be delegated. Never answer one yourself, from memory") || !strings.Contains(said.text, "never guess an id, name, status or result") {
				t.Errorf("%s: the orchestrator's voice may answer from memory or guess: %q", said.when, said.text)
			}
		}
	}
	if !strings.Contains(script[1].text, "Speak as the session") || strings.Contains(script[2].text, "Speak as the session") || !strings.Contains(script[3].text, "Speak as the session") {
		t.Fatalf("the voice is not told who it speaks as after each move: %+v", script)
	}
	if !strings.Contains(script[2].text, "never delegate the word deliver again") {
		t.Fatalf("a call back with the orchestrator still delivers: %q", script[2].text)
	}
}

func TestARequestTheSessionDidNotGetIsRefusedInTheSessionsOwnVoice(t *testing.T) {
	if BoundRefusalLine != "I didn't catch that as a request. Say it again, or press Send." {
		t.Fatalf("refusal line=%q", BoundRefusalLine)
	}
	lower := strings.ToLower(BoundRefusalLine)
	for _, someone := range []string{"session", "agent", "orchestrator", "operator", "handoff"} {
		if strings.Contains(lower, someone) {
			t.Fatalf("the refusal names %q, but the voice is the session: %q", someone, BoundRefusalLine)
		}
	}
	if !strings.Contains(operatorDeliver, `say only "`+BoundRefusalLine+`"`) {
		t.Fatalf("the operator is not told to say exactly the refusal line: %q", operatorDeliver)
	}
}
