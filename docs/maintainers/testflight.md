# TestFlight releases and operations

Use this runbook to release the iPhone app, manage internal tester access, and diagnose delivery failures. The [Release workflow](../../.github/workflows/release.yml) builds and uploads the app. The separate [TestFlight management workflow](../../.github/workflows/testflight.yml) operates on existing builds and testers without publishing a Mac release or deploying the relay.

## Release a build

Pushing a `v*` tag triggers Release. CI runs on pull requests and never uploads an IPA. Release also supports manual dispatch with a version:

```sh
# GH_TOKEN must allow running workflows in the repository.
# Replace this example with the intended new release version.
gh workflow run release.yml --repo zm2231/agenthail --ref main -f version=v0.2.22
```

Release ships the Mac, Linux and iPhone apps from one commit, but the iPhone app goes out on its own. The `testflight` job uploads the IPA and verifies internal availability once the iPhone build and its checks pass. The `publish` job does not wait for it: once the Mac and Linux builds and the source tests have passed, it creates a draft GitHub release, deploys the relay, and publishes the GitHub release.

A failed iPhone build or upload leaves the published release as it is. It turns the run red and opens the issue `The iPhone app of a release did not reach TestFlight`, assigned to the repository owner, or comments on it if it is open. The next release whose iPhone app arrives closes it. To try again, rerun the run's failed jobs. Releases run one at a time, so a second release also waits for the first one's iPhone app.

Use the management workflow for TestFlight-only operations. See [push notification service](push-relay.md) for relay credentials and deployment behavior.

When a release ships the Swift app, nothing goes to TestFlight until the iOS suite (the `ios` job of the [iOS workflow](../../.github/workflows/ios.yml): unit tests and the smoke and main UI tiers) has passed on code with the release commit's iOS inputs. [`scripts/ios-inputs.sh list`](../../scripts/ios-inputs.sh) defines those inputs; the list includes the scripts and workflow that define and check them.

The release's `ios-proof` job finds the last first-parent commit at or before the release commit that changed an iOS input. It checks that the inputs are identical from there to the release commit. Then it looks for an iOS run for a push of that commit that passed, with its `ios` job passing too. A run that a later push cancelled proves nothing, even if its `ios` job had already passed.

- **A run is found:** that run proves the release, and the job summary names the commit and the run.
- **No run is found:** a later push to main can cancel an earlier iOS run, and the iOS workflow skips pushes that change no iOS input, so a passing run may not exist. In that case the release runs the iOS suite itself at the release commit, and the summary links to that run.

If neither passes, the app is not uploaded. The job summary explains why under "iPhone app not uploaded". Fix iOS on main and release again, or rerun the workflow's failed jobs.

The marketing version comes from the release tag or dispatch input. The iOS build number comes from the Release workflow's `github.run_number`. Read both from the release run or App Store Connect; a management workflow's run number is unrelated to the app build number.

Successful upload or `processingState: VALID` alone does not establish tester access. The release gate requires:

- The exact bundle ID, iOS platform, marketing version, and build number.
- A valid, unexpired processed build.
- The configured group belonging to that app, being internal, and having automatic distribution enabled.
- At least one tester and the exact build assigned to that group.
- Internal state `READY_FOR_BETA_TESTING` or `IN_BETA_TESTING`.

[The gate implementation](../../push-relay/scripts/wait-testflight-build.mjs) shares a default 30-minute wait budget across processing and internal readiness. Missing compliance, invalid processing, expiry, or a failed readiness check fails the `testflight` job. Upload and publication are separate: a release whose Mac package fails can still have uploaded a build. Inspect the exact build before rerunning a release; rerunning the same GitHub run reuses its build number.

## App, group, and credentials

Initial setup verified September 11, 2026:

| Setting | Value |
| --- | --- |
| App | Agenthail, App Store Connect ID `6791675903` |
| `AGENTHAIL_IOS_BUNDLE_ID` | `com.agenthail.ios` |
| Internal group | Agenthail Internal |
| `AGENTHAIL_TESTFLIGHT_GROUP_ID` | `a6f1cf13-5a4e-42bc-b5c0-3d73d7d9e0cf` |

These identifiers are configuration, not credentials. Check current GitHub repository variables before changing or recreating the group.

The management workflow uses these repository secrets:

| Secret | Purpose |
| --- | --- |
| `APPLE_NOTARY_KEY_BASE64` | Base64-encoded App Store Connect `.p8` private key |
| `APPLE_NOTARY_KEY_ID` | API key identifier |
| `APPLE_NOTARY_ISSUER_ID` | API issuer UUID; do not substitute a team ID |

Despite the `NOTARY` names, these credentials are also used for App Store Connect. They are distinct from the APNs notification key. Keep private keys out of the repository and logs. The workflow creates short-lived JWTs in the runner; operators do not need the Apple private key locally when dispatching through GitHub.

The iOS archive additionally needs `APPLE_TEAM_ID`, `APPLE_IOS_SIGNING_IDENTITIES_P12_BASE64`, `APPLE_IOS_SIGNING_IDENTITIES_P12_PASSWORD`, `APPLE_IOS_PROVISIONING_PROFILE_BASE64`, and `APPLE_IOS_NOTIFICATION_SERVICE_PROVISIONING_PROFILE_BASE64`. The combined release also needs its Mac signing and relay configuration; the [release workflow](../../.github/workflows/release.yml) is the authoritative list. After rotating credentials, run a read-only management status check. Signing/profile changes also require archive validation; a status check cannot validate signing assets.

The app embeds a notification service, `<bundle ID>.NotificationService`. The app and the service share the keychain group `<team ID>.<bundle ID>.shared`, which holds only the paired computer's address and token.

The archive is signed automatically for development. The App Store export signs manually with two App Store distribution profiles, one per bundle, because the App Store Connect key cannot create distribution profiles through cloud signing:

| Secret | Profile |
| --- | --- |
| `APPLE_IOS_PROVISIONING_PROFILE_BASE64` | App Store profile for `<bundle ID>` |
| `APPLE_IOS_NOTIFICATION_SERVICE_PROVISIONING_PROFILE_BASE64` | App Store profile for `<bundle ID>.NotificationService` |

Both must be created manually in Certificates, Identifiers & Profiles; a profile Xcode manages (named `iOS Team Store Provisioning Profile: …`) is refused by a manual export. To create the service's profile, register the App ID `<bundle ID>.NotificationService`, then create an App Store distribution profile for it with the same Apple Distribution certificate as the app's profile. Store the downloaded `.mobileprovision` base64-encoded in the secret. Renew both profiles together when the certificate is replaced.

[`scripts/ios-sign.sh`](../../scripts/ios-sign.sh) imports the signing identities and both profiles, and refuses a profile managed by Xcode, one for the wrong team or bundle, one that lists devices or allows debugging, one without the team's keychain groups, an expired one, or one that does not include the Apple Distribution certificate. It then archives, exports with each bundle mapped to its profile, and verifies both bundles' identifiers and entitlements. Release runs it before uploading, and the `ios-release` pull request check runs it without uploading, so a signing or provisioning mismatch fails the pull request first.

## Choose which iPhone app a release ships

The repository variable `AGENTHAIL_IOS_APP` picks the iPhone app a release builds, checks and uploads. Both use the same bundle ID, TestFlight group, version and build number, so either one installs over the other.

| Value | App | What must pass before the upload |
| --- | --- | --- |
| `swift`, or not set | The Swift app in `native/` | The iOS archive and the iOS suite described above |
| `rune` | The Rust app in `bake/app` | The [iPhone app workflow](../../.github/workflows/iphone-app.yml): signing, App Store Connect validation, and a passed run of its tests and of a launch on an iPhone and an iPad simulator, from CI or in the release |

A release of the Rust app makes one iPhone build, the signed one. A push to `main` that changes the app builds it for the simulator and opens it on an iPhone and an iPad, and CI on `main` runs its tests. The release's `proof` job (`scripts/release-iphone-proof.sh`) looks for both: the CI run of the last commit that changed a path in `scripts/app-inputs.txt`, or the pull request run that passed on the same code when CI on `main` skipped the tests for it, and the iPhone app run of the last commit that changed a path the workflow's `push` trigger names. It waits up to 50 minutes in all for runs that are still going. When a run is missing, failed or still going after that, or GitHub doesn't answer, the release makes that check itself. The upload needs a pass for both. `scripts/test-release-iphone-proof.sh` checks these decisions against a stub `gh`.

Any other value stops the release. To go back, set the variable to `swift` or delete it, then release again: TestFlight offers the highest build number, so a new Swift build replaces the Rust one. A tester can also install an earlier build from the app's page in TestFlight. Paired computers are kept in both directions.

[`scripts/iphone-app.sh`](../../scripts/iphone-app.sh) builds and signs the Rust app with the same signing identity and both profiles. Its notification service only confirms to the paired computer that an alert arrived; it changes nothing in the alert. The app also carries the WebRTC framework for calls, which the script downloads at a pinned version, checks against a pinned checksum and signs with the app. The app's profile must allow production notifications and App Attest, which the push relay uses to confirm that a registration comes from this app. The same workflow runs on pull requests that change a path `scripts/iphone-inputs.txt` names, and on any other pull request that changes `bake/` once it carries the `full-ci` label or is a merge train: it signs and validates with App Store Connect but never uploads, and pull requests from forks are built without signing. It builds on GitHub's `xcode-27` runner, and `verify` refuses an app or a notification service that wasn't built with the iOS 27.1 SDK or later: an unfolded iPhone Duo shows an app linked with an older one at phone size, with black sides. App Store Connect itself requires the iOS 27 SDK from April 2027. Each run keeps the build's symbols as the `agenthail-ios-dsyms` artifact, for 90 days on a release, to read a crash report from that exact build.

## Check an update over the previous app

Do this before releasing any iPhone build that changes how the app launches or handles windows, and whenever `AGENTHAIL_IOS_APP` changes. A fresh install does not cover it: iOS keeps each window, and the name of the code that handled it, when one build replaces another.

A simulator cannot run the TestFlight build, so build both versions for the simulator, each from a checkout of its own commit: the tag people have now, and the new one. Run the command for the app that commit ships:

```sh
# The Rust app. FAKETEAMID is the placeholder Xcode uses without a team; both apps need the same one to share a pairing.
# Debug assertions let this build pair with a scratch computer on this Mac; a release never has them.
APPLE_TEAM_ID=FAKETEAMID CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true \
  scripts/iphone-app.sh bundle simulator /path/to/Agenthail.app v0.0.0 1
codesign --force --sign - /path/to/Agenthail.app
# The Swift app, left in /path/to/dd/Build/Products/Debug-iphonesimulator/Agenthail.app.
xcodebuild build -project native/Agenthail.xcodeproj -scheme AgenthailIOS -configuration Debug \
  -destination "platform=iOS Simulator,id=<simulator>" -derivedDataPath /path/to/dd \
  CODE_SIGN_IDENTITY=- CODE_SIGN_STYLE=Manual DEVELOPMENT_TEAM= PROVISIONING_PROFILE_SPECIFIER=
```

Use a simulator on the newest iOS version, and a folding iPhone too. Pair only with a scratch computer from the [live harness](ios-live-harness.md). The Swift app accepts its link only when launched with `--live-test-loopback`; leave that argument out of every later launch, because the Swift app forgets its pairings when it starts with it.

1. Install the version people have now with `xcrun simctl install`, open it, pair it, and leave it for another app. Do not delete it.
2. Install the new version over it and open it. Look at the first screen: it must draw and still be paired.
3. Leave it for the Home Screen, then check that it is still running. A window handled by the wrong code can fail only when the app is left.
4. Open it again, look again, and leave it again. Also try the app switcher and locking the screen, and folding and unfolding on a folding iPhone.
5. Install the earlier version back over it and open it, then install the new one again. Both must open, and the pairing must still be there.

One pass is not proof: the same two builds have passed on a simulator and later failed on it with the same steps. Repeat steps 1 to 4 several times, and on a second, freshly erased simulator.

## Device acceptance for notification answers

A release that changes request notifications, the notification service or the relay is accepted on a physical iPhone after the relay deploys, alongside the physical voice check. On the TestFlight build, with the phone locked, answer from the notification:

- a tool approval with **Allow** or **Deny**, and another with **Deny with message…** and a typed reason;
- a single question with one of its options, and another with **Reply…** and a typed answer;
- a question with four options, after confirming the expanded notification shows all four options and **Reply…**;
- a typed reply while the Mac is unreachable, after confirming the failure notification repeats what you typed;
- a request with two questions, after confirming the alert shows the first question and opening it shows the request in the session.

Record the build, that each alert showed what was asked, and that the session continued with that answer, with the typed text for a reply.

## Set up internal access

1. Open Agenthail → TestFlight in App Store Connect using the intended Apple team.
2. Create an internal group with **Enable automatic distribution** selected. The configured group currently shows **Automatic for Xcode Builds** in Settings. If a replacement group is needed, create it with the intended distribution setting and update the repository variable to its exact ID.
3. Add eligible existing App Store Connect users with access to this app. First-time account/user setup and role assignment happen in App Store Connect; the management script does not grant roles or create accounts.
4. Ensure the existing build appears in the group's Builds tab. Automatic distribution handles future uploads; use `assign-build` for an existing build when Apple permits assignment.
5. Have the tester accept the invitation in TestFlight using the intended Apple Account. Verify the installed version/build on the device or the tester's **Installed** entry in App Store Connect.

An existing tester must already be associated with this app for `invite-existing-tester` to resolve it. That action adds group membership; it does not bootstrap a new tester or guarantee an invitation resend. Use `resend-invitation` for an existing group member. See [Apple's internal tester instructions](https://developer.apple.com/help/app-store-connect/test-a-beta-version/add-internal-testers).

## Run management operations

Open [Actions → TestFlight management](https://github.com/zm2231/agenthail/actions/workflows/testflight.yml), choose **Run workflow**, use `main`, and supply the action's inputs. The same operations are available through GitHub CLI:

```sh
# GH_TOKEN must allow running workflows in the repository.
# Read-only overview.
gh workflow run testflight.yml --repo zm2231/agenthail --ref main -f action=status
# Exact readiness check; use the version/build you intend to inspect.
gh workflow run testflight.yml --repo zm2231/agenthail --ref main \
  -f action=status -f version=0.2.21 -f build=32
# Inspect the dispatched run, then view its result/logs using the returned ID.
gh run list --repo zm2231/agenthail --workflow testflight.yml --limit 5
gh run view RUN_ID --repo zm2231/agenthail --log
```

Dispatch acceptance only means GitHub queued the workflow. Check its completed result and output.

| Action | Required inputs | Effect |
| --- | --- | --- |
| `status` | None, or both `version` and `build` | Reports group configuration, counts, build states, and available invitation-state aggregates. Exact status waits through the release gate, then reads a fresh snapshot. |
| `assign-build` | `version`, `build` | Adds the exact existing build to the configured internal group. Already assigned is a no-op. |
| `invite-existing-tester` | `email` | Adds an existing app-associated tester to the group. Already assigned is a no-op. Ambiguous matches are rejected. |
| `resend-invitation` | `email` | Requests one email for an existing group member. Apple's `ALREADY_ACCEPTED` response is a successful no-op. |
| `remove-tester` | `email` | Removes membership in this group. Already absent is a no-op; this does not delete the Apple account or remove other group memberships. |
| `notes` | `version`, `build`, `notes`; optional `locale` | Creates or updates localized What to Test text, then reads it back. Locale defaults to `en-US`. |
| `expire-build` | `version`, `build` | Expires the selected build. Treat expiry as retirement, not a reversible pause; distribute another valid build when retiring one. |

For example, updating notes uses the same command with `-f action=notes -f version=0.2.21 -f build=32 -f locale=en-US -f notes='Test pairing and session timelines.'`. Tester actions use `-f email=tester@example.com`; substitute the intended tester. Run mutations individually and inspect the result before repeating them.

[The management script](../../push-relay/scripts/manage-testflight.mjs) also runs locally under Node.js with the same five environment variables listed above. CLI selectors use `--version`, `--build`, `--email`, `--locale`, and `--notes` instead of workflow inputs. It emits a JSON result on stdout and errors/progress on stderr. Its CLI additionally supports `remove-build --version VERSION --build BUILD`; that action is not exposed in the workflow dropdown.

Mutations issue one write and read back the resulting resource or membership. They do not blindly retry uncertain writes. Invitation acceptance and inbox delivery are distinct: `requested: true` confirms the API request, while `already: true, state: ACCEPTED` means Apple reports prior acceptance. Neither alone proves the latest build is installed.

Status JSON omits tester email addresses. GitHub dispatch inputs, step environment output, and some lookup errors can contain the supplied email; workflow logs are not an anonymous tester report. API keys and authorization headers must remain secret.

## Interpret status and recover failures

| Observation | Next step |
| --- | --- |
| `groupReady: true` without an exact build check | This confirms app/group identity and internal type. Check `autodistribution`, tester count, and an exact version/build before asserting delivery. |
| `invitationStates: {"UNKNOWN": ...}` | Apple did not supply that state. Do not interpret it as uninvited or uninstalled; inspect the tester in App Store Connect/TestFlight. |
| Upload valid but no build on the phone | Run exact status; check compliance, group membership, tester membership, and the phone's Apple Account. Refresh the UI and inspect the installed build number. |
| `MISSING_EXPORT_COMPLIANCE` | Review the app's encryption use and complete the applicable Apple declaration. Do not blindly choose an exemption for changed crypto behavior. |
| `401` or `403` | Check API key validity, issuer, role/app access, and the failing endpoint. An unsupported relationship operation can also return `403`; it does not necessarily mean the key needs broader permissions. |
| `400` naming filters or parameters | Check supported API query combinations. The script resolves group members through the group's tester endpoint and verifies app membership, avoiding combined tester-filter assumptions. |
| Duplicate tester records for one email | Identify the intended app and group. Resend/removal match within the configured group; remaining ambiguity stops the action. Do not choose the first record. |
| `ALREADY_ACCEPTED` on resend | Access was already accepted. The script reports a successful no-op; check TestFlight rather than repeatedly sending invitations. |
| Timeout, network error, or readback mismatch after a mutation | Inspect App Store Connect first. The write may have succeeded even when confirmation failed. |
| Build expired | Select or upload a different valid build; do not expect assignment or resending an invitation to revive it. |

The iOS app declares `ITSAppUsesNonExemptEncryption: false` in both [XcodeGen configuration](../../native/project.yml) and [Info.plist](../../native/iOS/Info.plist). Release verifies the value in the archived app. The declaration was based on the inspected Apple-provided networking/cryptography; reassess it if app encryption or linked libraries change. See [Apple's encryption guidance](https://developer.apple.com/documentation/security/complying-with-encryption-export-regulations).

Apple agreements, two-factor authentication, first-time account/role setup, external tester onboarding/review, public links, and App Store submission are outside this internal-group workflow. Complete those through the applicable Apple flow. No workflow here accepts agreements, grants privileges, or bypasses beta review.

## Symbolicate an iPhone crash report

Each Release run keeps `Agenthail-iOS-<version>-dSYMs.zip` for 90 days, as long as TestFlight keeps the build, in its `agenthail-ios-dsyms` artifact, after checking that the dSYMs' UUIDs match the app. In a JSON `.ips` report, the `usedImages` entry named `Agenthail` gives the binary's `uuid`, `arch` and load address `base`; each frame in that image gives its `imageIndex` (the entry's position in `usedImages`) and `imageOffset`. Download the artifact from the run of the report's version with `gh run download <run id> -n agenthail-ios-dsyms`, confirm `xcrun dwarfdump --uuid` prints the same UUID, and pass each frame's address, `base + imageOffset`:

```sh
atos -arch arm64 -o dSYMs/Agenthail.app.dSYM/Contents/Resources/DWARF/Agenthail -l <base> <base + imageOffset>...
```

## Verification and maintenance

After changing management scripts or workflows:

```sh
npm test --prefix push-relay
git diff --check
# After changing native metadata:
scripts/test-xcodegen-project.sh
```

Validate workflow YAML with `actionlint`, and build/archive the iOS app when changing signing or metadata. Then dispatch an exact read-only status check using the saved GitHub credentials. Unit tests exercise failed, ambiguous, duplicate, and uncertain responses; they cannot replace an Apple API check. Do not expire a live build or remove a real tester just to exercise a test.

Initial delivery receipts, September 11, 2026:

- [Release 0.2.21 / build 32](https://github.com/zm2231/agenthail/actions/runs/34582379701): completed upload and combined release.
- [Exact internal readiness](https://github.com/zm2231/agenthail/actions/runs/34653710399): automatic group, tester presence, exact build assignment, and `IN_BETA_TESTING` confirmed.
- [Release notes write/readback](https://github.com/zm2231/agenthail/actions/runs/34653091643): completed successfully.
- [Accepted invitation no-op](https://github.com/zm2231/agenthail/actions/runs/34653569420): Apple confirmed prior acceptance.

These are historical receipts, not a current health monitor. App Store Connect also displayed build 0.2.21 (32) installed on the tester's iPhone during setup. No new IPA was uploaded solely for the management changes; future releases carry the tracked encryption metadata declaration.
