package main

import (
	"os"
	"runtime"
	"slices"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/testkit"
)

func TestMain(m *testing.M) {
	os.Exit(testkit.RunInOwnHome(m.Run))
}

func TestItListsEveryPackageWithAMacOSFileOrARuntimeGOOSRead(t *testing.T) {
	fixtures := []string{"plain", "suffix", "tagged", "testonly", "goos", "aliased", "shadowed", "darwinonly"}
	var patterns []string
	for _, name := range fixtures {
		patterns = append(patterns, "./testdata/"+name)
	}
	found, err := darwinPackages(patterns)
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, pkg := range found {
		got = append(got, pkg.ImportPath)
	}
	const prefix = "github.com/zm2231/agenthail/scripts/go-darwin-packages/testdata/"
	want := []string{prefix + "aliased", prefix + "darwinonly", prefix + "goos", prefix + "suffix", prefix + "tagged", prefix + "testonly"}
	if !slices.Equal(got, want) {
		t.Fatalf("packages = %v, want %v", got, want)
	}
}

func TestItFailsWhenAPackageDoesNotLoad(t *testing.T) {
	for _, name := range []string{"brokendep", "brokensyntax", "importsbroken"} {
		if found, err := darwinPackages([]string{"./testdata/plain", "./testdata/goos", "./testdata/" + name}); err == nil {
			t.Errorf("%s: listed %v, want an error", name, found)
		}
	}
}

func TestItRecordsOnlyTestsThatRunTheSameCodeOnMacOS(t *testing.T) {
	if runtime.GOOS != "linux" {
		t.Skip("the recorder reads which Linux-only files a test runs")
	}
	var out, log strings.Builder
	if err := sameTests("./testdata/systems", 2, &out, &log); err != nil {
		t.Fatalf("%v\n%s", err, log.String())
	}
	if want := "TestPlain\nTestReturnsBeforeAsking\n"; out.String() != want {
		t.Fatalf("recorded %q, want %q", out.String(), want)
	}
}
