// Package buildtrack records each Rust compilation an agent's cargo runs, so
// the build output a newer compilation replaced can be found without guessing
// from file ages. Cargo runs the wrapper for every unit it compiles; the
// wrapper appends one line describing the unit and then becomes the compiler.
package buildtrack

import (
	"os"
	"path/filepath"
	"strings"

	"github.com/BurntSushi/toml"
)

// WrapperName is the wrapper link's file name; the agenthail binary acts as
// the wrapper when it runs under this name.
const WrapperName = "agenthail-rustc-wrapper"

const (
	wrapperVariable = "RUSTC_WRAPPER"
	nextVariable    = "AGENTHAIL_RUSTC_WRAPPER_NEXT"
)

func WrapperPath(home string) string {
	return filepath.Join(home, ".agenthail", "bin", WrapperName)
}

func RecordDir(home string) string {
	return filepath.Join(home, ".agenthail", "rust-builds")
}

func Install(home, executable string) error {
	link := WrapperPath(home)
	if current, err := os.Readlink(link); err == nil && current == executable {
		return nil
	}
	if err := os.MkdirAll(filepath.Dir(link), 0o755); err != nil {
		return err
	}
	staged := link + ".new"
	_ = os.Remove(staged)
	if err := os.Symlink(executable, staged); err != nil {
		return err
	}
	if err := os.Rename(staged, link); err != nil {
		_ = os.Remove(staged)
		return err
	}
	return nil
}

// Env sets RUSTC_WRAPPER in env to the wrapper once Install has made it. A
// wrapper env already names, or the user's cargo config names when env does
// not, still runs, as the wrapper's next one: setting RUSTC_WRAPPER would
// otherwise hide it, since cargo prefers the variable to its config.
func Env(env []string, home string) []string {
	wrapper := WrapperPath(home)
	if _, err := os.Stat(wrapper); err != nil {
		return env
	}
	out := make([]string, 0, len(env)+2)
	prior, set := "", false
	for _, entry := range env {
		name, value, _ := strings.Cut(entry, "=")
		switch name {
		case wrapperVariable:
			prior, set = value, true
		case nextVariable:
		default:
			out = append(out, entry)
		}
	}
	if set && prior == wrapper {
		return env
	}
	if !set {
		prior = configuredWrapper(env, home)
	}
	out = append(out, wrapperVariable+"="+wrapper)
	if prior != "" {
		out = append(out, nextVariable+"="+prior)
	}
	return out
}

// EnvArgs are env(1) arguments that apply Env's wrapper settings over
// whatever environment the command starts in, such as a tmux server's.
func EnvArgs(env []string, home string) []string {
	var wrapper, next string
	for _, entry := range Env(env, home) {
		name, _, _ := strings.Cut(entry, "=")
		switch name {
		case wrapperVariable:
			wrapper = entry
		case nextVariable:
			next = entry
		}
	}
	if wrapper == "" {
		return nil
	}
	args := []string{"-u", nextVariable, wrapper}
	if next != "" {
		args = append(args, next)
	}
	return args
}

// configuredWrapper reads build.rustc-wrapper from the cargo home's config,
// resolving a relative path the way cargo does: against the folder holding
// the config's .cargo folder. A project's own .cargo/config.toml is read by
// cargo only when it builds there, so it is not seen here.
func configuredWrapper(env []string, home string) string {
	cargoHome := filepath.Join(home, ".cargo")
	for _, entry := range env {
		if value, ok := strings.CutPrefix(entry, "CARGO_HOME="); ok && value != "" {
			cargoHome = value
		}
	}
	for _, name := range []string{"config", "config.toml"} {
		var config struct {
			Build struct {
				RustcWrapper string `toml:"rustc-wrapper"`
			} `toml:"build"`
		}
		if _, err := toml.DecodeFile(filepath.Join(cargoHome, name), &config); err != nil {
			continue
		}
		wrapper := config.Build.RustcWrapper
		if wrapper == "" {
			return ""
		}
		if strings.ContainsRune(wrapper, filepath.Separator) && !filepath.IsAbs(wrapper) {
			wrapper = filepath.Join(filepath.Dir(cargoHome), wrapper)
		}
		return wrapper
	}
	return ""
}
