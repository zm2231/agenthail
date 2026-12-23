# Self-hosted CI runners

Pull requests from branches in this repository run `verify` and `ios` on self-hosted Mac runners labelled `agenthail`; pull requests from forks run them on GitHub-hosted runners. `package` runs on a GitHub-hosted `macos-26` runner. It builds the package and installs it system-wide with `sudo`, registers a LaunchAgent and launches the app, which a disposable hosted runner allows. It does not compete with `verify` for the self-hosted runners' CPU. `ios-release` always runs on a GitHub-hosted runner: for a branch in this repository it signs, archives and exports the iPhone app and its notification service with the release credentials, without uploading, and that makes a temporary signing keychain the runner's default.

A push to `main` first looks for a pull request run that already passed on exactly its tree (see [Tested trees](#tested-trees)). When there is one, it runs none of the Go or app jobs again. Otherwise it runs every Go test Linux runs and the tests macOS `verify` keeps, with `package` and the app jobs when their inputs changed since the previous push. `ios` runs when iOS inputs changed since the previous push, and `ios-release` never runs. Every push to `main` runs to the end, even when later merges arrive while it runs, so each commit gets its own result: it shows which merge broke something, and a release can reuse the result at the commit it tags. On a pull request a newer push still replaces the earlier run. Pull requests don't have to be up to date with `main` to merge, so a merge whose tree differs from the one its pull request tested is tested on `main`; check it before tagging a release.

On an ordinary pull request `changes`, `verify` and `verify-linux` run, and `ios` and `ios-release` run when iOS inputs change. `ios` runs the UI test tiers described under [iOS UI test tiers](#ios-ui-test-tiers). `verify` runs every `internal/daemon` test and its native helper and simulator guard steps only [every night](#nightly), on merge-train pull requests (head branch `train/...`) or on a pull request labelled `full-ci`. `package` runs on merge-train pull requests, and on any other pull request or push to `main` that changes a path `scripts/package-inputs.txt` names: the scripts, `packaging/` files and dependency locks that do the packaging. A pull request is compared with the merge base of its base branch, or of the stack's base for a stack, and a push with the commit before it. Changes to what the package ships, such as Go code, the app or skills, don't run it, because the release builds, installs, upgrades and uninstalls the package before it publishes. The app jobs run in the same way when a path `scripts/app-inputs.txt` names changes. A `!` line in either file excludes paths. No label changes which of these jobs run: `app-test` runs `cargo test` for `bake/feed`, `bake/ui` and `bake/app` on Linux, where the app's render tests draw on Mesa's software Vulkan driver (lavapipe) because the runner has no GPU, and `app-build` builds and checks the release app bundle on macOS unless the package job runs, which builds the same bundle. Changes under `bake/` reach no Go tests, and a pull request that changes nothing outside `bake/` skips `verify` and `verify-linux-rest` as well, with `verify-linux` counting the skip as chosen. `scripts/test-ci-inputs.sh` fails when a file the app jobs' scripts name, a file outside `bake/` the app's Rust code names, or a packaging script the package job runs, directly or through another script, is missing from its list. Linux archives are built and checked only in a release. Otherwise these are skipped, and a skipped required check counts as passed, so on a worker pull request they prove nothing. The native steps are part of `verify` so they don't wait for a Mac runner of their own; `verify` waits for `gate` and `select`. It runs all of them too if `gate` failed to decide, and every part of its test step if `select` did not succeed. The merge train is the gate: merge worker pull requests only through a train, never directly.

Every `go test` and `node --test` command in CI and the release has a time limit shorter than its job's, so a stuck test puts its name in the log before the runner cuts the job off. `scripts/test-ci-darwin-tests.sh` fails when a `go test` limit in `ci.yml` or `release.yml` comes within five minutes of its job's. In `verify` it is `TEST_TIMEOUT`: 15 minutes in a 20 minute job, and 30 in 40 on the nightly.

`verify-linux` runs on GitHub-hosted runners as several jobs. `verify-linux-rest` checks formatting, then runs vet, staticcheck and the tests of every [selected](#go-test-selection) package except `internal/daemon`, `internal/surface/claudesurface` and `internal/surface/codexsurface`. `verify-linux-surfaces` runs the Node host tests and the tests of `internal/surface/claudesurface` and `internal/surface/codexsurface`, the slowest packages after the daemon. The `verify-linux-daemon` jobs, three of them or four at night, each run `scripts/ci-daemon-tests.sh <job> <jobs>`, which runs its share of `internal/daemon`'s tests by time, as two shards at once from one test binary: the package's tests run one at a time and mostly wait, so one process leaves most of the runner idle. The release's daemon test jobs run the same script, so the two cannot split the package differently. Each shard has a 15-minute test timeout, under the job's 20, so a hung test fails with every goroutine's stack rather than the runner killing the job. The jobs run at normal speed, and in race mode (`RACE=true`) at night.

`scripts/go-test-shard` reads the package's top-level tests from its source, as `go test` selects them, with the same build flags as the run. It deals them longest first to the shard with the least time so far, using the seconds a file in `scripts/go-test-shard/seconds/` records for each test: `internal-daemon.tsv` for a run at normal speed and `internal-daemon-race.tsv` for a race run. A test the file lacks counts as its median. A new test therefore still lands in exactly one shard, and nothing in the package runs to list them. When the shards drift apart, record a file again from the kind of run that reads it: `go test ./internal/daemon -count=1 -timeout 60m -json | go run ./scripts/go-test-shard -record github.com/zm2231/agenthail/internal/daemon > scripts/go-test-shard/seconds/internal-daemon.tsv`, with `-race -gcflags='modernc.org/...=-d=checkptr=0 -race=false'` for the race file. The first job then compares the test binary's `-test.list` with the union of the shards and fails on any difference, so a test the tool cannot see fails the job rather than silently not running.

The `verify-linux` job itself only runs `scripts/ci-needs-passed.sh`. It passes only if every job it needs succeeded, or was skipped because the `select` job chose to skip it. Any other skip, a cancel or a failure fails it, so the required check keeps its name. `scripts/test-ci-needs-passed.sh` also fails when a `ci.yml` job with `needs` has no `!cancelled()` or `always()` in its `if`: without one, GitHub skips the job whenever any job further up was skipped, and a skipped required check counts as passed.

### Nightly

`Nightly` (`.github/workflows/nightly.yml`) runs `ci.yml` on `main` with `nightly: true`: every Go test in race mode on Linux, and the whole macOS `verify` job with every `internal/daemon` test, the native helper tests and the Textual table tests. It leaves out the package and the app. A night when `main` has not moved since a nightly passed is skipped; `scripts/ci-nightly-passed.sh` counts only a run whose macOS and Linux tests each passed, never one that was skipped or cancelled. A run started by hand with `workflow_dispatch` always runs. A run on `main` that fails, or stops early, opens the issue `Nightly tests on main are failing`, which names the failed jobs, or comments on it if it is open; the next passing run closes it. `scripts/test-ci-nightly.sh` checks when it skips.

### Tested trees

A pull request's run tests the merge of its head with its base, not either commit, so what identifies the code it tested is that merge's tree. When a run ends with every job it asked for passed, its `record` job uploads `tested.json` as the artifact `tested-<tree>`, kept for 90 days. `scripts/ci-tested-record.sh` decides: a job may be skipped only because `gate` or `select` chose to skip it, and any failure, cancel or other skip records nothing. The file names the commit the Go tests were selected against, or `-` when the selection was every test.

`scripts/ci-tested-tree.sh <tree>` finds a record. It accepts one only from a `ci.yml` run for a pull request from this repository that concluded in success, so a run that later failed on a rerun no longer counts. On a push to `main` the `tested-tree` job (`scripts/ci-main-tested.sh`) looks for its own tree, and waits a few minutes while the merged pull request's run is still going. With no record, or when GitHub does not answer, `main` tests everything. `scripts/test-ci-tested-tree.sh` checks all three scripts. How a release uses the records is in [Packaging](../packaging.md).

### Linux build cache

A pull request restores only caches saved on its own branch or on `main`. `Linux build cache` (`.github/workflows/linux-build-cache.yml`) builds on `main` what the Linux Go jobs and `app-test` build, and saves it, when dependencies change and once a day. The Go jobs restore the newest one through `.github/actions/go-linux` and never save, so a job that builds little cannot fill the cache for the others. A pull request that changes the cache workflow or that action saves a Go cache too, which only its own runs can restore, so its CI shows the change at work.

### Go test selection

On a pull request the Linux jobs and macOS `verify` run only the Go tests the change can reach. The `select` job runs `scripts/ci-go-select.sh`, which runs `scripts/go-test-select` against the merge base of the pull request and its base, or of a stack and the stack's base. A changed file inside a package directory, including embedded assets and `testdata`, changes that package. A changed package selects its own tests and the tests of every package that imports it, directly or not, as `go list -deps -test` reports for both the Linux and the macOS build. `verify-linux-daemon` and `verify-linux-surfaces` skip when nothing they test is selected, and `verify-linux-rest` tests only the selected packages. A push to `main`, a `train/...` branch, and a stack whose base is unknown select everything. So does a failure of `select`: the jobs run in full and `verify-linux` fails.

`scripts/go-test-select/inputs.tsv` names every other file, one tab-separated line each: a pattern, a scope and a target. A pattern is a `path.Match` pattern, `dir/**` for everything under a directory, or `**/name` for a name in any directory. Every line whose pattern matches applies. The scopes are:

- `all`: the change selects everything. go.mod, go.sum, ci.yml and the selector itself are `all`.
- `none`: no Go test reads it.
- `package`: it is an input of the target package, as the Node hosts are of `internal/testnode`, so it selects the tests of every package that imports the target.
- `tests`: only the target's tests read it.
- `build`: the pattern is a package the target's tests build, so a change anywhere that package imports selects the target.
- `suite`: it selects a named non-Go suite. `node-hosts` runs the `verify-linux-surfaces` job; `native-helpers` and `textual` run the native helper tests and the Textual table tests in macOS `verify`. `TestTheNativeHelperSuiteNamesEveryFileItsTestsCompile` fails when `scripts/test-native-helpers.sh` compiles a file no `native-helpers` line names.
- `imports`: the target reads only the source of packages it imports. This declares the read and selects nothing.

A changed file outside every package that no line names selects everything. `TestEveryPathAGoFileReachesOutsideItsPackageIsAnInput` fails when a `.go` file reaches an existing path outside its package through a `../` literal or `filepath.Join("..", ...)` and no line gives that path to the package. Fix it by adding the line its message names. The tests that check the whole source tree live in `internal/sourceguard`, a test-only package that every Go change selects, so that `internal/registry` and the surface packages are not selected by every change. A test that reaches a file some other way, such as a subprocess that finds it by name, needs its line added by hand, and a line for a test that walks a directory must name every kind of file the walk reads. The scripts and data the Linux jobs use to run their tests are inputs of those tests too: `scripts/go-test-shard`, `scripts/ci-concurrently.sh` and `scripts/ci-daemon-tests.sh` select `internal/daemon`, and `scripts/ci-go-select.sh`, `scripts/ci-go-test.sh`, `scripts/ci-darwin-tests.sh` and `scripts/go-darwin-packages` select everything. A miss shows in the next [nightly](#nightly), which runs everything.

The Format step fails when gofmt would change any tracked Go file outside `testdata`, where one fixture is unparsable on purpose. Format with the gofmt of the Go release `go.mod` pins on its `go` line, which CI installs; another Go release can indent some code differently. Run `G=$(GOTOOLCHAIN=go$(sed -n 's/^go //p' go.mod) go env GOROOT)/bin/gofmt` once, then `$G -l $(git ls-files '*.go' ':(exclude)**/testdata/**')` to list the files and `$G -w` on them to fix them.

macOS `verify` runs `go test` at normal speed, and only on the packages `scripts/go-darwin-packages` lists: those whose macOS build, tests included, has files their Linux build lacks, and those that read `runtime.GOOS`. The list comes from the source on every run, so a new macOS file or `runtime.GOOS` check adds its package without an edit here. `scripts/ci-darwin-tests.sh` runs those packages, `internal/daemon` as three shards of one compiled test binary, the dashboard readability guard and, on full runs, the native helper and Textual table tests all at once through `scripts/ci-concurrently.sh`, which prints each one's output whole once all have finished. It runs only the parts the selection reaches: the selected packages among those listed, the shards and the guard when `internal/daemon` is selected, since the guard renders the daemon's own dashboard, and each native suite when it is selected. When `select` did not succeed it runs every part. `scripts/test-ci-darwin-tests.sh` checks these decisions against a stub `go`. Before the shards start, it compares the binary's `-test.list`, less the tests left out, with the union of the shards, as the Linux jobs do. The Node host tests run only on Linux: `--omit=optional` leaves out their platform builds, so a macOS run adds nothing. `scripts/go-test-all.sh` runs the whole Go suite locally the same way: every other package in one `go test`, and `internal/daemon` as shards dealt by the same file, half as many as the CPUs it may use, from one to eight.

`internal/daemon` imports most of the packages with macOS code, but most of its tests never run any of it, and Linux already runs them. `scripts/go-darwin-packages/same/internal-daemon.txt` names those, and macOS `verify` leaves them out except on full runs and at night. A test the file does not name runs on macOS, so a new or renamed test does until the file is recorded again. Record it on Linux, with the Node hosts and the shipped Node in place, with `go run ./scripts/go-darwin-packages -same ./internal/daemon > scripts/go-darwin-packages/same/internal-daemon.txt`. It runs each test alone with coverage and names the ones that pass without reaching a file macOS builds another version of, or a function past the point where it reads the system's name. It never names a test in a file that reads `runtime.GOOS`. `incidental` in `scripts/go-darwin-packages/same.go` lists the few functions it ignores: ones most tests pass through on the way to something else, whose own packages' tests all run on macOS.

Labels don't start runs. CI and iOS run when a pull request is opened, reopened or pushed to. Their `gate` and `changes` jobs read the pull request's labels through the API when they run, rather than from the event. `gh pr create --label` opens the pull request before it adds the labels, so the labels the event carries would be missing. Adding `full-ci` later runs `Full CI label` (`scripts/ci-full-label.sh`):

- If the latest run's gate is still deciding, it picks the label up by itself.
- If the gate already decided, the run is rerun, cancelled first if it is still going, so `verify` adds the native steps. A run that skipped `verify` is left alone, and so is a cancelled run, such as one a merge train cancelled.

The label also adds the [iPhone app workflow](../../.github/workflows/iphone-app.yml)'s macOS jobs to a pull request that changes `bake/`. Without it they run only on a merge train or when a path `scripts/iphone-inputs.txt` names changes, so a change elsewhere in `bake/` that breaks the iPhone build shows up only with the label, or on `main`, where every push that changes the app builds it for the simulator and opens it on an iPhone and an iPad. The signed device build runs only on those pull requests and in a release.

Adding `ui-all` reruns the latest iOS run, cancelled first if it is still going, so its `changes` job reads the label and `ios` runs every UI test tier. An iOS run with no iOS changes is left alone.

Any other label changes nothing. Adding `full-ci` to a pull request from a fork reruns nothing, because its token cannot rerun workflows; rerun CI by hand after adding the label. `scripts/test-ci-full-label.sh` checks these decisions against a stub `gh`.

## iOS UI test tiers

`native/ui-test-tiers.txt` lists every iPhone UI test once, with the tier that runs it. `ios` always runs every unit test and adds UI tests by tier:

| Run | UI test tiers |
|---|---|
| Pull request, including `full-ci` and `train/...` | `smoke` |
| Pull request that changes the transcript, the preview daemon or the UI test harness | `smoke`, `main` |
| Pull request labelled `ui-all` | `smoke`, `main`, `nightly` |
| Push to `main` | `smoke`, `main` |

Tests in the `live` tier pair the app with real daemons, so they run only under `cmd/ios-live-harness`, started by hand, never in the runs above. See [iPhone live harness](ios-live-harness.md).

`scripts/ios-ui-tests.sh tiers` decides the tiers from the event, the changed files and the labels; the paths that widen a pull request to `main` are in its `wide` pattern. `scripts/ios-ui-tests.sh check` fails when a UI test is in no tier, in two, or a listed test no longer exists, so a new test cannot silently never run. `ios` and `verify` run the check, and `scripts/test-ios-ui-tests.sh` checks the script.

`ios` runs the unit tests and the UI tests of its tiers on three parallel clones of its simulator (`-parallel-testing-worker-count 3`), then, one at a time on the simulator itself, the tests marked `alone` in `native/ui-test-tiers.txt`. A test that counts renders, times something, or checks where moving content is after a wait gets `alone`: sharing the CPU with other simulators changes what it measures. `scripts/ios-ui-tests.sh args parallel|alone|all <tier>...` prints each set. Xcode keeps the clones in its testing device set as `Clone N of <simulator>` and deletes them when a run ends, but a run the stall guard or a cancel kills can leave them booted; `scripts/ios-simulator-clones.sh` deletes any left of the job's simulator before the parallel run, before the tests marked `alone` so no clone shares their CPU, and when the job ends. Xcode creates and boots the clones stock, and the slimming overrides of the simulator they copy do not carry over, so while the parallel run lasts `scripts/ios-simulator-clones.sh slim` slims each clone in place (`simslim on --no-reboot` with `scripts/simslim-profile.json`) once it has booted; each slim takes about 30 to 45 s on a Mac mini runner. Stock, their background services kept two to five cores busy for the whole run; slimmed, under half a core. The job log lists each clone's slim and how long it took; a clone that cannot be slimmed runs stock and the run goes on. Without simslim installed the clones run stock.

A failed `ios` run on a push to `main` opens the issue `iOS tests on main are failing`, assigned to the repository owner, or comments on it if it is open; the next passing push closes it. Each push to `main` gets its own run, and a later merge does not cancel it, so runs can finish out of order: a run reports only while its commit is the last on `main` to change an iOS input (`scripts/ios-inputs.sh last origin/main`), and a cancelled run reports nothing. Pull requests and pushes run the iOS tests on iPhone only. The report uses `scripts/ci-failure-issue.sh`, which `scripts/test-ci-failure-issue.sh` checks.

## Fork protection

The `runs-on` expression in a workflow comes from the pull request, so a fork can change it. Two controls that a pull request cannot change keep fork code off the runners:

- The repository requires approval before workflows run for every outside contributor (`fork-pr-contributor-approval` set to `all_external_contributors`).
- Each runner runs `scripts/ci-runner-job-started.sh` as its job-started hook. It fails any pull request job whose head repository is not this repository, before any step runs, and fails any job whose event it cannot read, so a missing `jq` or a malformed event never lets a job through. The runner reads the hook from a copy outside the repository, so a pull request cannot edit it.

## Runner setup

Each runner is a separate service under the same macOS user, in `~/actions-runner-agenthail-N`, registered with the labels `self-hosted,macOS,ARM64,agenthail`. Exactly one of them also has the label `agenthail-ios`, which `ios` requires: an iOS job boots its simulator and three parallel clones of it, and with one iOS job at a time on the host they never compete with each other, and only one set of simulators shares the CPU with the `verify` jobs on the other runners. Other iOS jobs wait for that runner. A runner that is configured again loses the label; add it back with `config.sh --labels` or the repository's runner settings, or every iOS job waits.

1. Install Xcode, select it with `sudo xcode-select -s`, then run `sudo xcodebuild -license accept`, `sudo xcodebuild -runFirstLaunch` and `xcodebuild -downloadPlatform iOS`.
2. Install `jq` with Homebrew. CI fetches its pinned XcodeGen with `scripts/xcodegen.sh`.
3. Configure the runner with `PATH` including `/opt/homebrew/bin`, then `./svc.sh install && ./svc.sh start`.
4. Copy `scripts/ci-runner-job-started.sh` to `~/actions-runner-agenthail-hooks/job-started.sh` and add `ACTIONS_RUNNER_HOOK_JOB_STARTED=<that path>` to the runner's `.env`. Restart the runner service.
5. Turn off crash reporter dialogs for the runner's user: `defaults write com.apple.CrashReporter DialogType none`. See [Crash reporter dialogs](#crash-reporter-dialogs).
6. Turn off Spotlight indexing on the host: `sudo mdutil -a -i off`, then check that `mdutil -as` shows `Indexing disabled.` for every volume. Each job creates and deletes many files in its workspace, caches, DerivedData and simulators, and indexing them used about 16% of a core on average on one runner host. `sudo mdutil -a -i on` turns it back on.

## Crash reporter dialogs

When an app crashes, macOS can show a crash dialog, and the crash reporter waits for it to be closed. Nobody closes it on a runner. At the end of every UI test the test runner waits for the crash reporter, about 300 seconds each time, so a test that takes seconds takes five minutes and the `ios` job runs into its timeout. Setting the user's `com.apple.CrashReporter` `DialogType` to `none` turns the dialogs off.

The self-hosted `ios` jobs check this setting first with `scripts/ci-crash-dialogs.sh` and fail with a message naming the fix unless it reads `none`. The read is tried three times, two seconds apart, because it has failed on a loaded host while the setting was right; a final miss prints what the read returned and its exit code. The test step runs through `scripts/ios-test-stall-guard.sh`, which stops the tests and names this cause once three tests have each taken more than 200 seconds. `scripts/test-ios-test-stall-guard.sh` checks the guard against a stub test command.

## Job isolation

`scripts/ci-self-hosted.sh prepare` gives `verify` a scratch `HOME` and `CFFIXED_USER_HOME` inside the job temp directory, and keeps the Go and npm caches per runner. `TMPDIR` and `GOTMPDIR` point to a new directory directly under the user's own temp directory in `/var/folders`, the same place hosted runners and users' Macs use, so tests see that `/var` resolves to `/private/var`. Its name is four characters, because tests create Unix sockets in it and macOS limits a socket path to 104 bytes. Go test binaries ignore `GOTMPDIR` and keep their files in a home of their own, which goes in `/tmp` (a link to `/private/tmp`) because it would make a path in `/var/folders` too long. A marker file per runner records the directory. If a runner was killed before cleanup, the next `prepare` stops the processes still running from the old directory and deletes it. The iOS jobs keep the real `HOME` because the simulator service uses it. Each runner uses its own simulator, named `Agenthail CI <runner name>`, and its own DerivedData next to its workspace. The `ios` test run passes `-collect-test-diagnostics never`: after the tests pass, collecting simulator diagnostics can wait 600 seconds and time out, which adds ten minutes to the job.

`verify` runs `scripts/ci-self-hosted.sh trim-go-cache` after Go is set up. When the runner's Go build cache is over 3 GB, it clears the cache with `go clean -cache`, because a busy runner fills the cache faster than Go's own five-day trim empties it. A cold `verify` run writes about 1.1 GB to the cache, so 3 GB keeps a few branches' builds warm, and the three runners' caches stay under about 12 GB together, counting the job that runs after the trim. The script refuses a `RUNNER_TOOL_CACHE` that is relative or contains `.` or `..`, and the trim only acts when the cache path resolves to exactly the runner's tool cache plus `agenthail-cache/go-build`. `scripts/test-ci-self-hosted.sh` checks that guard.

`scripts/ci-self-hosted.sh cleanup` runs after every self-hosted job, including failed and cancelled ones. It stops processes started from the job's workspace or temp directories, erases the job's simulator, resets the workspace, and deletes the scratch `HOME`, the job's temp directory and its marker.

## Disposable VM runners

No job uses these runners. When the packaging jobs ran in them, the two VMs averaged 3.4 of the host's 14 cores and held 16 GB of its memory while `verify` ran beside them, and their jobs waited a median 18 minutes for a slot. `ci/vm` stays so `package` can move back by setting its `runs-on` to `[self-hosted, macOS, ARM64, agenthail-vm]` and starting the supervisor again.

In a VM, `package` installs the package system-wide with `sudo`, registers a LaunchAgent and launches the app inside a macOS virtual machine that is created for one job and deleted afterwards. The host is never modified. macOS allows two macOS virtual machines per host, so there are at most two slots.

The VMs use [Tart](https://tart.run) with Softnet networking. Softnet blocks private address ranges except the VM gateway, which is the host, so the supervisor also blocks `192.168.0.0/16`, and the image resolves DNS through public resolvers instead of the gateway. The guest reaches the internet but not the host, the local network or the tailnet.

### Image

`ci/vm/build-image.sh` builds `agenthail-ci-YYYYMMDD` from `ghcr.io/cirruslabs/macos-tahoe-base:latest`: an 80 GB disk, the host's Xcode copied in through a read-only shared folder, sleep and Spotlight off, public DNS resolvers, and the GitHub Actions runner. The image holds no copy of the job-started hook: the runner's `.env` points at `~/actions-runner-hooks/job-started.sh`, and `~/actions-runner-hooks` links to `/Volumes/My Shared Files/hooks`, where the supervisor shares the host runners' hook directory read-only at run time. Updating the host copy updates the VMs on their next job, with no rebuild. The base image's `admin` user logs in automatically and has passwordless `sudo`, which the install tests use. Provisioning runs through `tart exec`, which talks to the guest agent rather than the network.

The script refuses to start with less than 60 GB free. It flushes the guest disk before shutting the VM down, then boots a fresh clone of the new image and checks the runner files, that the guest reads the same job-started hook as the host copy by sha256, Python 3.10 or newer, Xcode and DNS. It publishes the image only if every check passes. After publishing it deletes older `agenthail-ci-*` images and the cached base image. Rebuild it after updating Xcode or the runner version in the script, or monthly to pick up base image updates. Slots pick up the newest image on their next job.

### Supervisor

`ci/vm/supervisor.sh` runs as one LaunchAgent and manages up to `AGENTHAIL_CI_VM_SLOTS` VMs (default 2). It keeps no VM running while nothing is queued:

1. Every 20 seconds it lists queued jobs labelled `agenthail-vm` and starts one worker per queued job that no booting or waiting VM already covers.
2. A worker refuses to clone when less than 15 GB is free, clones the newest image (an APFS clone, so it takes no time or space up front), sets its CPU and memory (`AGENTHAIL_CI_VM_CPU`, `AGENTHAIL_CI_VM_MEMORY_MB`), boots it with the host's hook directory (`AGENTHAIL_CI_HOOKS_DIR`, default `~/actions-runner-agenthail-hooks`) shared read-only, mints a GitHub App installation token on the host and generates a just-in-time runner configuration for one job.
3. Only that configuration and the host hook's sha256 enter the guest. The guest starts the runner only if its `.env` sets the hook and the hook it resolves through the share has that sha256; a missing or different hook exits without starting the runner, and so does a missing hook on the host, before the VM boots. Both count toward the circuit breaker below. The runner exits after one job.
4. The worker then stops and deletes the VM and removes the runner registration, whether the job passed or failed. A VM whose runner gets no job within 5 minutes is discarded the same way.
5. The supervisor kills any VM older than 50 minutes (the longest job timeout plus 5 minutes). On start and on exit it stops every worker and deletes every `agenthail-ci-slot-*` VM, so restarting the LaunchAgent leaves nothing behind. Every 10 minutes it also deletes offline, idle runner registrations older than 50 minutes, which VMs stopped mid-job leave behind once GitHub has finished those jobs. A newer registration may belong to a VM that is still starting its runner.
6. If a slot's runner exits twice in a row without taking a job, the supervisor logs the last runner output, writes the reason to `~/Library/Caches/agenthail-ci-vm/tripped`, deletes its VMs and exits. It will not start again until that file is removed. A worker that fails for any other reason pauses its slot for 5 minutes.

Runner output and the runner's diagnostic log for each slot are kept in `~/Library/Logs/agenthail-ci-vm/`.

The supervisor needs `AGENTHAIL_CI_APP_ID`, the GitHub App's id, and `AGENTHAIL_CI_APP_KEY_COMMAND`, a command that prints the App's private key, for example one that reads it from the login keychain or a secret manager. It runs that command each time it mints a token; the key is never written to disk or passed to the guest.

### Disk space

A clone takes no space up front, so the 15 GB floor is room for what may still be written after the clone starts: this VM's growth, the other VM's, and the jobs on the host runners. A running VM has been seen to use about 3 GB of the host's disk, and a cold Go build cache about 1.1 GB. When a worker finishes, the supervisor logs the free space at its clone and the lowest free space while the VM ran. If that lowest value falls under about 5 GB, raise the floor.

While queued jobs are refused for space, the supervisor opens one issue, `macOS VM runners are out of disk space`, and adds a comment at most every 30 minutes with the free space. The time of the last report is kept in `~/Library/Caches/agenthail-ci-vm/disk-issue-noted`, so a restart does not report again early. Its token asks for `issues: write`, so the GitHub App needs that permission. The issue number is kept in `~/Library/Caches/agenthail-ci-vm/disk-issue`. When a VM next starts, the supervisor comments with the free space and closes the issue.

With no job running and the runners' Go build caches at their 3 GB limit, the host should have at least 25 GB free. That covers the 15 GB floor, about 3 GB for the first VM before the second clones, and about 2 GB of workspace and temp files for each of the three host runners' jobs. The second VM's growth comes after its clone, so it comes out of the floor. Other VMs and files on the host count against this figure like anything else on the disk.

### Updating the supervisor

The LaunchAgent runs its own copy of `supervisor.sh`, the second entry of its `ProgramArguments`, so a change merged here takes effect only after that copy is replaced and the LaunchAgent restarted. Restart it only while no slot is running a job. On the host, from an up-to-date clone of this repository:

```sh
plist="$(grep -l supervisor.sh ~/Library/LaunchAgents/*.plist)"
label="$(/usr/libexec/PlistBuddy -c 'Print :Label' "$plist")"
copy="$(/usr/libexec/PlistBuddy -c 'Print :ProgramArguments:1' "$plist")"
if find ~/Library/Caches/agenthail-ci-vm -name 'slot-*.phase' -exec grep -lx busy {} + | grep -q .; then
  echo "a slot is running a job; try again when it finishes"
else
  cp ci/vm/supervisor.sh "$copy" && launchctl kickstart -k "gui/$(id -u)/$label"
fi
```

`kickstart -k` stops the running supervisor, which stops its workers and deletes every `agenthail-ci-slot-*` VM, then starts the new copy. Jobs still queued on GitHub stay queued; the new supervisor starts VMs for them on its first poll, as soon as it starts. A VM that was booting or waiting for a job is deleted, and the job it would have taken stays queued for the next VM. A VM running a job is deleted too, and GitHub fails that job when its runner disappears, which is why the commands check for a busy slot first. A slot can still take a job in the seconds between the check and the restart; if one does, re-run that job.

### Host setup

1. Install Tart and Softnet with Homebrew, and let Softnet run as root without a password: add `<user> ALL=(root) NOPASSWD: <homebrew prefix>/bin/softnet` to a file in `/etc/sudoers.d/` and check it with `sudo visudo -cf <file>`.
2. Clone this repository on the host and run `ci/vm/build-image.sh` from it.
3. Create a LaunchAgent that runs `/bin/bash <clone>/ci/vm/supervisor.sh` with `RunAtLoad`, `KeepAlive` set to restart only after an unsuccessful exit (`SuccessfulExit` false), an `ExitTimeOut` of 60 seconds, a log file, and `EnvironmentVariables` holding `AGENTHAIL_CI_APP_ID` and `AGENTHAIL_CI_APP_KEY_COMMAND`, then load it with `launchctl bootstrap gui/$(id -u) <plist>`.
4. Turn off system sleep on the host: `sudo pmset -a sleep 0 disksleep 0 powernap 0`.

## Stacked pull requests

A GitHub stack is a chain of dependent pull requests; position 1 is the bottom and the top contains every change in the stack. Pull requests below the top skip `verify`, `package`, `ios` and `ios-release`. The top runs them by the rules above, with the stack's base as the base. A skipped job reports as skipped, which branch protection accepts, so the required checks keep their names. `changes` and `verify-linux` run on every pull request. Pull requests outside a stack are unaffected.

For a stacked pull request, the `changes` gate diffs against the merge base with the stack's base branch, not the pull request below. The top therefore runs `ios` when any pull request in the stack changes an iOS input. If the event has no stack base branch, the gate runs `ios`.

Because only the top runs the expensive jobs, three rules apply:

1. Merge a whole stack at once. GitHub lets a lower pull request merge on its own once the pull requests below it pass, but their expensive jobs were skipped, so that code would reach `main` without them.
2. After removing or closing the top pull request, push a commit to the new top before merging (`git commit --allow-empty` is enough). Its last run was below the top and skipped the expensive jobs. Re-running that run does not help: a re-run replays the original event, including the old stack position.
3. Stacks are a GitHub preview. If the `stack` field disappears from the event, every pull request runs every job.
