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
			if kind == repeatedFlag {
				if err := checkFlags(line.name, append(args, args[len(args)-2:]...)); err != nil {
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

func TestEveryFlagTheHelpShowsIsTaken(t *testing.T) {
	flag := regexp.MustCompile(`--[a-z][a-z0-9-]*`)
	check := func(line string) {
		fields := strings.Fields(line)
		if len(fields) == 0 {
			return
		}
		root, known := commandTree[fields[0]]
		if !known || root.verbatim {
			return
		}
		nodes, labels := []*command{root}, []string{fields[0]}
		for _, word := range fields[1:] {
			var next []*command
			var nextLabels []string
			for i, node := range nodes {
				for _, alternative := range strings.Split(strings.Trim(word, "<>[]"), "|") {
					if sub, ok := node.subs[alternative]; ok {
						next, nextLabels = append(next, sub), append(nextLabels, labels[i]+" "+alternative)
					}
				}
			}
			if len(next) == 0 {
				break
			}
			nodes, labels = next, nextLabels
		}
		for i, node := range nodes {
			for _, name := range flag.FindAllString(line, -1) {
				if _, ok := node.flags[name]; !ok {
					t.Errorf("help shows %s for %s, which does not take it: %q", name, labels[i], strings.TrimSpace(line))
				}
			}
		}
	}
	for _, line := range strings.Split(usageHead+ledgerHelp+usageTail, "\n") {
		if entry, ok := strings.CutPrefix(line, "  "); ok && entry != "" && entry[0] != ' ' {
			check(entry)
		}
	}
	for _, line := range strings.Split(threadUsage, "\n") {
		if _, rest, ok := strings.Cut(line, "agenthail "); ok {
			check(rest)
		}
	}
}
