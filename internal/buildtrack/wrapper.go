package buildtrack

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"time"
)

// Unit is one line of a record file: a unit cargo asked rustc to compile.
type Unit struct {
	At          int64    `json:"at"`
	Session     string   `json:"session,omitempty"`
	Surface     string   `json:"surface,omitempty"`
	Crate       string   `json:"crate"`
	CrateTypes  []string `json:"crateTypes,omitempty"`
	Test        bool     `json:"test,omitempty"`
	Features    []string `json:"features,omitempty"`
	Metadata    string   `json:"metadata,omitempty"`
	Hash        string   `json:"hash,omitempty"`
	OutDir      string   `json:"outDir"`
	Incremental string   `json:"incremental,omitempty"`
	Target      string   `json:"target,omitempty"`
	Source      string   `json:"source,omitempty"`
	Package     string   `json:"package,omitempty"`
	Version     string   `json:"version,omitempty"`
	ManifestDir string   `json:"manifestDir,omitempty"`
	Rustc       string   `json:"rustc"`
	Cwd         string   `json:"cwd,omitempty"`
	CargoPid    int      `json:"cargoPid,omitempty"`
}

var sessionVariables = []struct{ name, surface string }{
	{"AGENTHAIL_SESSION_ID", "agenthail"},
	{"CLAUDE_CODE_SESSION_ID", "claude"},
	{"CODEX_THREAD_ID", "codex"},
}

// RunWrapper is the wrapper's whole life: cargo calls it as
// `wrapper <rustc> <args...>`. It records the unit, then replaces itself with
// the next wrapper or the compiler, so cargo's jobserver descriptors, stdio
// and exit status pass through untouched. A record that cannot be written
// never stops the build.
func RunWrapper(home string, args []string) error {
	if len(args) == 0 {
		return errors.New("usage: " + WrapperName + " <rustc> [args...]")
	}
	if unit, ok := parseUnit(args[0], args[1:]); ok {
		unit.At = time.Now().UnixMilli()
		unit.Cwd, _ = os.Getwd()
		unit.CargoPid = os.Getppid()
		for _, variable := range sessionVariables {
			if value := os.Getenv(variable.name); value != "" {
				unit.Session, unit.Surface = value, variable.surface
				break
			}
		}
		unit.Package, unit.Version, unit.ManifestDir = os.Getenv("CARGO_PKG_NAME"), os.Getenv("CARGO_PKG_VERSION"), os.Getenv("CARGO_MANIFEST_DIR")
		_ = appendUnit(RecordDir(home), unit)
	}
	argv := args
	if next := os.Getenv(nextVariable); next != "" && next != WrapperPath(home) {
		argv = append([]string{next}, args...)
	}
	path := argv[0]
	if !strings.ContainsRune(path, filepath.Separator) {
		found, err := exec.LookPath(path)
		if err != nil {
			return fmt.Errorf("%s: %w", WrapperName, err)
		}
		path = found
	}
	return syscall.Exec(path, argv, os.Environ())
}

func appendUnit(dir string, unit Unit) error {
	line, err := json.Marshal(unit)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return err
	}
	name := filepath.Join(dir, time.UnixMilli(unit.At).UTC().Format("2006-01-02")+".jsonl")
	file, err := os.OpenFile(name, os.O_WRONLY|os.O_APPEND|os.O_CREATE, 0o600)
	if err != nil {
		return err
	}
	_, err = file.Write(append(line, '\n'))
	if closeErr := file.Close(); err == nil {
		err = closeErr
	}
	return err
}

// parseUnit reads what identifies a compiled unit from rustc's arguments.
// Probes such as `rustc -vV` name no crate or output folder and are not units.
func parseUnit(rustc string, args []string) (Unit, bool) {
	unit := Unit{Rustc: rustc}
	value := func(i *int, flag string) (string, bool) {
		arg := args[*i]
		if v, ok := strings.CutPrefix(arg, flag+"="); ok {
			return v, true
		}
		if arg == flag && *i+1 < len(args) {
			*i++
			return args[*i], true
		}
		return "", false
	}
	for i := 0; i < len(args); i++ {
		arg := args[i]
		if v, ok := value(&i, "--crate-name"); ok {
			unit.Crate = v
		} else if v, ok := value(&i, "--crate-type"); ok {
			unit.CrateTypes = append(unit.CrateTypes, strings.Split(v, ",")...)
		} else if v, ok := value(&i, "--out-dir"); ok {
			unit.OutDir = v
		} else if v, ok := value(&i, "--target"); ok {
			unit.Target = v
		} else if v, ok := value(&i, "--cfg"); ok {
			if feature, ok := strings.CutPrefix(v, `feature="`); ok {
				unit.Features = append(unit.Features, strings.TrimSuffix(feature, `"`))
			}
		} else if v, ok := codegen(args, &i); ok {
			switch name, setting, _ := strings.Cut(v, "="); name {
			case "metadata":
				unit.Metadata = setting
			case "extra-filename":
				unit.Hash = strings.TrimPrefix(setting, "-")
			case "incremental":
				unit.Incremental = setting
			}
		} else if arg == "--test" {
			unit.Test = true
		} else if unit.Source == "" && !strings.HasPrefix(arg, "-") && strings.HasSuffix(arg, ".rs") {
			unit.Source = arg
		}
	}
	return unit, unit.Crate != "" && unit.OutDir != ""
}

func codegen(args []string, i *int) (string, bool) {
	arg := args[*i]
	if v, ok := strings.CutPrefix(arg, "-C"); ok && v != "" {
		return v, true
	}
	if v, ok := strings.CutPrefix(arg, "--codegen="); ok {
		return v, true
	}
	if (arg == "-C" || arg == "--codegen") && *i+1 < len(args) {
		*i++
		return args[*i], true
	}
	return "", false
}
