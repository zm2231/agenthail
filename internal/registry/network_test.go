package registry

import (
	"testing"
	"time"
)

const (
	memberA = "h00000000000a"
	memberB = "h00000000000b"
	memberC = "h00000000000c"
)

func TestTwoCopiesOfTheNetworkAgreeWhateverOrderChangesArriveIn(t *testing.T) {
	joined := NetworkMember{Subject: memberC, Kind: NetworkHost, Name: "charlie", State: NetworkJoined, ChangedAt: 100, ChangedBy: memberA}
	removed := NetworkMember{Subject: memberC, Kind: NetworkHost, Name: "charlie", State: NetworkRemoved, ChangedAt: 200, ChangedBy: memberB}
	tie := NetworkMember{Subject: memberC, Kind: NetworkHost, Name: "charlie", State: NetworkJoined, ChangedAt: 200, ChangedBy: memberA}
	for _, order := range [][]NetworkMember{{joined, removed, tie}, {tie, removed, joined}, {removed, joined, tie}} {
		r := openTestRegistry(t)
		for _, member := range order {
			if _, err := r.MergeNetworkMembers([]NetworkMember{member}); err != nil {
				t.Fatal(err)
			}
		}
		held, found, err := r.NetworkMember(memberC)
		if err != nil || !found {
			t.Fatalf("found=%v err=%v", found, err)
		}
		if held != removed {
			t.Fatalf("held %+v after %v, want the later removal", held, order)
		}
	}
}

func TestAChangeMadeHereWinsOverACopyStampedAheadOfThisClock(t *testing.T) {
	r := openTestRegistry(t)
	ahead := NetworkMember{Subject: memberC, Kind: NetworkHost, State: NetworkRemoved, ChangedAt: time.Now().Add(time.Hour).UnixNano(), ChangedBy: memberB}
	if _, err := r.MergeNetworkMembers([]NetworkMember{ahead}); err != nil {
		t.Fatal(err)
	}
	member, err := r.MarkNetworkMember(memberC, NetworkHost, "charlie", NetworkJoined, memberA, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	if !member.Active() || member.ChangedAt <= ahead.ChangedAt {
		t.Fatalf("member=%+v, want a join stamped after %d", member, ahead.ChangedAt)
	}
}

func TestAMergeRefusesAnEntryThatIsNotAMember(t *testing.T) {
	r := openTestRegistry(t)
	for _, bad := range []NetworkMember{
		{Subject: "laptop", Kind: NetworkHost, State: NetworkJoined, ChangedAt: 1, ChangedBy: memberA},
		{Subject: "device:not-an-id", Kind: NetworkDevice, State: NetworkJoined, ChangedAt: 1, ChangedBy: memberA},
		{Subject: memberC, Kind: NetworkHost, State: "maybe", ChangedAt: 1, ChangedBy: memberA},
		{Subject: memberC, Kind: NetworkHost, State: NetworkJoined, ChangedAt: 0, ChangedBy: memberA},
		{Subject: memberC, Kind: NetworkHost, State: NetworkJoined, ChangedAt: 1, ChangedBy: "someone"},
	} {
		if _, err := r.MergeNetworkMembers([]NetworkMember{bad}); err == nil {
			t.Fatalf("merged %+v", bad)
		}
	}
	members, err := r.NetworkMembers()
	if err != nil || len(members) != 0 {
		t.Fatalf("members=%+v err=%v", members, err)
	}
}

func TestComputersPairedBeforeTheNetworkBecomeItsMembers(t *testing.T) {
	r := openTestRegistry(t)
	if _, err := r.AddHost(PairedHost{ID: memberB, Name: "bravo", Endpoint: "https://bravo.example.ts.net", Address: "100.64.0.2", Token: "ahd_token"}); err != nil {
		t.Fatal(err)
	}
	removed := NetworkMember{Subject: memberC, Kind: NetworkHost, State: NetworkRemoved, ChangedAt: 5, ChangedBy: memberB}
	if _, err := r.MergeNetworkMembers([]NetworkMember{removed}); err != nil {
		t.Fatal(err)
	}
	self, err := r.HostIdentity()
	if err != nil {
		t.Fatal(err)
	}
	if err := r.SeedNetwork(self, time.Now()); err != nil {
		t.Fatal(err)
	}
	if err := r.SeedNetwork(self, time.Now()); err != nil {
		t.Fatal(err)
	}
	for _, subject := range []string{self.ID, memberB} {
		member, found, err := r.NetworkMember(subject)
		if err != nil || !found || !member.Active() {
			t.Fatalf("%s: member=%+v found=%v err=%v", subject, member, found, err)
		}
	}
	if member, _, _ := r.NetworkMember(memberC); member != removed {
		t.Fatalf("seeding changed a removal: %+v", member)
	}
}
