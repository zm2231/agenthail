package daemon

import (
	"os"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestMain(m *testing.M) {
	// A loaded runner can take longer than the product's wait to list a small
	// checkout; tests about the wait set it on their own listings.
	sessionFilesWait = time.Minute
	os.Exit(testkit.RunInOwnHome(func() int {
		return testkit.RunAwayFromLiveDashboard(m.Run, dashconfig.StandardListen, &dashconfig.DefaultListen)
	}))
}
