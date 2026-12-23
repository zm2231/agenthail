package systems

import (
	"runtime"
	"testing"
)

func TestInAFileThatReadsTheSystem(t *testing.T) { t.Log(Plain()) }

func TestSkipsOffMacOS(t *testing.T) {
	if runtime.GOOS != "darwin" {
		t.Skip("macOS only")
	}
}
