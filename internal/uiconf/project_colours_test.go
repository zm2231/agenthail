package uiconf

import (
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"testing"
)

func readRepoFile(t *testing.T, path string) string {
	t.Helper()
	source, err := os.ReadFile(filepath.Join("..", "..", path))
	if err != nil {
		t.Fatal(err)
	}
	return string(source)
}

func webTokens(t *testing.T) (dark, light map[string]string) {
	css := readRepoFile(t, "internal/daemon/dashboard/tokens.css")
	darkBlock, rest, _ := strings.Cut(css, `:root[data-theme="light"] {`)
	lightBlock, _, _ := strings.Cut(rest, "}")
	read := func(block string) map[string]string {
		values := map[string]string{}
		for _, m := range regexp.MustCompile(`--([\w-]+):\s*([^;]+);`).FindAllStringSubmatch(block, -1) {
			values[m[1]] = strings.TrimSpace(m[2])
		}
		return values
	}
	return read(darkBlock), read(lightBlock)
}

func TestProjectColoursReadOnTheirFill(t *testing.T) {
	if len(BuiltIn.Projects) != 6 {
		t.Fatalf("%d project colours, want 6", len(BuiltIn.Projects))
	}
	for _, colour := range BuiltIn.Projects {
		for _, shade := range []struct{ fill, ink string }{{colour.Fill.Light, colour.Ink.Light}, {colour.Fill.Dark, colour.Ink.Dark}} {
			if ratio := contrast(hexRGB(shade.fill), hexRGB(shade.ink)); ratio < IncreasedContrast {
				t.Errorf("%s: %s on %s reads at %.2f:1, want %.0f:1", colour.Name, shade.ink, shade.fill, ratio, IncreasedContrast)
			}
		}
	}
}

func TestDashboardProjectColoursMatchPaletteJSON(t *testing.T) {
	dark, light := webTokens(t)
	for i, colour := range BuiltIn.Projects {
		for part, pair := range map[string]Pair{"fill": colour.Fill, "ink": colour.Ink} {
			name := "project-" + strconv.Itoa(i) + "-" + part
			if dark[name] != pair.Dark || light[name] != pair.Light {
				t.Errorf("tokens.css --%s is %s / %s, palette.json %s is %s / %s", name, dark[name], light[name], colour.Name, pair.Dark, pair.Light)
			}
		}
	}
}
