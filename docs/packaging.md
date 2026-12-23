# Maintainer guide: packaging and releases

This document describes the build and release system. Normal installation does not require it.

## macOS package architecture

Agenthail's primary installer is a signed and notarized Apple silicon `.pkg`. The package is self-contained for the target Mac and does not depend on Homebrew, Xcode Command Line Tools, Go, Rust, Node.js, or Python already being installed.

## Runtime decision

The Claude and Notion adapters require Chrome-compatible TLS behavior from `curl_cffi` and a local cookie reader. The cookie reader (`cookie.mjs`, built on sweet-cookie) reads only the browser and profile directory the daemon passes for the request's sign-in profile. Replacing either with a different networking stack would change observable authentication and transport behavior. The package therefore bundles pinned runtimes instead of rewriting those adapters during the packaging change:

- CPython 3.13 from `python-build-standalone`
- Node.js 22 LTS from the official Node distribution
- hash-locked Python wheels from `packaging/runtime-requirements.txt`
- npm dependencies locked by `sidecar/package-lock.json`
- the Claude session host and its dependencies, locked by `claude-host/package-lock.json` (see [the Claude host notes](maintainers/claude-host.md))
- the browser host, `@zmerchant/browser-tabs` and `playwright-core`, locked by `browser-host/package-lock.json`; Chromium itself is not shipped and is downloaded on first use (see [the browser host notes](maintainers/browser-host.md))
- the extension host, which has no dependencies (see [the extension notes](maintainers/extensions.md))

The build verifies the runtime archive hashes before extraction. `THIRD_PARTY_NOTICES.md` records sources and licenses, and the licenses shipped by each dependency remain in the installed payload.

## Installed layout

| Path | Purpose |
|---|---|
| `/Library/Application Support/Agenthail` | Bundled runtimes, sidecars, skills, licenses |
| `/Library/Application Support/Agenthail/Agenthail Daemon.app` | The `agenthail` binary, run by launchd as the daemon and by the launcher as the CLI, and `agenthail-permissions` |
| `/Applications/Agenthail.app` | Mac app, menu bar item, and notifications |
| `/usr/local/bin/agenthail` | Launcher that binds the bundled runtime explicitly |
| `/usr/local/bin/agenthail-uninstall` | Complete package removal command |

The installer migrates an existing Homebrew Agenthail installation before activating the package. It preserves `~/.agenthail` and relinks only Agenthail-managed skill symlinks. Before installing, it quits every running Agenthail app (`com.agenthail.app`) of the logged-in user, wherever that copy was opened from: only one copy runs at a time, and one left running would keep the newly installed app from starting. The archive's `install.sh` and the Homebrew formula do the same before they open their copy. The postinstall script installs the per-user launchd daemon and registers the Mac app login item for the logged-in console user. It reopens the app only if the install quit a running copy, and reopens it behind the app in front: `open -g` alone does not stop the app activating itself at launch, so the app is opened with `MAC_APP_QUIET` set, which has it open inactive: it doesn't activate, and its window opens behind the app in front, which keeps the keyboard. An update while the app is not running leaves it closed. A first install, with no `Agenthail.app` before it, opens the app normally, in front. `install.sh` follows the same rules; the Homebrew formula reopens the app the same way after an upgrade and leaves it closed after a first install. A headless or MDM install leaves activation to `agenthail daemon install` under the intended user account.

`agenthail daemon install` is the only writer of `~/Library/LaunchAgents/com.agenthail.daemon.plist`. The daemon runs with launchd `ProcessType` `Standard`: with `Background`, macOS throttles the daemon whenever the Mac is busy, and every API request, including `/api/v1/version`, stalls for seconds. launchd reads the process type only from the plist, so an existing install keeps its old value until the plist is rewritten by the package installer or `agenthail daemon install`. Release notes for a version that changes the plist must say so.

### Daemon bundle and privacy grants

macOS keeps a privacy grant (Accessibility, Screen Recording, Automation) for the process responsible for a request. launchd makes the daemon responsible for itself, and every process it starts, Claude and its tools and agent-hands among them, inherits it. The daemon is therefore the main executable of `Agenthail Daemon.app` (`com.agenthail.daemon`), signed with the hardened runtime and the `com.apple.security.automation.apple-events` entitlement, without which macOS refuses to even ask for Automation. With a Developer ID its designated requirement is its identifier and team, so a grant outlives every update; `scripts/build-daemon-bundle.sh` builds and checks it, and the `.pkg` verifier checks it again. A daemon that launchd did not start, `agenthail daemon start` from a terminal say, inherits whatever started it instead.

Only a process the daemon starts can read the grants, since macOS answers for the responsible process of whoever asks. `agenthail-permissions`, beside the daemon in the bundle, reads them without prompting, or with `--ask` has macOS ask for each one not yet decided, which also lists the bundle in System Settings. The daemon serves them at `/api/v1/permissions` (and `POST /api/v1/permissions/request`) for `agenthail permissions`, `agenthail doctor` and the Mac app's Overview. The postinstall script removes the bare `agenthail` executable earlier packages installed, and `agenthail daemon install` rewrites the LaunchAgent to run the bundle. If an install stops part way, `agenthail doctor` reports a LaunchAgent or launcher that does not run the bundle, or a bare executable left behind, with the fix for each.

## Build and verification

```bash
AGENTHAIL_VERSION=v0.1.6 \
AGENTHAIL_NOTARY_PROFILE=agenthail-notary \
scripts/build-pkg.sh

scripts/test-pkg-artifact.sh dist/Agenthail-v0.1.6-arm64.pkg
```

`scripts/test-staged-hosts.mjs <install root>` checks that every module of `claude-host/`, `browser-host/` and `extension-host/` was staged, then starts each host's `host.mjs` from that root with the shipped Node and a temporary working directory, so it resolves only staged files, and checks that it answers `hello`. The package verifier runs it on the pkg payload; the release runs it on the amd64 archive, and the file check alone on arm64, whose Node the runner cannot execute.

With `AGENTHAIL_NOTARY_PROFILE`, `scripts/build-pkg.sh` notarizes the package through `scripts/notarize-pkg.sh`: `submit` sends it, and `finish` waits for the result, prints the notary log if it was not accepted, staples and assesses the package and writes its checksum. `AGENTHAIL_NOTARY_WAIT=0` stops after `submit`, so other work can run while the notary service checks the package.

Production builds fail closed without Developer ID Application, Developer ID Installer, and notary credentials. Local package development can use `AGENTHAIL_ALLOW_DIRTY=1 AGENTHAIL_ALLOW_UNNOTARIZED=1`.

The release workflow expects these repository secrets:

- `APPLE_DEVELOPER_ID_APPLICATION_P12_BASE64`
- `APPLE_DEVELOPER_ID_INSTALLER_P12_BASE64`
- `APPLE_DEVELOPER_ID_P12_PASSWORD`
- `APPLE_NOTARY_KEY_BASE64`
- `APPLE_NOTARY_KEY_ID`
- `APPLE_NOTARY_ISSUER_ID`
- `APPLE_IOS_SIGNING_IDENTITIES_P12_BASE64`
- `APPLE_IOS_SIGNING_IDENTITIES_P12_PASSWORD`
- `APPLE_IOS_PROVISIONING_PROFILE_BASE64`
- `APPLE_TEAM_ID`
- `APNS_KEY_ID`
- `APNS_KEY_P8`
- `CLOUDFLARE_API_TOKEN`
- `CLOUDFLARE_ACCOUNT_ID`

The workflow also requires the non-secret repository variables `AGENTHAIL_PUSH_RELAY_URL` and `AGENTHAIL_IOS_BUNDLE_ID`. The bundle ID must belong to the configured Apple team and is used consistently for signing, APNs, and TestFlight. The relay URL is injected into official Mac packages and used for the post-deploy health check. Source installs can embed the same value by running `AGENTHAIL_PUSH_RELAY_URL=https://push.example.com ./install.sh`. Package builds inject `APPLE_TEAM_ID` as the updater's immutable installer trust anchor and derive the release feed from the current GitHub repository. Fork maintainers can reproduce that locally without editing source by setting `AGENTHAIL_INSTALLER_TEAM_ID` and `AGENTHAIL_UPDATE_RELEASE_URL` when they run `scripts/build-pkg.sh`.

`CLOUDFLARE_PUSH_DEVICES_KV_ID` is optional. When present, the workflow preserves that namespace. On a clean account, the workflow finds or creates the deterministic `agenthail-push-devices` namespace and reuses it on later releases.

Export the Developer ID Application and Developer ID Installer identities as separate `.p12` files using the same password. Store each file as base64 in its matching secret and store their shared export password in `APPLE_DEVELOPER_ID_P12_PASSWORD`. Export the Apple Development and Apple Distribution identities together as one `.p12`, then store it and its password in `APPLE_IOS_SIGNING_IDENTITIES_P12_BASE64` and `APPLE_IOS_SIGNING_IDENTITIES_P12_PASSWORD`. The App Store Connect key used for notarization must be a team key with provisioning and upload access because the iPhone archive uses the same `APPLE_NOTARY_KEY_*` secrets for automatic signing and TestFlight delivery.

The release relies on CI for its source tests when it can. The `source-proof` job (`scripts/release-source-proof.sh`) accepts a commit when its CI run for the push to `main` ran every test and passed its `verify`, `verify-linux-rest`, every `verify-linux-daemon` shard and `verify-linux` jobs, waiting for a run at the tagged commit that is still going, or when a nightly passed there. A pull request's run on the same tree is not enough alone, because it tested only what its change can reach. It counts when the commit it selected its tests against is proven as well, where the tests it left out had the same inputs. So the job goes back from base to base until it reaches a run of every test, for at most 60 commits, and lists each commit, tree and run it read in the job summary. A missing, expired or unreadable record, a failed run on the way, an error from GitHub, or a last nightly that failed all mean there is no proof. Without that proof the `macos-test` and `linux-test` jobs run the Go tests, `go vet` and the Node host tests on macOS and Linux, and the release publishes only if both pass. Each runs as four jobs so none nears its time limit on a hosted runner: `internal/daemon` as two jobs of `scripts/ci-daemon-tests.sh`, the same script and split CI's `verify-linux-daemon` runs, `internal/surface/claudesurface` and `internal/surface/codexsurface` together, and every other package with `go vet` and the Node host tests. The package, archive and install checks run either way, since they test the artifacts rather than the source.

The Mac app is built from `bake/app` with the Rust toolchain that `bake/rust-toolchain.toml` pins, by `bake/scripts/release-bundle.sh`. Its cargo build starts from a cache of `bake/app/target` and the cargo registry and git checkouts, keyed on the toolchain and `bake/app/Cargo.lock`. A tag's run can restore only caches saved on the default branch, so the `Mac build cache` workflow saves it from main whenever the app's manifests change, and daily so it doesn't expire. Without a matching cache the package job builds every dependency. The release's package job starts the app's cargo build in the background as soon as the cache is restored, with the same inputs the package build will pass, so it runs while the job sets up and stages the runtime and Go binary; cargo's lock on `bake/app/target` makes the package build wait for it and then find the app already built. The package is submitted for notarization without waiting. The release archive is then built and notarized in the background while the package's notarization finishes and the package is verified and installed. Its app build reuses the package's.

The `.pkg` verifier expands the real artifact, checks signatures and expected files, runs the embedded CLI and both runtimes with a restricted `PATH`, rejects Homebrew-linked Mach-O files, and rejects AppleDouble metadata.

The `linux-archive` job builds `agenthail-<tag>-linux-amd64.tar.gz` and `agenthail-<tag>-linux-arm64.tar.gz` with `GOOS=linux scripts/package-release.sh`, verifies each checksum, layout and ELF binary, and runs the amd64 binary's `version --json` and its shipped Node. A Linux archive holds the binary, `claude-host/`, `browser-host/`, `extension-host/`, `runtime/node/` (Node 22 from the official distribution, checked against the checksums pinned in `scripts/fetch-node.sh`), `skills/`, `README.md`, `LICENSE` and `COMMERCIAL.md`; it has no Mac app, installer script or sidecar. The arm64 archive's Node is checked by checksum only, since no arm64 runner executes it. The publication job attaches both archives and their checksums. After publication, the `homebrew` job renders `packaging/homebrew/agenthail.rb` with the release's tag, darwin archive checksum and revision, and pushes it to the tap with a GitHub App token from `AGENTHAIL_TAP_APP_ID` and `AGENTHAIL_TAP_APP_KEY`, scoped to the tap repository. The release does not wait on it, and the job can be re-run alone. See [the Linux daemon notes](maintainers/linux-daemon.md).

The release runner then installs the real package, verifies the supervised daemon, dashboard, skills, and doctor output, installs the same package again to exercise upgrade and daemon replacement, and runs the packaged uninstaller. It also validates the iPhone archive and push relay. The `testflight` job uploads the validated iPhone build to the internal TestFlight group once the iPhone build and its checks pass, without waiting for the Mac package, and the Mac release does not wait for it. The publication job, after the Mac and Linux builds and the source tests, deploys the relay and makes the draft GitHub release public. The IPA is deliberately not attached to GitHub Releases because ordinary iPhones cannot install an App Store distribution IPA directly.

Installed package users can run `agenthail update --check` to inspect the latest GitHub release and `agenthail update` to install it. The updater requires the matching package and checksum assets, verifies the checksum, checks the package against the Apple team embedded by the release build, requires a successful macOS notarization assessment, and then hands the package to `/usr/sbin/installer` through `sudo`. Builds without an embedded installer team fail closed instead of trusting an arbitrary package. The package scripts preserve user data and replace the daemon, sidecars, operations skill, and Mac app together.

An install made from the macOS release archive (`agenthail-<tag>-darwin-arm64.tar.gz` and its `install.sh`) also updates itself. `agenthail update` treats a macOS build as an archive install when its version is exactly a release tag and its folder holds the release's `Agenthail.app` and `sidecar.py`. A build made from source with `./install.sh` carries a `git describe` version, so it stays a source install. The updater:

- downloads the matching darwin archive and its checksum and verifies the checksum;
- runs the downloaded `agenthail version --json` and requires the release tag;
- requires the downloaded binary and `Agenthail.app` to pass `codesign --verify --strict` and to be signed by the same Apple team as the installed binary, and refuses an install whose signature does not verify or names no team (an ad hoc signed build);
- keeps a copy of the current install folder;
- runs the archive's own `install.sh` with `AGENTHAIL_DATA_DIR` set to the current install's folder and `AGENTHAIL_INSTALL_DIR` set to the folder of the `agenthail` command that runs it, so the command stays where the person put it.

That installer stages the new folder and stops and reinstalls the supervised daemon. If the installer fails at any step, or the daemon was running and the new one does not answer, the updater restores the copy and the command and restarts the previous daemon. `agenthail doctor` prints the install kind (`package`, `homebrew`, `archive` or `source`), and `--json` reports it as `install`.

## Uninstall

```bash
sudo agenthail-uninstall
```

This removes the application, package payload, launchd service, login item, command launchers, package receipt, Agenthail-managed skill links, and Agenthail's MCP server in each Claude config root. It preserves `~/.agenthail` by default. Use `sudo agenthail-uninstall --purge-data` to remove local registry, queue, history, logs, and dashboard configuration too.

A Homebrew install runs nothing on `brew uninstall`, so run `agenthail mcp uninstall` first; otherwise Claude shows a failed `agenthail` MCP server at every start, and `agenthail doctor` names the missing command.
