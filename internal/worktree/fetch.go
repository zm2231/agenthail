package worktree

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"
)

// fetchTimeout leaves the rest of the create's deadline to the add itself.
var fetchTimeout = 25 * time.Second

// fetchBase brings a base naming a remote's branch, such as origin/main, up
// to the remote's tip. A base that names no configured remote is left as it
// is: a local branch, a tag or a commit.
func fetchBase(ctx context.Context, cwd, base string) error {
	remotes, err := git(ctx, cwd, "remote")
	if err != nil {
		return fmt.Errorf("list the remotes for the project's default base %s: %w", base, err)
	}
	remote := ""
	for _, name := range strings.Fields(remotes) {
		if strings.HasPrefix(base, name+"/") && len(name) > len(remote) {
			remote = name
		}
	}
	if remote == "" {
		return nil
	}
	branch := strings.TrimPrefix(base, remote+"/")
	fetchCtx, cancel := context.WithTimeout(ctx, fetchTimeout)
	defer cancel()
	_, err = git(fetchCtx, cwd, "fetch", "--quiet", "--no-tags", "--no-write-fetch-head", remote, "+refs/heads/"+branch+":refs/remotes/"+remote+"/"+branch)
	if err == nil {
		return nil
	}
	if ctx.Err() == nil && errors.Is(fetchCtx.Err(), context.DeadlineExceeded) {
		err = fmt.Errorf("no answer in %s", fetchTimeout)
	} else {
		var failed *gitError
		if errors.As(err, &failed) && failed.stderr != "" {
			err = errors.New(strings.Join(strings.Fields(failed.stderr), " "))
		}
	}
	return fmt.Errorf("fetch %s %s for the project's default base %s failed: %v; pass base to start elsewhere", remote, branch, base, err)
}
