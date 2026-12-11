package proxyacct

import (
	"strconv"
	"strings"
)

func NewPrefix(label string, taken []string) string {
	local, _, _ := strings.Cut(strings.ToLower(label), "@")
	var b strings.Builder
	dash := false
	for _, r := range local {
		switch {
		case r >= 'a' && r <= 'z' || r >= '0' && r <= '9':
			b.WriteRune(r)
			dash = false
		case b.Len() > 0 && !dash:
			b.WriteByte('-')
			dash = true
		}
	}
	base := strings.TrimRight(b.String(), "-")
	if base == "" {
		base = "account"
	}
	used := map[string]bool{}
	for _, prefix := range taken {
		used[strings.ToLower(prefix)] = true
	}
	name := base
	for n := 2; used[name]; n++ {
		name = base + "-" + strconv.Itoa(n)
	}
	return name
}
