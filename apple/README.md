# Build Cadence on a Mac

The source of the Xcode project is [project.yml](project.yml). It defines an iOS 17 app, a watchOS 10 companion with independent playback and a Watch widget extension. CadenceKit is a local Swift package using GRDB. The iPhone target pins Readium 3.5.0. Dependencies must resolve on the Mac. Linux validation used a Swift container. Xcode, Apple SDKs, simulators and signing still require a Mac.

## First compile without signing

Install a current Xcode with iOS and watchOS SDKs and simulator runtimes. Select that Xcode for command-line builds. Install XcodeGen, for example with `brew install xcodegen`. From the project root, inspect available simulators and run

```sh
xcrun simctl list devices available
CADENCE_SIMULATOR='platform=iOS Simulator,name=iPhone 16' ./scripts/check-apple.sh
```

Use a name available on your Mac or leave CADENCE_SIMULATOR unset to select the first available iPhone. The script generates Cadence.xcodeproj, builds both schemes for generic simulators and runs the CadenceKit tests on the chosen simulator. It does not archive or submit. To generate only, run `cd apple && xcodegen generate && open Cadence.xcodeproj`. Keep persistent project changes in the YAML. Generated projects, plists and entitlements are ignored.

Start by resolving compiler and SDK diagnostics. In particular check the Readium imports, publication opening and locator preferences, the GRDB package's supported platforms, the Watch audio APIs, and the embedded Watch app and extension. Inspect the built phone app for Watch/CadenceWatch.app and the Watch app for the widget under PlugIns. Verify the generated asset catalogs and background audio capabilities for both devices.

CadenceKit asks for GRDB 7.0.0 or later within major version 7. Current 7.x releases declare Swift tools 6.1, so use Xcode 16.3 or later. Readium is pinned to 3.5.0. Both targets compile in the Swift 5 language mode.

### What the Linux review covered

The Linux review included these checks. The [Linux script](../scripts/check-swift-linux.sh) repeats the first two.

- `swiftc -parse` from Swift 6.2.4 on every Swift file.
- Seven portable CadenceKit tests covering timeline lookup, untimed bookmarks, background callback order, book decoding, sync ordering, an offline Watch pause and isolation of simulator requests.
- Every Readium call in EPUBReader.swift, compared with the 3.5.0 source. That covers the opener, parser, asset retriever, `FileURL`, `GCDHTTPServer`, `Locator(json:)`, `EPUBPreferences` argument order and the navigator delegate.
- The watchOS availability of the MediaPlayer, AVFAudio, WatchKit and SwiftUI calls, checked against Apple's documentation.
- The XcodeGen embedding rules.

The changes addressed these issues.

- Multi-variable `@State` declarations, which do not compile.
- The Watch background audio key. It must be `UIBackgroundModes: [audio]`, because `WKBackgroundModes` has no audio value.
- A nonstandard Watch embed phase.
- A flush requested during a running sync was dropped.
- Any non-200 response was reported as a bad Access token.
- Resume data was lost when the system cancelled a transfer.
- A retried transfer failed if an overlapping copy existed.
- Scrubbing wrote a position for every slider movement.
- The PDF reader stayed blank when the start sentence had no anchor.
- An early bookmark could select the right sentence but start playback at the beginning of a book.
- A background session could finish before the app received its system completion handler.

### Mac checks still required

- **Type checking.** Run a full build of both schemes. SwiftUI, UIKit, WatchKit, PDFKit, WebKit, GRDB and Readium code was parsed but never type-checked. Review the concurrency warnings before any move to Swift 6. For example, the MPMediaItemArtwork handler runs off the main thread.
- **Bundle layout.** Confirm the generated project has an "Embed Watch Content" phase that puts CadenceWatch.app under Cadence.app/Watch. ResumeWidget.appex should be under CadenceWatch.app/PlugIns. The built Watch Info.plist should contain UIBackgroundModes audio and no WKBackgroundModes.
- **EPUB reading.** Open an EPUB through the local GCDWebServer, which uses local-network ATS. Confirm that the initial locator lands near the active sentence, and that theme, typeface, size and margins apply. Paging should move the sentence without a jump on the first passive location.
- **Interrupted downloads.** Interrupt an audio download by turning on airplane mode, then force-quit during a second download. After relaunch, the book should offer a retry, resume and play to the end. Cadence serves audio without HTTP compression. Check that resumed bytes match a full download through the production network path.
- **Scrubbing.** Drag the Listening slider. It should seek continuously and record one position when released.
- **Transcript scrolling.** On iOS 18 and later, confirm that the transcript's simultaneous drag gesture still lets sentences respond to taps, and shows Jump to playing after a manual scroll.
- **Small Watch screens.** Check that the Watch player page fits on 41 mm and smaller screens with the navigation bar, cover, transport and speed and sleep controls.
- **Watch background completion.** Confirm that the background download refresh task completes when `urlSessionDidFinishEvents` arrives before or after `handle(_:)`.

## Signing and setup

- Select your Apple development team for Cadence, CadenceWatch and ResumeWidget. If the proposed bundle IDs are unavailable, change all three together in project.yml, including WKCompanionAppBundleIdentifier. Use a Watch ID under the phone ID and an extension ID under the Watch ID.
- Register the app group `group.dev.christophermeyer.cadence` on the Watch and widget targets. If you change it, also update Player.swift and Resume.swift. The group holds only the resume label and progress.
- The production API host and download origin check are defined in CadenceKit/Endpoint.swift. The iPhone settings label shows the same host. To change it, update both and configure the matching Access application. Use HTTPS. Provider keys stay on the server.
- On an installed phone build, open Settings, enter the Access client ID and secret and save. Verify the library loads. Open the paired Watch app and verify that WatchConnectivity delivers the credential. The phone is required for initial setup. Later Watch downloads and playback can run independently.

## Device checks before distribution

Use a disposable test book. Exercise file downloads with the screen locked, a failed transfer and retry, offline launch, removal and re-download. Compare the [mockups](../docs/mockups/INDEX.md) on a small phone and Watch. Check the keyboard, large text, short screens, long titles, missing covers and both orientations where supported.

Play through Bluetooth, press the headset controls, lock the phone, receive a call, disconnect Bluetooth and resume. Verify elapsed time, cover, chapter and skip buttons on Now Playing. Try sentence changes between chapters and pause at chapter end. Check EPUB navigation across spine documents, PDF page and outline jumps, reflow, and HTML bookmarks after font changes.

On Watch, swipe between the player, system Now Playing for volume, and chapters. Test a direct download without the phone nearby. After downloading, disconnect networking and play. Test both standalone sync and paired relay. Add each complication family, then tap to resume after terminating the app. Confirm divergent positions do not replace one another just from opening a screen.

## Driving simulators from Linux

The [Linux runner](../scripts/check-mac.sh) keeps the agent session on Linux. It uses GitHub as the source, checks out the same commit in `~/code/cadence` on the Mac, and runs Xcode there. Only the disposable test library travels over the SSH reverse forward. No Access token, service account, provider keys, VPS or TestFlight setup is needed.

### One-time setup

1. On the Mac, open Xcode once and install XcodeGen. Check `xcodebuild -version`, `xcodegen --version`, `xcrun simctl list runtimes` and `xcrun simctl list pairs`. Install missing platforms in Xcode Settings → Components or use [Apple's command-line download](https://developer.apple.com/documentation/Xcode/downloading-and-installing-additional-xcode-components), for example `xcodebuild -downloadPlatform watchOS`. Create a paired iPhone and Watch simulator set in Xcode. Keep a desktop session logged in. With power connected and the lid open, `caffeinate -i` helps prevent idle sleep.
2. On the Mac, allow the intended user under [Remote Login](https://support.apple.com/guide/mac-help/allow-a-remote-computer-to-access-your-mac-mchlp1066/mac) in System Settings → General → Sharing. Run `whoami` for the short username and `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` for the host fingerprint. Keep the private keys on their own devices.
3. On Linux, get the Mac name from `tailscale status`. Use SSH over Tailscale. When connecting for the first time, compare the fingerprint with the Mac output. If Mac password login is allowed, use `ssh-copy-id -i ~/.ssh/id_ed25519.pub username@mac-host` and authenticate in the terminal. Otherwise paste the **public** line from `cat ~/.ssh/id_ed25519.pub` into `~/.ssh/authorized_keys` in the Mac account. Set directory permissions to 700 and file permissions to 600.
4. Unlock an encrypted SSH key locally with `ssh-add -t 4h ~/.ssh/id_ed25519`. If the shell has no agent but the SSH config specifies one, use the same socket as `ssh -G username@mac-host | grep '^identityagent '`. Verify `ssh -o BatchMode=yes username@mac-host 'id -un; xcodebuild -version'` succeeds before starting the long run.

### Running the tests

From Linux, install the [prerequisites](../README.md#try-it-on-linux). Start from a clean checkout of the revision already pushed to `origin/main`.

```sh
(cd web && npm ci)
./scripts/verify.sh
./scripts/check-mac.sh username@mac-host
```

The runner clones the public repo if missing. It stops if the destination is an unexpected repository, has tracked edits, is on another branch or needs a non-fast-forward update. It checks the exact revision and runs [check-apple.sh](../scripts/check-apple.sh) on the Mac. It then starts [four synthetic books](../scripts/simulator-library.mjs) in an empty temporary directory on Linux. Generated tones and cached transcripts exercise both narration routes without any external speech call. The SSH forward only listens on Mac loopback port 38129. An existing listener causes a failure. The server and temporary library are removed on exit.

The [UI runner](../scripts/test-apple-ui.sh) boots the first active simulator pair and runs each scheme separately. It attempts both suites and reports failure if either fails. Result bundles and exported screenshots stay in a fresh directory under `~/Library/Logs/Cadence` on the Mac. Inspect the printed path in Xcode or copy it back with `scp -r`. Keep results outside the public repo. The runner does not erase simulators, change pairing, sign a device archive or contact App Store Connect.

| Journey | Assertions |
| --- | --- |
| iPhone library | Download a whole Markdown book, inspect chapters and verify its downloaded indicator. |
| iPhone player | Seek, play, pause, skip in both directions and check elapsed time. |
| iPhone reader | Select a named sentence, switch modes, check that text is on screen, then check the saved position. Repeat across formats, checking the PDF page and EPUB section. |
| iPhone recovery | Bookmark, relaunch with a simulated disconnection, resume, delete the bookmark offline and relaunch with the service available. |
| Watch | Download a recording and timeline, play, pause and seek. Relaunch with a simulated disconnection and verify local resumption and playback. |

The test launch environment selects port 38129 only in a Debug simulator build. The address is fixed to localhost. The test library has its own disk directory, transfer identifier and resume preference. Each new test resets only this synthetic library. Relaunches inside a test preserve it. Test mode never reads or sends Access credentials and keeps WatchConnectivity separate. Disconnection is simulated in the app's transport, without changing the Mac's network. These are implemented journeys. See [the handoff](../HANDOFF.md) for which tests have actually run.

If the SSH session cannot drive Simulator, keep the Linux test server running with `node scripts/simulator-library.mjs`. In another Linux terminal run `ssh -N -o ExitOnForwardFailure=yes -R 127.0.0.1:38129:127.0.0.1:38129 username@mac-host`. Use Terminal or Herdr in the logged-in Mac session to run `cd ~/code/cadence && ./scripts/test-apple-ui.sh`. To select a pair explicitly, set `CADENCE_PHONE_UDID` and `CADENCE_WATCH_UDID` in that terminal. Stop the forward and server after testing.

Check [WatchConnectivity user-info transfers](https://developer.apple.com/documentation/watchconnectivity/wcsession/transferuserinfo%28_%3A%29) on real hardware. Simulator does not implement this delivery path. Real audio routing, lock-screen controls, Watch complications, AirPods removal, cellular handoff, background behavior and battery use remain device checks.

## Internal TestFlight delivery

The [release script](../scripts/testflight.sh) is separate from every build check. Use a current Xcode supported for [App Store Connect delivery](https://developer.apple.com/help/app-store-connect/manage-builds/upload-builds/). Keep the developer account, signing credentials and upload authorization on the Mac. Complete the signing setup above, [create the app record](https://developer.apple.com/help/app-store-connect/create-an-app-record/add-a-new-app/) and configure an [internal testing group](https://developer.apple.com/help/app-store-connect/test-a-beta-version/add-internal-testers/) under App Store Connect → Apps → Cadence → TestFlight. Turn on automatic distribution for that group if wanted.

1. After approval to sign a release, set `CADENCE_TEAM_ID` in the Mac shell and choose a new positive integer build number. From the repo root, `./scripts/testflight.sh archive 24` creates a signed Release archive for build 24 with automatic provisioning. This can contact Apple. The script refuses to overwrite an existing archive folder.
2. Inspect `~/Library/Developer/Cadence/Archives/24/Cadence.xcarchive` on the Mac. The script checks the phone app, embedded Watch app and embedded widget for matching versions, valid signatures and the expected team.
3. Only after separate upload approval, `./scripts/testflight.sh upload 24` rechecks that archive and invokes the App Store Connect export with destination upload and internal testing only. Apple processing and compliance prompts can still require attention. This script does not submit the app for public review.

Keep the build number consistent between the two commands. The shell workflow was exercised with simulated tools on Linux. The first real archive and upload need an authorized Mac release session.
