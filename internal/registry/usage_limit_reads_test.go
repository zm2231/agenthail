package registry

import "testing"

func TestASessionMadeAgainUnderItsIdIsSearchedForLimitsAgain(t *testing.T) {
	r := openTestRegistry(t)
	insert := `INSERT INTO sessions(id,surface) VALUES('s','claude')`
	if _, err := r.db.Exec(insert); err != nil {
		t.Fatal(err)
	}
	read := UsageLimitRead{Transcript: "/t/s.jsonl", ModifiedNS: 1, Size: 2, Rules: 3}
	if err := r.SaveUsageLimitReads(map[string]UsageLimitRead{"s": read}); err != nil {
		t.Fatal(err)
	}
	if reads, err := r.UsageLimitReads(); err != nil || reads["s"] != read {
		t.Fatalf("reads=%v err=%v", reads, err)
	}
	for _, statement := range []string{`DELETE FROM sessions WHERE id='s'`, insert} {
		if _, err := r.db.Exec(statement); err != nil {
			t.Fatal(err)
		}
	}
	if reads, err := r.UsageLimitReads(); err != nil || len(reads) != 0 {
		t.Fatalf("reads=%v err=%v after the session was deleted", reads, err)
	}
}
