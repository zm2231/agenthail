package codexsurface

import "testing"

func TestAnAgenthailNoticeNeverAnswersWhatTheSessionAskedThePerson(t *testing.T) {
	for text, from := range map[string]bool{
		"[agenthail] Task 3 (@w) is done.":                                          true,
		"[intent ledger] You ended your turn with open work and no progress on it.": true,
		"[from @lead] Use notes-a.md.":                                              true,
		"Use notes-a.md, and the docs folder.":                                      false,
		"[intent ledger is what I meant] ship it":                                   false,
	} {
		if got := codexFromAnotherSender(text); got != from {
			t.Errorf("%q from another sender = %v, want %v", text, got, from)
		}
	}
}
