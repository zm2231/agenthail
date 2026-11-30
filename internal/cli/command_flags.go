package cli

import "strings"

func hasFlag(args []string, flag string) bool {
	for _, a := range args {
		if a == "--" {
			return false
		}
		if a == flag {
			return true
		}
	}
	return false
}

func flagVal(args []string, flag string) string {
	for i, a := range args {
		if a == "--" {
			return ""
		}
		if a == flag && i+1 < len(args) {
			return args[i+1]
		}
	}
	return ""
}

func flagVals(args []string, flag string) []string {
	var values []string
	for i := 0; i < len(args); i++ {
		if args[i] == "--" {
			break
		}
		if args[i] == flag && i+1 < len(args) {
			values = append(values, args[i+1])
			i++
		}
	}
	return values
}

func stripFlags(args []string) []string {
	var out []string
	positionalOnly := false
	for i := 0; i < len(args); i++ {
		a := args[i]
		if a == "--" {
			positionalOnly = true
			continue
		}
		if positionalOnly {
			out = append(out, a)
			continue
		}
		if strings.HasPrefix(a, "--") {
			if commandFlags[a].takesValue() && i+1 < len(args) {
				i++
			}
			continue
		}
		out = append(out, a)
	}
	return out
}
