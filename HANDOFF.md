# Cadence handoff · December 22, 2026

**Implement self-hosted narration and alignment, then build and test the Apple apps.** The owner has made the decisions below. Work through implementation, testing, fixes and cleanup once asked to start. This is a plan. The current app still calls hosted providers.

Cadence lets a reader pause an audiobook on Apple Watch during a walk and resume at the same sentence on an iPhone or in a browser. Preserve both ways to import a book, synced bookmarks and progress, offline use and whole-book native downloads.

## Start here

- Work in the existing Linux checkout, `~/Work/ereader`. Run `git status -sb` and `git diff` first. Local `main` is based on `abad3bd`. The uncommitted Michael changes, tests, guides and this handoff are part of the starting point. A fresh GitHub clone would omit them. Preserve them and any unrelated changes.
- Read [AGENTS.md](AGENTS.md), [README](README.md), [PRD](PRD.md), [architecture](ARCHITECTURE.md) and [API](docs/API.md). The owner's December 22 decision **replaces the old requirement for external speech services**, including the wording in AGENTS.md. Update those documents with the implementation. Keep one Rust server, a native Rust CLI, one deployable container and no Python runtime.
- **Stay off the VPS.** Do not run deployment scripts, change Cloudflare, push to GitHub, upload to the live library, sign or distribute builds, use TestFlight or install on physical devices. The owner will handle rollout. Exercise the entire server path on a temporary Linux backend with disposable credentials. Never call hosted speech APIs.
- Linux owns editing and orchestration. If delegating, use the owner's Herdr workflow with Claude, preferably Opus, to conserve quota. Keep private files, credentials, books, model weights, generated media and reports out of public Git and agent prompts.

## Two execution choices, no default

When a user starts an import without specifying a location, the skill should ask **“Should I process the book on this PC or on the VPS?”** Require a choice on new submissions. Resume or retry on the originally selected machine. Never silently pick a machine, remember a previous selection as the default, or fall back to the other machine. Upload destination and processing location are different choices. Both routes ultimately publish to the same library.

| User intent | Required behavior |
| --- | --- |
| “Generate this EPUB here in the background and upload it when done.” | The Linux CLI starts a durable PC job. It processes the book here, then automatically transfers the finished book to the configured backend. Closing the terminal or agent session must leave the job running. |
| “Process this on the VPS.” | Upload the input files to the backend and queue processing there. The PC can disconnect once the server accepts the job. Use a local test server in this work session. |
| “Match this ebook to my M4B.” | Ask where to process it if unspecified. Run local Whisper on the chosen machine and align its timed words to the text. Keep the original performance. |

**The existing [Cadence skill](skills/cadence/SKILL.md) is the owner's primary PC interface.** Teach it the actual commands with examples for both locations, narration and companion audio. Cover quoted Downloads paths, duplicate checks, the configured library destination, background launch, status, progress, interruptions, retry and successful publication. Report a stable local job ID promptly and the server book ID when available. Distinguish processing, waiting to upload, uploading, failed and ready. A disconnected server must not prevent local processing. The current skill starts every operation with `cadence ls`. Move that check out of the critical path for PC jobs. Test the exact playbook from a fresh shell with the server initially offline, then start it and confirm automatic publishing.

Remove the “Write a listening brief” feature, its discovery text, prompts and guide references. Keep ordinary Markdown imports and CLI library management. The shared and Claude skill links already point at this checkout. Check that the installed CLI matches the new skill. Preserve cross-harness discovery and test the installer using an isolated home.

## Build and prove the processing pipeline

1. **Replace speech APIs.** Use [Kokoro-82M](https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX) with Michael (`am_michael`) for synthesis. Use local [Whisper](https://github.com/ggml-org/whisper.cpp) for matching recordings. Start with CPU inference, compare a small English model with Turbo on real speech, and verify word timestamps. The local Michael sample in `~/Downloads/Cadence-voice-test/` is the sound reference. Document reproducible model setup, versions, integrity checks, licenses, cache locations and recovery from missing models. Test offline inference after provisioning.
2. **Remove the paid paths completely.** Remove Google TTS, DeepInfra, Orpheus, hosted Groq, Auto routing, speech API key settings, billing, quotas and fallback controls. Preserve Cloudflare Access and normal CLI authentication. Check CLI, web, API, Apple models, health, schemas, deploy files, skills and tests. Preserve readable existing books, recordings, bookmarks and progress. Handle old metadata and unfinished jobs deliberately. Avoid combining old voice checkpoints with new audio.
3. **Share processing between CLI and server.** Start with `crates/server/src/{audio.rs,tts.rs,extract.rs,upload.rs}`, `crates/core` and `crates/cli/src/main.rs`. Preserve sentence IDs, anchors, millisecond offsets, chapters, manifest and text-free Watch timeline. Produce one seekable M4A. Keep EPUB, selectable PDF, Markdown and TXT, with optional MP3, M4A or M4B. Preserve early reading when the text is available.
4. **Publish completed PC jobs once.** A generated M4A submitted as companion audio would trigger unnecessary transcription. Instead import the ebook, cover, rendered text where applicable, audio, chapter data, manifest and Watch timeline as a validated set. Reuse authenticated chunk uploads where useful. Validate sizes, integrity, paths, IDs and timing before exposing READY. Test an interrupted transfer, server restart, expired session and lost completion reply. Retrying must reuse the output and avoid duplicate books. Retain recoverable work until completion is confirmed.
5. **Expose explicit location selection.** Give the CLI and skill both choices. Make server processing explicit in browser uploads. If a browser cannot start work on the PC, give the relevant CLI command. Keep the backend's location independent of its URL so tests can target loopback. Never use real CLI credentials for tests.
6. **Measure instead of guessing.** Benchmark both models on the Ryzen 7 9800X3D PC and under CPU and memory limits approximating the VPS. Notes suggest two shared vCPUs and 8 GB RAM. Compose currently limits Cadence to 1.5 CPUs and 1 GB. Measure peak memory, disk, elapsed time, audio duration, throughput and library responsiveness. Adjust limits from evidence. Report a projected ten-hour book time separately from measured results. The VPS itself remains untested. The previous 1–2 hour PC and 5–15 hour VPS estimates for ten hours of audio were rough projections.

## Books and acceptance tests

Four private EPUBs are in `~/Downloads`. Their package metadata was inspected on December 22. The counts below are files in reading order. Several files may form a single chapter and a file may hold several chapters. Run the real importer locally. Do not move, alter or distribute the originals. Use generated fixtures for regression tests and simulator libraries.

| Filename starts with | EPUB / spine entries | Check closely |
| --- | --- | --- |
| Madonna in a Fur Coat | 3 / 9 | Long sections, front matter, quotes and paragraph continuity |
| Brave New World | 2 / 23 | Older navigation, chapter order and dialogue |
| The Lord of the Rings | 3 / 102 | Omnibus structure, nested navigation, maps, songs and appendices |
| House of Leaves | 2 / 276 | Footnotes, reading order, image-only passages and unusual layout |

Fetch additional test material into temporary storage. The owner need not download more books.

- [Moby-Dick](https://www.gutenberg.org/ebooks/2701), [Ulysses](https://www.gutenberg.org/ebooks/4300), [Macbeth](https://www.gutenberg.org/ebooks/1533) and [Alice](https://www.gutenberg.org/ebooks/11) cover long books, unconventional sentences, stage directions, poetry and illustrations.
- Use the publisher's [Think Python 2e PDF](https://greenteapress.com/thinkpython2/thinkpython2.pdf) for selectable text, code and figures. [Pro Git](https://git-scm.com/book/en/v2) is another technical option. Add synthetic tables, multiple columns, missing text layers and misleading headings.
- Pair [The Machine That Saved the World EPUB](https://www.gutenberg.org/ebooks/26174) with the [LibriVox M4B](https://librivox.org/the-machine-that-saved-the-world-by-murray-leinster/). Verify the edition and check actual spoken phrases near the intro, 15-minute boundary, chapter starts, middle and end. Measure drift and record mismatches. Compare against human-checked positions independently of Cadence's own output.

Compare extracted chapters and sentences against contents and sampled source passages. Look for omissions, duplicates, page headers, footnotes and bad splits. **The two PDF fixtures are intentionally different.** One has “Chapter 1” through “Chapter 20” at the tops of successive pages. The other has only paragraphs and page numbers. Expect 20 chapters and one continuous section respectively. Never split every 15 pages.

Run real narration and alignment end to end through both execution locations against the test server. Check read → listen → pause mid-sentence → read → listen, intentional seeks versus passive opens, bookmarks, offline relaunch, reconnect and delayed or duplicate Watch updates. Keep audio range streaming, optional browser offline saves and one ebook load per session. Measure large PDF behavior before changing it. Record failures, fix them and rerun the affected journeys.

## Apple testing from Linux

**SSH succeeded on December 22.** The Mac was online, plugged in and awake. It had Xcode 27.3, iOS 27.2 simulators, Homebrew, Baguette and about 66 GiB free. The watchOS SDK was present. XcodeGen, the watchOS simulator runtime and an active simulator pair were missing. No actual Cadence Xcode build or simulator run has passed yet.

**The owner explicitly approves installing XcodeGen, downloading the compatible watchOS simulator runtime and creating a paired iPhone and Watch simulator.** Recheck before installing. If disk space limits progress, report the free space and requirement to the owner and continue independent work. Do not clear unrelated files, Procks, shared caches or existing simulators. Preserve installed tools and the approved pair.

1. Follow Procks' **Remote iOS testing** instructions from its `spring-readiness` branch. Use the verified Tailscale IPv4 address because the known-host entry on Linux is for that address. The SSH identity was already in the Linux agent. Keep host verification enabled. Use the Mac login supplied by the owner at launch. Keep the login and network addresses out of Git. On the Mac include `/opt/homebrew/bin` in PATH.
2. **Adapt [check-mac.sh](scripts/check-mac.sh) before running it.** The current runner clones GitHub into `~/code/cadence` and requires a pushed revision. Instead stream a reviewed local Git snapshot into a private `mktemp` directory on the Mac, as Procks does. Ensure the snapshot contains the intended local edits. Record the revision. Never copy credentials, Downloads, build products or the whole working tree.
3. Keep the real Rust test backend on Linux. Use Cadence's existing SSH reverse forward bound to Mac loopback on port 38129. Keep the Debug simulator library isolated. Run [Apple builds and package tests](scripts/check-apple.sh) and [both UI schemes](scripts/test-apple-ui.sh). Select the pair explicitly when needed. Fix configuration in [project.yml](apple/project.yml). Inspect exported screenshots against the [mockups](docs/mockups/INDEX.md) and drive additional journeys where possible.
4. Cover downloads, chapters, play, pause, speed, seek, mode switching across formats, offline bookmarks and reconnect, Watch resume and widget compilation. Copy useful logs, screenshots and results back to Linux outside Git. On success, failure or interruption, stop only processes and simulators started for this run. Remove only the run's own files, including temporary build outputs and reports after retrieval.

Read the local convention and check connectivity from Linux. Supply `CADENCE_MAC_USER` through the launch context and verify that the selected peer is the owner's MacBook.

```sh
git -C ~/Work/procks show spring-readiness:docs/development.md | sed -n '/^## Remote iOS testing/,/^## Local gotchas/p'
tailscale status
# Set CADENCE_MAC_IP to the verified MacBook Tailscale IPv4 address.
export SSH_AUTH_SOCK="$XDG_RUNTIME_DIR/ssh-agent.socket"
ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=10 -o ForwardAgent=no \
  "${CADENCE_MAC_USER:?}@${CADENCE_MAC_IP:?}" \
  'export PATH=/opt/homebrew/bin:/usr/local/bin:$PATH; df -h "$HOME"; xcodebuild -version; xcrun simctl list runtimes; xcrun simctl list pairs'
```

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

Adapt existing tests that assert cloud behavior. In particular, `verify.sh` currently inserts Google reservations, and the image and simulator checks inspect old provider fields. Replace obsolete assertions with equivalent local job, backup and recovery coverage. Confirm TypeScript and production Vite ran. Keep fast fixture checks alongside real-model validation.

## Finish and report

- Update [skill usage](docs/SKILLS.md), [narration](docs/NARRATION.md), [operations](docs/OPERATIONS.md), [Apple instructions](apple/README.md), the API, architecture, README, PRD, AGENTS and this handoff. Include exact commands for PC and server jobs, background status, retry, model installation and publication.
- Remove your temporary inputs, worktrees, databases, audio, helpers and build directories. Keep originals, approved tools, documented reusable models and useful test evidence. The chat preview has already been shut down and cleaned up.
- Give the owner a brief report of changes, measured results, real versus simulated checks, remaining failures and where to find reports. Leave real device behavior, production networking, VPS performance and TestFlight to the owner. Do not present those as verified.

---

## Evidence from earlier sessions

These results predate self-hosted inference. They establish regression coverage only.

**December 21.** Michael (`am_michael`) became the Kokoro default in the working tree. A locked web install, `./scripts/verify.sh` and `./scripts/check-browser.sh` passed. There were 45 Rust tests, nine web tests and 13 installer cases. TypeScript, Vite, Chromium offline playback, the voice placeholder and CLI integration passed. Voice request tests used local substitutes. The hosted provider was never used.

### December 13 baseline

The following checks used the original implementation. The Mac and release commands were simulated.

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

- The PDF fixtures described above passed. The suite also covers a nested outline, multiple chapters on one page, contents lists, heading sizes, repeated margins and stale page-only bookmarks.
- Chromium requested zero audio bytes on an unsaved Reading open. In a controlled 9.6 MB test with 256 KiB maximum range responses, opening Listening, seeking near the end and playing transferred about 1.18 MB. Repeated mode changes reused each book’s reading data. The real server can return open-ended ranges, so buffering amounts can differ.
- `node scripts/simulator-library.mjs --check` exercised both narration routes using four generated books, two Apple timeline representations and a real Rust server. It confirmed that duplicated and out-of-order progress events preserve the Watch pause. This check is part of `verify.sh`.
- The Linux control scripts were exercised against a local Git repository, a real fixture server and stand-ins for SSH and Apple commands. Checks covered cloning, refusing to overwrite Mac edits, simulator pair selection, propagation of a phone test failure to the overall result, and separating archiving from uploading. These checks validate shell behavior only.
- A local listening comparison used the open [Kokoro model](https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX) and original sample prose. Two voices went through the real Cadence segment and encoding path. A third track used paragraphs for comparison. Chromium verified local playback and matching paragraph jumps. These standalone samples and the temporary model are outside Git. No inference dependency was added to Cadence.

### What the timing tests establish

- Generated samples include alternating running headers and hyphenation in a seven-page PDF, EPUB inline markup and footnote markers, Markdown tables and wrapped paragraphs, initials, decimals, quotation marks and long Unicode text. The tests exercise format rules without uploading anyone’s books.
- The decoded M4A test measured 35 known silence-to-tone transitions. The largest absolute timing error was 1.625 ms on the Linux host and 3.100 ms with the image’s FFmpeg after correcting the final loudness filter frame. These figures describe encoding only. Silence in a provider clip and player refresh intervals can still affect what a listener sees.
- A 16-minute synthetic recording and two fixture transcripts exercise the 15-minute transcription boundary, a missing phrase, edits and repetition. The aligner now looks for corroboration before jumping to a distant short phrase. The tests cannot establish recognition quality for a live narrator or a different edition.
- Chromium checked all six architecture diagrams in mdview and loaded all eleven original images in the local gallery.

### Implementation at handoff

The server remains a single Rust process in one container. It uses a serialized connection to system SQLite, Poppler for PDF, unzip with quick-xml and scraper for EPUB, and a small escaped Markdown renderer. These replace the original plan's SQLx, PDFium and full Markdown parser. The web app uses plain CSS. See [architecture](ARCHITECTURE.md) for the data flow and timing model.

### Risks to recheck

- **Apple integration.** Linux cannot type-check the full app targets, validate bundle embedding and entitlements, or simulate audio routes and Watch transfer lifecycles. Check lock-screen commands, small displays, sleep timers, credential delivery, resumed transfers, paired relay and widget refresh on hardware. Whole-book downloads are required before native playback. Initial Watch setup needs the phone.
- **Operations.** Production Access delivery, the tunnel and the backup timer have not been exercised. Retry checkpoints consume disk until success or deletion. Measure peak usage on real jobs.
- **Text and timing.** EPUB chapters follow spine items. Multiple navigation points in one document can collapse into a single chapter. PDF uses an outline, estimated type size and heading patterns. False positives and missed boundaries remain possible. Multi-column pages, missing quotes and unusual markup can give approximate locations. The browser matches across common inline tags. The iPhone currently estimates a scrolled EPUB position from chapter progression. Markdown supports a safe subset, omitting external images, clickable links and some inline styling. Companion alignment can drift across missing or extra passages.
- **Offline state.** Browser storage can be evicted and simultaneous tabs can race. Resume prompts depend on accurate clocks. Server sync history is retained. The database backup excludes book files, so a complete restore also needs a matching media copy.

See [API](docs/API.md) for request and response fields and [AGENTS.md](AGENTS.md) for local working conventions.
