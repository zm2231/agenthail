package cli

import (
	"fmt"
	"maps"
	"sort"
	"strings"
)

type flagKind int

const (
	boolFlag flagKind = iota
	repeatedBoolFlag
	valueFlag
	repeatedFlag
)

func (k flagKind) takesValue() bool { return k >= valueFlag }

func (k flagKind) repeats() bool { return k == repeatedBoolFlag || k == repeatedFlag }

// command is one command line the CLI accepts: the flags it takes, and the
// subcommands chosen by the word at position subAt after it (the first word
// unless a target comes before it). Flags belong to the command line they
// are written for; a subcommand does not take its parent's.
type command struct {
	flags        map[string]flagKind
	subs         map[string]*command
	subAt        int
	verbatim     bool
	dashedValues bool
	separator    string
	subtree      map[string]flagKind
}

type subcommands map[string]*command

// cmd declares a command from a flag list: --x is a switch, --x* a switch
// that may be given more than once, --x= takes a value, and --x=* takes a
// value and may be given more than once.
func cmd(flags string, subs ...subcommands) *command {
	c := &command{flags: map[string]flagKind{}}
	for _, field := range strings.Fields(flags) {
		switch {
		case strings.HasSuffix(field, "=*"):
			c.flags[strings.TrimSuffix(field, "=*")] = repeatedFlag
		case strings.HasSuffix(field, "="):
			c.flags[strings.TrimSuffix(field, "=")] = valueFlag
		case strings.HasSuffix(field, "*"):
			c.flags[strings.TrimSuffix(field, "*")] = repeatedBoolFlag
		default:
			c.flags[field] = boolFlag
		}
	}
	for _, group := range subs {
		if c.subs == nil {
			c.subs = subcommands{}
		}
		maps.Copy(c.subs, group)
	}
	c.subtree = maps.Clone(c.flags)
	for _, sub := range c.subs {
		for flag, kind := range sub.subtree {
			if have, ok := c.subtree[flag]; !ok || kind > have {
				c.subtree[flag] = kind
			}
		}
	}
	return c
}

var commandFlags = func() map[string]flagKind {
	all := map[string]flagKind{}
	for _, c := range commandTree {
		for flag, kind := range c.subtree {
			if have, ok := all[flag]; !ok || kind > have {
				all[flag] = kind
			}
		}
	}
	return all
}()

func flagsOf(values, bools map[string]bool) string {
	var fields []string
	for flag := range values {
		fields = append(fields, flag+"=")
	}
	for flag := range bools {
		fields = append(fields, flag)
	}
	return strings.Join(fields, " ")
}

func (c *command) takingDashedValues() *command {
	c.dashedValues = true
	for _, sub := range c.subs {
		sub.takingDashedValues()
	}
	return c
}

func verbatimCommand() *command {
	c := cmd("")
	c.verbatim = true
	return c
}

func (c *command) accepted() string {
	var flags []string
	for flag, kind := range c.flags {
		if kind.takesValue() {
			flag += " <value>"
		}
		flags = append(flags, flag)
	}
	if len(flags) == 0 {
		return "no flags"
	}
	sort.Strings(flags)
	return strings.Join(flags, ", ")
}

func resolveCommand(name string, args []string) (*command, []string, bool) {
	node, known := commandTree[name]
	if !known {
		return nil, nil, false
	}
	path := []string{name}
	words := 0
	for i := 0; i < len(args) && !node.verbatim; i++ {
		arg := args[i]
		if arg == "--" {
			break
		}
		if strings.HasPrefix(arg, "--") {
			if node.subtree[arg].takesValue() {
				i++
			}
			continue
		}
		if words > node.subAt {
			break
		}
		if words < node.subAt {
			words++
			continue
		}
		sub, ok := node.subs[arg]
		if !ok {
			break
		}
		node, path, words = sub, append(path, arg), 0
	}
	return node, path, true
}

func checkFlags(name string, args []string) error {
	node, path, known := resolveCommand(name, args)
	if !known || node.verbatim {
		return nil
	}
	seen := map[string]bool{}
	for i := 0; i < len(args); i++ {
		arg := args[i]
		if arg == "--" {
			break
		}
		if !strings.HasPrefix(arg, "--") {
			continue
		}
		kind, ok := node.flags[arg]
		if !ok {
			line := strings.Join(path, " ")
			return fmt.Errorf("unknown flag %s for %s; it takes %s ('agenthail %s --help' shows its usage)", arg, line, node.accepted(), line)
		}
		if arg == node.separator {
			clear(seen)
			continue
		}
		if seen[arg] && !kind.repeats() {
			return fmt.Errorf("flag %s may only be specified once", arg)
		}
		seen[arg] = true
		if kind.takesValue() {
			if i+1 >= len(args) || !node.dashedValues && strings.HasPrefix(args[i+1], "--") {
				return fmt.Errorf("flag %s requires a value", arg)
			}
			i++
		}
	}
	return nil
}

func wantsHelp(name string, args []string) bool {
	node, _, known := resolveCommand(name, args)
	if !known || node.verbatim {
		return false
	}
	if _, own := node.flags["--help"]; own {
		return false
	}
	return len(args) > 0 && args[0] == "-h" || hasFlag(args, "--help")
}
