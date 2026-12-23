package main

import (
	"bufio"
	"errors"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
)

// incidental names functions that look at the system on most tests' way to
// something else. Their own packages' tests, which run on macOS, cover both
// systems, so reaching one doesn't keep a test there.
var incidental = map[string]string{
	"internal/surface.newTMUX":       "hands the system's name to the launcher",
	"internal/signin.DefaultBrowser": "names the default browser for the background sign-in check",
	"internal/signin.DefaultProfile": "names the default browser for the background sign-in check",
	"internal/tailscale.Executable":  "adds the macOS app to the places tailscale may be",
}

type region struct{ first, last int }

type regions map[string][]region

func (r regions) hit(file string, first, last int) bool {
	return slices.ContainsFunc(r[file], func(at region) bool { return first <= at.last && last >= at.first })
}

func sameTests(pkg string, parallel int, out, log io.Writer) error {
	if runtime.GOOS != "linux" {
		return errors.New("-same reads which Linux-only files a test runs, so it needs Linux")
	}
	deps, err := moduleDeps(pkg)
	if err != nil {
		return err
	}
	differs, own, err := systemCode(deps, pkg)
	if err != nil {
		return err
	}
	work, err := os.MkdirTemp("", "go-darwin-packages")
	if err != nil {
		return err
	}
	defer os.RemoveAll(work)
	bin := filepath.Join(work, "test")
	build := exec.Command("go", "test", "-c", "-o", bin, "-covermode=set", "-coverpkg="+strings.Join(deps, ","), pkg)
	build.Stderr = log
	if err := build.Run(); err != nil {
		return fmt.Errorf("build %s: %w", pkg, err)
	}
	list := exec.Command(bin, "-test.list", ".*")
	list.Dir = own.dir
	listed, err := list.Output()
	if err != nil {
		return fmt.Errorf("list the tests of %s: %w", pkg, err)
	}
	var names []string
	for _, name := range strings.Fields(string(listed)) {
		if !own.tests[name] {
			names = append(names, name)
		}
	}
	slices.Sort(names)
	same := make([]bool, len(names))
	var group sync.WaitGroup
	next := make(chan int)
	for worker := range parallel {
		group.Go(func() {
			profile := filepath.Join(work, "cover-"+strconv.Itoa(worker))
			for i := range next {
				run := exec.Command(bin, "-test.run", "^"+names[i]+"$", "-test.count=1", "-test.coverprofile="+profile)
				run.Dir = own.dir
				if err := run.Run(); err != nil {
					fmt.Fprintf(log, "%s: %v alone, so it stays on macOS\n", names[i], err)
					continue
				}
				reached, err := reaches(profile, differs)
				if err != nil {
					fmt.Fprintf(log, "%s: %v, so it stays on macOS\n", names[i], err)
					continue
				}
				same[i] = !reached
			}
		})
	}
	for i := range names {
		next <- i
	}
	close(next)
	group.Wait()
	for i, name := range names {
		if same[i] {
			fmt.Fprintln(out, name)
		}
	}
	return nil
}

func moduleDeps(pkg string) ([]string, error) {
	out, err := exec.Command("go", "list", "-deps", "-f", "{{with .Module}}{{if .Main}}{{$.ImportPath}}{{end}}{{end}}", pkg).Output()
	if err != nil {
		return nil, fmt.Errorf("go list -deps %s: %w", pkg, err)
	}
	return strings.Fields(string(out)), nil
}

type ownTests struct {
	dir   string
	tests map[string]bool
}

func systemCode(deps []string, pkg string) (regions, ownTests, error) {
	own := ownTests{tests: map[string]bool{}}
	linux, err := listPackages("linux", deps)
	if err != nil {
		return nil, own, err
	}
	darwin, err := listPackages("darwin", deps)
	if err != nil {
		return nil, own, err
	}
	target, err := listPackages("linux", []string{pkg})
	if err != nil {
		return nil, own, err
	}
	found := regions{}
	for _, dep := range deps {
		sources := slices.Concat(linux[dep].GoFiles, linux[dep].CgoFiles)
		only := difference(sources, slices.Concat(darwin[dep].GoFiles, darwin[dep].CgoFiles))
		read, err := systemReads(linux[dep].Dir, sources, dep)
		if err != nil {
			return nil, own, err
		}
		for file, at := range read {
			found[dep+"/"+file] = at
		}
		for _, file := range only {
			found[dep+"/"+file] = []region{{0, 1 << 30}}
		}
	}
	for _, listed := range target {
		own.dir = listed.Dir
		tests := slices.Concat(listed.TestGoFiles, listed.XTestGoFiles)
		readers, err := goosReaders(listed.Dir, tests)
		if err != nil {
			return nil, own, err
		}
		for _, file := range readers {
			parsed, err := parser.ParseFile(token.NewFileSet(), filepath.Join(listed.Dir, file), nil, parser.SkipObjectResolution)
			if err != nil {
				return nil, own, err
			}
			for _, decl := range parsed.Decls {
				if fn, ok := decl.(*ast.FuncDecl); ok && fn.Recv == nil {
					own.tests[fn.Name.Name] = true
				}
			}
		}
	}
	return found, own, nil
}

func systemReads(dir string, files []string, pkg string) (map[string][]region, error) {
	fset := token.NewFileSet()
	parsed := map[string]*ast.File{}
	names := map[string]bool{"goos": true, "GOOS": true}
	for _, file := range files {
		source, err := parser.ParseFile(fset, filepath.Join(dir, file), nil, parser.SkipObjectResolution)
		if err != nil {
			return nil, err
		}
		parsed[file] = source
		for _, decl := range source.Decls {
			vars, ok := decl.(*ast.GenDecl)
			if !ok || vars.Tok != token.VAR {
				continue
			}
			for _, spec := range vars.Specs {
				value := spec.(*ast.ValueSpec)
				for i, name := range value.Names {
					if i < len(value.Values) && firstRead(value.Values[i], map[string]bool{"GOOS": true}).IsValid() {
						names[name.Name] = true
					}
				}
			}
		}
	}
	found := map[string][]region{}
	for file, source := range parsed {
		for _, decl := range source.Decls {
			fn, ok := decl.(*ast.FuncDecl)
			if !ok || fn.Body == nil {
				continue
			}
			short := pkg[strings.Index(pkg, "/internal/")+1:] + "." + fn.Name.Name
			if _, skip := incidental[short]; skip {
				continue
			}
			if at := firstRead(fn.Body, names); at.IsValid() {
				found[file] = append(found[file], region{fset.Position(at).Line, fset.Position(fn.End()).Line})
			}
		}
	}
	return found, nil
}

func firstRead(in ast.Node, names map[string]bool) token.Pos {
	at := token.NoPos
	ast.Inspect(in, func(node ast.Node) bool {
		if id, ok := node.(*ast.Ident); ok && !at.IsValid() && names[id.Name] {
			at = id.Pos()
		}
		return !at.IsValid()
	})
	return at
}

func reaches(profile string, differs regions) (bool, error) {
	file, err := os.Open(profile)
	if err != nil {
		return false, err
	}
	defer file.Close()
	scanner := bufio.NewScanner(file)
	for scanner.Scan() {
		if strings.HasPrefix(scanner.Text(), "mode:") {
			continue
		}
		name, rest, ok := strings.Cut(scanner.Text(), ":")
		var first, firstColumn, last, lastColumn, statements, count int
		if _, err := fmt.Sscanf(rest, "%d.%d,%d.%d %d %d", &first, &firstColumn, &last, &lastColumn, &statements, &count); !ok || err != nil {
			return false, fmt.Errorf("unreadable coverage line %q", scanner.Text())
		}
		if count > 0 && differs.hit(name, first, last) {
			return true, nil
		}
	}
	return false, scanner.Err()
}
