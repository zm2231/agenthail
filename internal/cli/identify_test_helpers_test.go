package cli

import (
	"context"
	"testing"
)

func nameSession(t *testing.T, app *App, target, name string) {
	t.Helper()
	sess, _, remote, err := app.resolveAnyTarget(context.Background(), target)
	if err != nil {
		t.Fatal(err)
	}
	if remote != nil {
		t.Fatalf("%s is a paired host's session", target)
	}
	if err := app.registry().SetAlias(name, sess.ID); err != nil {
		t.Fatal(err)
	}
}
