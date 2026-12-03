package cli

import (
	"regexp"
	"slices"
	"strings"
	"testing"
)

func (a *App) runLedger(args []string) error {
	return a.Run(append([]string{"ledger"}, args...))
}

type commandLine struct {
	name string
	path []string
	node *command
}

func everyCommandLine() []commandLine {
	var lines []commandLine
	var walk func(name string, path []string, node *command)
	walk = func(name string, path []string, node *command) {
		lines = append(lines, commandLine{name: name, path: path, node: node})
		for word, sub := range node.subs {
			walk(name, append(slices.Clone(path), word), sub)
		}
	}
	for name, node := range commandTree {
		walk(name, nil, node)
	}
	return lines
}

func (l commandLine) args(extra ...string) []string {
	args := slices.Clone(l.path)
	if l.node != commandTree[l.name] && len(l.path) > 0 {
		parent := commandTree[l.name]
		for _, word := range l.path[:len(l.path)-1] {
			parent = parent.subs[word]
		}
		filler := make([]string, parent.subAt)
		for i := range filler {
			filler[i] = "target"
		}
		args = slices.Concat(l.path[:len(l.path)-1], filler, l.path[len(l.path)-1:])
	}
	return append(args, extra...)
}

func TestEveryCommandTakesItsOwnFlagsAndRefusesOthers(t *testing.T) {
	for _, line := range everyCommandLine() {
		if line.node.verbatim {
			continue
		}
		label := strings.Join(append([]string{line.name}, line.path...), " ")
		if node, path, _ := resolveCommand(line.name, line.args()); node != line.node {
			t.Errorf("%s resolves to %v", label, path)
			continue
		}
		for flag, kind := range line.node.flags {
			args := line.args(flag)
			if kind.takesValue() {
				args = append(args, "value")
			}
			if err := checkFlags(line.name, args); err != nil {
				t.Errorf("%s %s: %v", label, flag, err)
			}
			if kind.repeats() {
				again := args[len(line.args(flag))-1:]
				if err := checkFlags(line.name, append(args, again...)); err != nil {
					t.Errorf("%s %s twice: %v", label, flag, err)
				}
			}
			if kind.takesValue() {
				if err := checkFlags(line.name, line.args(flag)); err == nil || !strings.Contains(err.Error(), "requires a value") {
					t.Errorf("%s %s without a value: err=%v", label, flag, err)
				}
			}
		}
		for flag := range commandFlags {
			if _, takes := line.node.flags[flag]; takes {
				continue
			}
			args := line.args(flag)
			if commandFlags[flag].takesValue() {
				args = append(args, "value")
			}
			err := checkFlags(line.name, args)
			if err == nil || !strings.Contains(err.Error(), "unknown flag "+flag+" for "+label) {
				t.Errorf("%s accepts %s: err=%v", label, flag, err)
			}
		}
	}
}

func TestAFlagForASiblingIsRefusedBeforeTheLedgerIsWritten(t *testing.T) {
	app, calls := ledgerWriteFixture(t, nil)
	err := app.Run([]string{"ledger", "phases", "--label", "build=Make", "--dry-run"})
	if err == nil || !strings.Contains(err.Error(), "unknown flag --dry-run for ledger phases") {
		t.Fatalf("err=%v, want --dry-run refused by name", err)
	}
	if len(*calls) != 0 {
		t.Fatalf("a refused command reached the daemon: %v", *calls)
	}
}

func TestTheHelpShowsEveryCommandAndFlagAndNothingElse(t *testing.T) {
	shown, shared := map[string]map[string]bool{}, map[string]map[string]bool{}
	for _, entry := range helpEntries(usageHead + ledgerHelp + usageTail) {
		var paths []helpPath
		for _, line := range entry.commands {
			paths = append(paths, helpPaths(strings.Fields(line))...)
		}
		into := shown
		if strings.Contains(entry.synopsis, "<command>") {
			into = shared
		}
		for _, path := range paths {
			if label := path.label(); into[label] == nil {
				into[label] = map[string]bool{}
			}
		}
		for _, flag := range helpFlag.FindAllString(entry.synopsis, -1) {
			taken := false
			for _, path := range paths {
				if _, ok := path.node.flags[flag]; ok {
					into[path.label()][flag], taken = true, true
				}
			}
			if !taken && len(paths) > 0 {
				t.Errorf("help shows %s, which no command in %q takes", flag, entry.synopsis)
			}
		}
	}
	for _, line := range everyCommandLine() {
		words := append([]string{line.name}, line.path...)
		if helpHidden(words) || len(line.node.subs) > 0 && !takesOwnFlags(line.node) {
			continue
		}
		label := strings.Join(helpCanonical(words), " ")
		flags, ok := shown[label]
		if !ok {
			t.Errorf("help does not show %s", label)
			continue
		}
		for flag := range line.node.flags {
			if flag != "--help" && !flags[flag] && !shared[label][flag] {
				t.Errorf("help for %s does not show %s", label, flag)
			}
		}
	}
}

func takesOwnFlags(node *command) bool {
	for flag := range node.flags {
		if flag != "--help" {
			return true
		}
	}
	return false
}

var helpFlag = regexp.MustCompile(`--[a-z][a-z0-9-]*`)

type helpEntry struct {
	commands []string
	synopsis string
}

const helpAboutIndent = 30

// helpEntries reads the help as entries: a line indented two spaces names
// commands, several joined by " | <command>", and its synopsis runs to the
// first two spaces; lines under it indented less than the descriptions
// continue that synopsis.
func helpEntries(text string) []helpEntry {
	var entries []helpEntry
	open := false
	for _, line := range strings.Split(text, "\n") {
		trimmed := strings.TrimSpace(line)
		indent := len(line) - len(strings.TrimLeft(line, " "))
		synopsis, _, _ := strings.Cut(trimmed, "  ")
		switch {
		case indent == 2:
			root, _, _ := strings.Cut(synopsis, " ")
			commands := strings.Split(synopsis, " | "+root+" ")
			for i := 1; i < len(commands); i++ {
				commands[i] = root + " " + commands[i]
			}
			entries, open = append(entries, helpEntry{commands: commands, synopsis: synopsis}), trimmed == synopsis
		case open && indent > 2 && indent < helpAboutIndent && trimmed != "":
			entries[len(entries)-1].synopsis += " " + synopsis
			open = trimmed == synopsis
		default:
			open = false
		}
	}
	return entries
}

type helpPath struct {
	words []string
	node  *command
}

func (p helpPath) label() string { return strings.Join(helpCanonical(p.words), " ") }

// helpPaths resolves the command lines a synopsis names: <a|b> and a|b name
// each subcommand they list, [a] names the command with and without it, and
// <command> names every subcommand, and a placeholder stands for the target a
// command takes before its subcommand.
func helpPaths(fields []string) []helpPath {
	root, known := commandTree[fields[0]]
	if !known || root.verbatim {
		return nil
	}
	paths := []helpPath{{words: fields[:1], node: root}}
	skip := root.subAt
	for _, word := range fields[1:] {
		if strings.HasPrefix(strings.TrimLeft(word, "[("), "-") {
			continue
		}
		if skip > 0 {
			skip--
			continue
		}
		var next []helpPath
		optional := strings.HasPrefix(word, "[")
		if optional {
			next = append(next, paths...)
		}
		for _, path := range paths {
			if word == "<command>" {
				for name, sub := range path.node.subs {
					next = append(next, helpPath{words: append(slices.Clone(path.words), name), node: sub})
				}
				continue
			}
			for _, alternative := range strings.Split(strings.Trim(word, "<>[]"), "|") {
				if sub, ok := path.node.subs[alternative]; ok {
					next = append(next, helpPath{words: append(slices.Clone(path.words), alternative), node: sub})
				}
			}
		}
		if len(next) == 0 || optional && len(next) == len(paths) {
			break
		}
		paths, skip = next, 0
		for _, path := range paths {
			skip = max(skip, path.node.subAt)
		}
	}
	return paths
}

var helpAliases = map[string]string{"ls": "list", "projects": "project", "identities": "identity", "tail": "last", "upgrade": "update",
	"queue cancel": "queue rm", "relay delete": "relay remove", "channel broadcast": "channel send",
	"ledger create": "ledger add", "ledger new": "ledger add", "ledger update": "ledger edit", "ledger claim": "ledger start", "ledger submit": "ledger review"}

// helpCanonical names a command line as the help shows it: ledger work
// <command> as ledger <command>, and an alias as the command it stands for.
func helpCanonical(words []string) []string {
	out := slices.Clone(words)
	if len(out) > 2 && out[0] == "ledger" && out[1] == "work" {
		if _, ok := ledgerCommand.subs[out[2]]; ok {
			out = slices.Delete(out, 1, 2)
		}
	}
	var node *command
	for i := range out {
		if alias, ok := helpAliases[strings.Join(out[:i+1], " ")]; ok {
			out = slices.Concat(strings.Fields(alias), out[i+1:])
		} else if long := map[string]string{"ls": "list", "rm": "remove"}[out[i]]; i > 0 && long != "" && node.subs[long] != nil {
			out[i] = long
		}
		if i == 0 {
			node = commandTree[out[0]]
		} else if node != nil {
			node = node.subs[out[i]]
		}
	}
	return out
}

func helpHidden(words []string) bool {
	switch words[0] {
	case "hook", "daemon-run", "launcher-exec", "help", "-h", "--help", "--version", "codex":
		return true
	}
	return false
}
