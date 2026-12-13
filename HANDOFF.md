# Cadence handoff · December 13, 2026

**The Rust server, CLI and production web app run locally.** The Linux checks passed, including a real browser against both Rust binaries and a separate test of the packaged server. The iPhone app, Watch app and widget are implemented in source. They still need their first Xcode build and device tests.

The public repository is [cameyer260/cadence](https://github.com/cameyer260/cadence). The local `main` tracks `origin/main`. Commit `4db5294` preserves the original plans and eleven mockups. The working guides describe the current implementation. There was no deployment, Cloudflare change, live provider request or Apple upload. The dashboard service was checked against its [GitHub unit](https://github.com/cameyer260/vps/blob/main/tools/admin.service). A read-only SSH attempt did not authenticate to the VPS.

## Where to pick up

1. **Finish SSH setup and run Xcode.** The Mac was online on Tailscale. SSH could reach it but did not authenticate. Confirm the account, install the Linux public key and unlock the Linux SSH agent. Follow [driving simulators from Linux](apple/README.md#driving-simulators-from-linux). The new `./scripts/check-mac.sh username@mac-host` clones or updates `~/code/cadence` from GitHub, checks the revision, builds, runs package tests and drives both UI suites over an SSH reverse forward. Run from a clean and pushed main checkout. No Mac clone, Xcode build, simulator result, signed archive or delivery has been verified yet.
2. **Choose a narrator.** [Human recording sources and voice comparisons](docs/NARRATION.md) include a suggested EPUB and M4B pair. Kokoro works as the default when only the DeepInfra key is supplied. Optional Google support remains available. To disable it completely, leave its key blank and set `GOOGLE_TTS_MONTHLY_LIMIT=0`. See [operations](docs/OPERATIONS.md#narration-settings) before adding credentials. The [Cadence skill](docs/SKILLS.md#writing-for-a-walk) can now prepare a standalone research essay locally before an optional upload.
3. **Run a small authorized provider trial before importing the library.** Check voice quality over several minutes, speech pacing, the start and end of each chapter, and real transcription alignment. Review costs, latency and the largest temporary files. The [architecture](ARCHITECTURE.md) shows the processing pipeline, PDF heuristics, price examples and what happens on a Watch walk.
4. **Roll out only when requested.** Follow [operations](docs/OPERATIONS.md) for the single container, Access policies, tunnel and backups. The dashboard's separate systemd service stays untouched. Test browser and machine credentials separately. The [Apple guide](apple/README.md) covers hardware checks and a separate, internal-only TestFlight script. Check actual background delivery, connectivity and audio routes on devices.

The workstation now has `~/.local/bin/cadence` and links from `~/.agents/skills/cadence` and `~/.claude/skills/cadence` to this checkout. Reload agent sessions for discovery. [Skill installation](docs/SKILLS.md) explains which harnesses share the first link. No personal CLI credentials were configured. Run `cadence login` once the service is available.

## Reproduce the local checks

From the project root with the [Linux prerequisites](README.md#try-it-on-linux) installed, run

```sh
(cd web && npm ci && npm test && npm audit)
./scripts/verify.sh
./scripts/check-browser.sh
./scripts/check-timelines.sh
./scripts/check-image.sh
podman run --rm --network=none -v "$PWD":/src:ro -w /src docker.io/library/swift:6.2 ./scripts/check-swift-linux.sh
```

The image check uses rootless Podman by default. Its build can fetch base images and dependencies. The runtime check uses an isolated network with temporary storage and removes the containers. It leaves the local image tagged `localhost/cadence:local-check`. The timeline script requires the Linux build prerequisites plus Swift 6 or Podman with the Swift 6.2 image. On Linux with Swift 6 installed, the last script can also run directly.

| Area | Passed locally |
| --- | --- |
| Rust | Formatting, Clippy with warnings denied, locked release builds and 44 tests across the CLI and server. Coverage includes signed Access assertions with disposable keys, extraction, failed jobs, upload sessions, sync conflicts, transaction rollback, ranges and deletion. |
| Narration | Loopback Google and DeepInfra fixtures exercised exact limits, concurrent reservations, retries, month boundaries, HTTP 429, explicit provider choices and saved switch points. The real worker processed EPUB, PDF, Markdown and plain text through both paths. Local substitutes received Google and DeepInfra text requests or Groq audio requests. TypeScript and Swift checked all eight resulting timelines, including boundary cases and bookmarks. Swift also read the Watch timelines. |
| Web | Locked install, TypeScript, production Vite build, nine Node tests and an npm audit reporting zero known vulnerabilities at check time. Chromium exercised the reader, player, upload choices, narrow layouts at 320 and 390 pixels, and the offline production shell. Mode switches covered Markdown, PDF and EPUB, including repeated quotes, inline emphasis, scrolling, pages and font changes. The controlled mid-sentence pause tests allow 20 ms of playhead error on return. |
| End to end | A temporary CLI login and real loopback server handled a six-part 50,000,001-byte upload, expected oversized-text rejection, early reading, retries, EPUB, PDF, Markdown, M4A playback, byte-for-byte range reconstruction, bookmarks, offline reload with audio playback, removal of a cached book, replay and a server restart. |
| Packaging | Compose configuration validation, shell syntax and SQLite snapshot creation, same-day replacement, reservation preservation and selective pruning. The production image ran as UID 1000 with a read-only root, served the built UI, extracted Markdown and a PDF with a real embedded outline, made a backup, and returned 401 for unsigned web and API requests with Access enforcement enabled. |
| CLI and skill | Installed the real CLI, verified both links and repeated the link step. Thirteen isolated installer cases passed. Offline probes found the skill once each in Codex, Claude Code, Pi and Grok. Other harnesses are documented from installed packages or vendor guidance. |
| Apple | Swift 6.2.4 parsed all 17 Swift files. Seven portable CadenceKit tests passed, including simulator URL and credential isolation and a watch pause surviving relaunch, duplicate delivery and an old acknowledgement. The Linux suite excludes Apple frameworks, Readium and GRDB. |

### Additional checks on December 13

- Two 20-page PDFs gave different results as intended. With a heading on each page the importer kept all 20 chapters. Without headings it kept one. The suite also covers a nested outline, multiple chapters on one page, contents lists, heading sizes, repeated margins and stale page-only bookmarks.
- Chromium requested zero audio bytes on an unsaved Reading open. In a controlled 9.6 MB test with 256 KiB maximum range responses, opening Listening, seeking near the end and playing transferred about 1.18 MB. Repeated mode changes reused each book’s reading data. The real server can return open-ended ranges, so buffering amounts can differ.
- `node scripts/simulator-library.mjs --check` exercised both narration routes using four generated books, two Apple timeline representations and a real Rust server. It confirmed that duplicated and out-of-order progress events preserve the Watch pause. This check is part of `verify.sh`.
- The Linux control scripts were exercised against a local Git repository, a real fixture server and stand-ins for SSH and Apple commands. Checks covered cloning, refusing to overwrite Mac edits, simulator pair selection, propagation of a phone test failure to the overall result, and separating archiving from uploading. These checks validate shell behavior only.
- A local listening comparison used the open [Kokoro model](https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX) and original sample prose. Two voices went through the real Cadence segment and encoding path. A third track used paragraphs for comparison. Chromium verified local playback and matching paragraph jumps. These standalone samples and the temporary model are outside Git. No inference dependency was added to Cadence.

## What the timing tests establish

- Generated samples include alternating running headers and hyphenation in a seven-page PDF, EPUB inline markup and footnote markers, Markdown tables and wrapped paragraphs, initials, decimals, quotation marks and long Unicode text. The tests exercise format rules without uploading anyone’s books.
- The decoded M4A test measured 35 known silence-to-tone transitions. The largest absolute timing error was 1.625 ms on the Linux host and 3.100 ms with the image’s FFmpeg after correcting the final loudness filter frame. These figures describe encoding only. Silence in a provider clip and player refresh intervals can still affect what a listener sees.
- A 16-minute synthetic recording and two fixture transcripts exercise the 15-minute transcription boundary, a missing phrase, edits and repetition. The aligner now looks for corroboration before jumping to a distant short phrase. The tests cannot establish recognition quality for a live narrator or a different edition.
- Chromium checked all six architecture diagrams in mdview and loaded all eleven original images in the local gallery.

## Implementation choices

The server remains a single Rust process in one container. It uses a serialized connection to system SQLite, Poppler for PDF, unzip with quick-xml and scraper for EPUB, and a small escaped Markdown renderer. These replace the original plan's SQLx, PDFium and full Markdown parser. The web app uses plain CSS. See [architecture](ARCHITECTURE.md) for the data flow and timing model.

## Remaining risks

- **Apple integration.** Linux cannot type-check the full app targets, validate bundle embedding and entitlements, or simulate audio routes and Watch transfer lifecycles. Check lock-screen commands, small displays, sleep timers, credential delivery, resumed transfers, paired relay and widget refresh on hardware. Whole-book downloads are required before native playback. Initial Watch setup needs the phone.
- **Live services.** Provider acceptance of credentials and requests, real speech and transcription quality, Access delivery, the production tunnel and the systemd timer are unverified. Audio processing can issue thousands of calls. Retry checkpoints consume disk until success or deletion. Long-book speed, memory and costs are unmeasured.
- **Text and timing.** EPUB chapters follow spine items. Multiple navigation points in one document can collapse into a single chapter. PDF uses an outline, estimated type size and heading patterns. False positives and missed boundaries remain possible. Multi-column pages, missing quotes and unusual markup can give approximate locations. The browser matches across common inline tags. The iPhone currently estimates a scrolled EPUB position from chapter progression. Markdown supports a safe subset, omitting external images, clickable links and some inline styling. Companion alignment can drift across missing or extra passages.
- **Offline state.** Browser storage can be evicted and simultaneous tabs can race. Resume prompts depend on accurate clocks. Server sync history and Google reservations are retained. The database backup excludes book files, so a complete restore also needs a matching media copy.

See [API](docs/API.md) for request and response fields and [AGENTS.md](AGENTS.md) for local working conventions.
