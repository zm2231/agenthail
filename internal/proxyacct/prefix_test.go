package proxyacct

import "testing"

func TestANewPrefixIsAModelSafeNameUniqueOnItsProxy(t *testing.T) {
	for _, c := range []struct {
		label string
		taken []string
		want  string
	}{
		{"Story.Board@example.com", nil, "story-board"},
		{"storyboard@example.com", []string{"storyboard", "Storyboard-2"}, "storyboard-3"},
		{"team", nil, "team"},
		{"@example.com", nil, "account"},
		{"__x__@y", nil, "x"},
	} {
		if got := NewPrefix(c.label, c.taken); got != c.want {
			t.Errorf("NewPrefix(%q, %q)=%q, want %q", c.label, c.taken, got, c.want)
		}
	}
}
