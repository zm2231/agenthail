package codexsurface

import (
	"os"
	"testing"

	"github.com/zm2231/agenthail/internal/testkit"
)

func TestMain(m *testing.M) {
	if runLeftoverHelper(os.Args[1:]) {
		return
	}
	os.Exit(testkit.RunInOwnHome(m.Run))
}
