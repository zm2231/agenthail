package daemon

import (
	"context"
	"path/filepath"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/voice"
)

func TestVoiceNamesATargetByItsAliasAndOtherwiseByItsName(t *testing.T) {
	d, r, fake, from, to := daemonFixture(t)
	to.Name, from.Name = "agenthail-v2-d8", "release-notes"
	fake.sessions[to.ID], fake.sessions[from.ID] = to, from
	fake.sessions["operator"] = surface.Session{ID: "operator", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Voice operator", Transport: "desktop", Status: surface.StatusIdle}
	unnamed := to
	unnamed.ID, unnamed.Name = "unnamed", ""
	fake.sessions[unnamed.ID] = unnamed
	for _, session := range []string{to.ID, from.ID, unnamed.ID} {
		if err := r.RecordObservedSession(fake.sessions[session]); err != nil {
			t.Fatal(err)
		}
	}
	if err := r.SetAlias("v2-approver2", to.ID); err != nil {
		t.Fatal(err)
	}
	service := voice.NewWithTargetsAndOperatorSourceAndStream(filepath.Join(t.TempDir(), "voice", "operator.json"), &voiceCall{}, d.registerVoiceOperator, d.resolveVoiceTarget, d.dispatcher(), nil, daemonVoiceStreamProvider{daemon: d})
	t.Cleanup(service.Close)
	apply := func(action voice.Action) voice.State {
		t.Helper()
		state, err := service.Apply(context.Background(), "phone", action)
		if err != nil {
			t.Fatalf("%s: %v", action.Action, err)
		}
		return state
	}
	apply(voice.Action{Action: "prepare"})
	if got := apply(voice.Action{Action: "select", TargetID: "@v2-approver2"}).Message; got != "Selected @v2-approver2 for this voice call." {
		t.Fatalf("select by alias: %q", got)
	}
	apply(voice.Action{Action: "start", AttemptID: "call-a", SDP: "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"})
	deadline := time.Now().Add(5 * time.Second)
	for service.View("phone").SDP == "" {
		if time.Now().After(deadline) {
			t.Fatalf("call did not negotiate: %+v", service.View("phone"))
		}
		time.Sleep(20 * time.Millisecond)
	}
	apply(voice.Action{Action: "connected", AttemptID: "call-a"})
	if got := apply(voice.Action{Action: "transfer", AttemptID: "call-a", TargetID: from.ID}).Message; got != "Voice transferred to release-notes." {
		t.Fatalf("transfer to a session with no alias: %q", got)
	}
	if got := apply(voice.Action{Action: "transfer", AttemptID: "call-a", TargetID: unnamed.ID}).Message; got != "Voice transferred to unnamed." {
		t.Fatalf("transfer to a session with no alias or name: %q", got)
	}
	if got := apply(voice.Action{Action: "transfer", AttemptID: "call-a", TargetID: to.ID}).Message; got != "Voice transferred to @v2-approver2." {
		t.Fatalf("transfer by id to an aliased session: %q", got)
	}
}
