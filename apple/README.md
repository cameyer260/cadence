# Build Cadence on a Mac

The source of the Xcode project is [project.yml](project.yml). It defines an iOS 17 app, a watchOS 10 companion with independent playback and a Watch widget extension. CadenceKit is a local Swift package using GRDB. The iPhone target pins Readium 3.5.0. Dependencies must resolve on the Mac. The Linux build did not include Swift, Xcode, simulators or signing.

## First compile without signing

Install a current Xcode with iOS and watchOS SDKs and simulator runtimes. Select that Xcode for command-line builds. Install XcodeGen, for example with `brew install xcodegen`. From the project root, inspect available simulators and run

```sh
xcrun simctl list devices available
CADENCE_SIMULATOR='platform=iOS Simulator,name=iPhone 16' ./scripts/check-apple.sh
```

Use a name available on your Mac. The script generates Cadence.xcodeproj, builds both schemes for generic simulators and runs the CadenceKit tests on the chosen simulator. It does not archive or submit. To generate only, run `cd apple && xcodegen generate && open Cadence.xcodeproj`. Keep persistent project changes in the YAML. Generated projects, plists and entitlements are ignored.

Start by resolving compiler and SDK diagnostics. In particular check the Readium imports, publication opening and locator preferences, the GRDB package's supported platforms, the Watch audio APIs, and the embedded Watch app and extension. Inspect the built phone app for Watch/CadenceWatch.app and the Watch app for the widget under PlugIns. Verify the generated asset catalogs and background audio capabilities for both devices.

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
