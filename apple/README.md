# Build Cadence on a Mac

The source of the Xcode project is [project.yml](project.yml). It defines an iOS 17 app, a watchOS 10 companion with independent playback and a Watch widget extension. CadenceKit is a local Swift package using GRDB. The iPhone target pins Readium 3.5.0. Dependencies must resolve on the Mac. Linux validation used a Swift container. Xcode, Apple SDKs, simulators and signing still require a Mac.

## First compile without signing

Install a current Xcode with iOS and watchOS SDKs and simulator runtimes. Select that Xcode for command-line builds. Install XcodeGen, for example with `brew install xcodegen`. From the project root, inspect available simulators and run

```sh
xcrun simctl list devices available
CADENCE_SIMULATOR='platform=iOS Simulator,name=iPhone 16' ./scripts/check-apple.sh
```

Use a name available on your Mac. The script generates Cadence.xcodeproj, builds both schemes for generic simulators and runs the CadenceKit tests on the chosen simulator. It does not archive or submit. To generate only, run `cd apple && xcodegen generate && open Cadence.xcodeproj`. Keep persistent project changes in the YAML. Generated projects, plists and entitlements are ignored.

Start by resolving compiler and SDK diagnostics. In particular check the Readium imports, publication opening and locator preferences, the GRDB package's supported platforms, the Watch audio APIs, and the embedded Watch app and extension. Inspect the built phone app for Watch/CadenceWatch.app and the Watch app for the widget under PlugIns. Verify the generated asset catalogs and background audio capabilities for both devices.

CadenceKit asks for GRDB 7.0.0 or later within major version 7. Current 7.x releases declare Swift tools 6.1, so use Xcode 16.3 or later. Readium is pinned to 3.5.0. Both targets compile in the Swift 5 language mode.

### What the Linux review covered

The December 11–12 review included these checks. The [Linux script](../scripts/check-swift-linux.sh) repeats the first two.

- `swiftc -parse` from Swift 6.2.4 on every Swift file.
- Five portable CadenceKit tests against Models.swift, covering timeline lookup, text-only bookmarks after narration, background callback order, book decoding and sync ordering.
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
- The API host is fixed in CadenceKit/Network.swift and checked in Transfers.swift. The iPhone settings label shows the same host. To change it, update all three and configure the matching Access application. Use HTTPS. Provider keys stay on the server.
- On an installed phone build, open Settings, enter the Access client ID and secret and save. Verify the library loads. Open the paired Watch app and verify that WatchConnectivity delivers the credential. The phone is required for initial setup. Later Watch downloads and playback can run independently.

## Device checks before distribution

Use a disposable test book. Exercise file downloads with the screen locked, a failed transfer and retry, offline launch, removal and re-download. Compare the [mockups](../docs/mockups/INDEX.md) on a small phone and Watch. Check the keyboard, large text, short screens, long titles, missing covers and both orientations where supported.

Play through Bluetooth, press the headset controls, lock the phone, receive a call, disconnect Bluetooth and resume. Verify elapsed time, cover, chapter and skip buttons on Now Playing. Try sentence changes between chapters and pause at chapter end. Check EPUB navigation across spine documents, PDF page and outline jumps, reflow, and HTML bookmarks after font changes.

On Watch, swipe between the player, system Now Playing for volume, and chapters. Test a direct download without the phone nearby. After downloading, disconnect networking and play. Test both standalone sync and paired relay. Add each complication family, then tap to resume after terminating the app. Confirm divergent positions do not replace one another just from opening a screen.

When those checks pass, use the Cadence scheme, increase CURRENT_PROJECT_VERSION for all targets in project.yml, regenerate, and archive for a physical iOS destination. Inspect the embedded Watch app and widget in Organizer before validating and distributing to TestFlight. Distribution and refreshes remain manual.
