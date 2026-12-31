# Build Cadence on a Mac

The source of the Xcode project is [project.yml](project.yml). It defines an iOS 17 app, a watchOS 10 companion with independent playback and a Watch widget extension (`ResumeWidget`). `CadenceKit` is a local Swift package using GRDB 7.x. The iPhone target pins Readium 3.5.0.

## First compile without signing

Install a current Xcode with iOS and watchOS SDKs and simulator runtimes. Select that Xcode for command-line builds. Install XcodeGen, for example with `brew install xcodegen`. From the project root, inspect available simulators and run:

```sh
xcrun simctl list devices available
CADENCE_SIMULATOR='platform=iOS Simulator,name=iPhone 18 Pro' ./scripts/check-apple.sh
```

Leave `CADENCE_SIMULATOR` unset to select the first available iPhone. The script generates `Cadence.xcodeproj`, builds both schemes for generic simulators, verifies the built bundle layout (`Cadence.app/Watch/CadenceWatch.app`, `ResumeWidget.appex`, `UIBackgroundModes: [audio]`, and absence of `WKBackgroundModes`), and runs the `CadenceKit` tests on the chosen simulator. It does not archive or submit. Keep persistent project changes in [project.yml](project.yml); generated projects, plists and entitlements are ignored.

### Verified on macOS (December 22, 2026)

Verified via `./scripts/check-mac.sh` on macOS with **Xcode 27.3**, **iOS 27.2 Simulator** (`iPhone 18 Pro`), **watchOS 27.3 Simulator** (`Apple Watch Series 12 (42mm)`), **XcodeGen 2.49.1**, **GRDB 7.12.1** and **Readium 3.5.0**:

- Both `Cadence` (iOS) and `CadenceWatch` (watchOS + embedded `ResumeWidget`) compiled cleanly without signing.
- Built bundle inspection passed: `Cadence.app/Watch/CadenceWatch.app`, `CadenceWatch.app/PlugIns/ResumeWidget.appex`, `UIBackgroundModes = [audio]` on both apps, and no `WKBackgroundModes` on Watch.
- All 7 `CadenceKit` unit tests passed on iOS Simulator (and in Swift 6.2 on Linux via `./scripts/check-swift-linux.sh`).
- All 5 iPhone UI journeys (`CadenceUITests`) and the Watch UI journey (`CadenceWatchUITests`) passed against the loopback fixture library, with screenshots inspected against [docs/mockups/INDEX.md](../docs/mockups/INDEX.md).

Issues found and fixed during Mac simulator testing:
- **EPUB & PDF passive opens (`EPUBReader.swift`, `Readers.swift`):** Readium 3.5.0 emits multiple `locationDidChange` events during initial layout; added a non-blocking `TouchObserver` gesture recognizer so passive opens never overwrite the saved sentence or playback offset on EPUB or PDF.
- **PDF initial page framing (`Readers.swift`):** switched initial jump from `PDFView.go(to:rect, on:page)` (which scrolled only enough to peek page 2 at the bottom edge) to `PDFDestination` targeting just above the active sentence so the target page fills the viewport and updates `currentPage` accurately.
- **Details button contrast (`CadenceApp.swift`):** added `.foregroundStyle(.black)` to `.borderedProminent` buttons inside `List` (`Listen`, `Download book`) so their SF Symbols remain clearly legible on the orange fill instead of disappearing into the accent tint.
- **Reading mode status bar (`Session.swift`):** added `.preferredColorScheme(...)` alongside `.environment(\.colorScheme, ...)` so the iOS status bar renders dark on Sepia and Light reading paper.
- **Watch rewind button ambiguity (`WatchApp.swift`, `CadenceWatchUITests.swift`):** gave the 15-second skip buttons distinct labels (`Back 15 seconds`, `Forward 15 seconds`) and accessibility identifiers (`skipBack`, `skipForward`) so they never collide with watchOS's NavigationBar `"Back"` button.
- **iOS 27 slider thumb geometry (`CadenceUITests.swift`):** updated `testPlayPauseSeekAndSkip` to exercise both backward (`0.2`) and forward (`0.5`) seeks with tolerance for iOS 27's wider pill slider thumb.

## Signing and setup

- Select your Apple development team for `Cadence`, `CadenceWatch` and `ResumeWidget`. If the proposed bundle IDs are unavailable, change all three together in `project.yml`, including `WKCompanionAppBundleIdentifier`. Use a Watch ID under the phone ID and an extension ID under the Watch ID.
- Register the app group `group.dev.christophermeyer.cadence` on the Watch and widget targets. If you change it, also update `Player.swift` and `Resume.swift`. The group holds only the resume label and progress.
- The production API host and download origin check are defined in `CadenceKit/Endpoint.swift`. The iPhone settings label shows the same host. To change it, update both and configure the matching Cloudflare Access application. Use HTTPS. No speech credentials exist on clients.
- On an installed phone build, open Settings, enter the Access client ID and secret and save. Verify the library loads. Open the paired Watch app and verify that WatchConnectivity delivers the credential. The phone is required for initial setup; later Watch downloads and playback run independently.

## Device checks before distribution

Simulator cannot replace real hardware for several paths. Before distribution, test on physical iPhone + Apple Watch with a disposable test book:

- **WatchConnectivity delivery:** Simulator does not implement `WCSession.transferUserInfo(_:)`. Verify real credential delivery and paired position relay on hardware.
- **Interrupted downloads & production range streaming:** interrupt an audio download with airplane mode and force-quit during a second download; confirm resume works cleanly over the live Cloudflare Access / tunnel path.
- **Audio routes & lock screen:** Bluetooth / AirPods removal, headset play/pause/skip controls, phone calls, lock-screen Now Playing artwork/chapters, background playback and battery usage.
- **Watch complications & small screens:** add both rectangular and circular `ResumeWidget` complications, tap to resume after terminating the app, and inspect layout on smaller Watch cases.
- **Long-form reading:** test multi-spine EPUBs, large PDFs, reflow, transcript scrolling (`Jump to playing`) and keyboard / Dynamic Type sizes.

## Driving simulators from Linux

The [Linux runner](../scripts/check-mac.sh) keeps editing and orchestration on Linux. It streams a reviewed local Git snapshot (`git archive HEAD`) into a private temporary directory (`~/CadenceRuns/run.XXXXXXXX`) on the Mac, runs Xcode builds and UI tests against a loopback fixture library on port `38129`, pulls logs, result summaries and screenshots back to Linux (outside Git, under `/tmp/cadence-mac-reports` or `$CADENCE_MAC_REPORTS_DIR`), and removes only the run's own Mac snapshot, report bundle and simulators it booted. No GitHub push, Access token, VPS or TestFlight setup is needed.

### One-time setup

1. On the Mac, open Xcode once and install XcodeGen (`brew install xcodegen`). Check `xcodebuild -version`, `xcodegen --version`, `xcrun simctl list runtimes` and `xcrun simctl list pairs`. Install missing simulator runtimes if needed (for example `xcodebuild -downloadPlatform watchOS`) and ensure an active paired iPhone + Watch simulator exists. Keep a desktop session logged in and awake.
2. Enable Remote Login on the Mac for the target user and verify the SSH host key fingerprint over Tailscale. Keep private keys on their own devices and keep SSH usernames and IP addresses out of Git.
3. Unlock the SSH key on Linux (`ssh-add`) and confirm `ssh -o BatchMode=yes user@mac-host 'export PATH=/opt/homebrew/bin:/usr/local/bin:$PATH; xcodebuild -version; xcodegen --version'` succeeds.

### Running the tests

From a clean Linux checkout (or pass `CADENCE_ALLOW_DIRTY=1` to test committed `HEAD` only):

```sh
(cd web && npm ci)
./scripts/verify.sh
./scripts/check-mac.sh user@mac-host
```

The runner starts [four synthetic books](../scripts/simulator-library.mjs) in an empty temporary directory on Linux (using generated tones and seeded checkpoints—zero external network calls) and opens an SSH reverse forward bound strictly to Mac loopback `127.0.0.1:38129`.

| Journey | Assertions |
| --- | --- |
| iPhone library | Download a whole Markdown book, inspect chapters, verify the downloaded indicator and capture library/detail screenshots. |
| iPhone player | Seek backward and forward, play, pause, skip ±15 seconds and verify elapsed/remaining time. |
| iPhone reader | Select a named sentence, switch modes, verify active text on screen and unchanged saved position; repeat across Markdown, EPUB (`Tides` section), PDF (`2/3` page) and TXT. |
| iPhone recovery | Bookmark, relaunch offline, resume, delete bookmark offline and reconnect with the pending deletion winning over server state. |
| Watch | Download a companion recording and text-free timeline, skip/play/pause, relaunch offline and verify local resumption and playback. |

To select a specific pair explicitly, set `CADENCE_PHONE_UDID` and `CADENCE_WATCH_UDID` before calling `./scripts/check-mac.sh`.

## Internal TestFlight delivery

The [release script](../scripts/testflight.sh) is completely separate from every build check. Keep Apple developer credentials and signing on the Mac:

1. After explicit approval to sign a release, set `CADENCE_TEAM_ID` in the Mac shell and choose a positive integer build number. Run `./scripts/testflight.sh archive <build>` to build a signed Release archive and verify matching versions, signatures and team ID across `Cadence`, `CadenceWatch` and `ResumeWidget`.
2. Only after separate upload approval, run `./scripts/testflight.sh upload <build>` for internal TestFlight upload only. This script never submits to public App Review. Real archiving and upload remain untested until an authorized Mac release session.
