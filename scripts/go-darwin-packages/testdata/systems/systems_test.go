package systems

import (
	"os"
	"testing"
)

func TestPlain(t *testing.T)               { t.Log(Plain()) }
func TestReturnsBeforeAsking(t *testing.T) { t.Log(Named(false)) }
func TestAsksTheSystem(t *testing.T)       { t.Log(Named(true)) }
func TestReadsAVariable(t *testing.T)      { t.Log(Desktop()) }
func TestRunsALinuxFile(t *testing.T)      { t.Log(Kernel()) }
func TestFailsAlone(t *testing.T) {
	if os.Getenv("AGENTHAIL_FIXTURE_PASSES") == "" {
		t.Fatal("fails when run by the recorder")
	}
}
