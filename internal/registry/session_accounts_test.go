package registry

import "testing"

func TestARootMoveKeepsOnlyAPinToTheProxyTheNewRootRunsThrough(t *testing.T) {
	for _, tc := range []struct {
		name, proxy string
		kept        bool
	}{
		{"same proxy", "shared", true},
		{"another proxy", "other", false},
		{"no proxy", "", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			r := moveRegistry(t)
			pin := AccountPin{Provider: "claude", Proxy: "shared", Account: "claude-dev.json", Prefix: "dev"}
			if err := r.SetSessionAccount(moveConversation, &pin); err != nil {
				t.Fatal(err)
			}
			self := "h00000000self"
			if err := r.BeginMoveOut("move-1", moveConversation, self, []byte(`{"root":"work"}`), MoveCarry{}, self); err != nil {
				t.Fatal(err)
			}
			dropped, err := r.CompleteRootMove("move-1", moveConversation, "work", "", tc.proxy, MovePreparing)
			if err != nil {
				t.Fatal(err)
			}
			move, err := r.SessionMove("move-1")
			if err != nil || move.State != MoveDone {
				t.Fatalf("move=%+v err=%v", move, err)
			}
			left, err := r.SessionAccount(moveConversation)
			if err != nil {
				t.Fatal(err)
			}
			if tc.kept && (left == nil || *left != pin || dropped != nil) {
				t.Fatalf("pin=%+v dropped=%+v, want the pin kept", left, dropped)
			}
			if !tc.kept && (left != nil || dropped == nil || *dropped != pin) {
				t.Fatalf("pin=%+v dropped=%+v, want the pin dropped with the move done", left, dropped)
			}
		})
	}
}
