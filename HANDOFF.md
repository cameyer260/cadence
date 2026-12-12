# Cadence handoff · December 12, 2026

**The Rust server, CLI and production web app run locally.** The Linux checks passed, including a real browser against both Rust binaries and a separate test of the packaged server. The iPhone app, Watch app and widget are implemented in source. They still need their first Xcode build and device tests.

Git works normally on `main` with no remote. Commit `4db5294` preserves the original plans and eleven mockups. The working guides describe the current implementation. This work involved no VPS access, Cloudflare changes, live provider calls or Apple uploads.

## Where to pick up

1. **Review locally.** Start with the [README and browser screenshots](README.md), then the [product guide](PRD.md) and [visual references](docs/mockups/INDEX.md). To open the built app from this checkout, run `CADENCE_LOCAL=1 target/release/cadence-server` and visit [the library](http://127.0.0.1:3100/). With no speech keys a short Markdown upload becomes readable and reports missing narration credentials. The automated tests create playable books from generated tones without credentials.
2. **Decide whether to enable Google.** Auto starts with Google only if the server has a key and a positive allowance. It switches at a sentence boundary to DeepInfra Kokoro by default. The local ceiling of 950,000 units gives some headroom under [Google's listed free usage](https://cloud.google.com/text-to-speech/pricing). It cannot guarantee a zero bill. Leave the key blank and set `GOOGLE_TTS_MONTHLY_LIMIT=0` to rule out Cadence spending on Google. Read [narration and recovery](docs/OPERATIONS.md#narration-settings) before adding credentials or restoring data.
3. **Set up the private service when ready.** Follow [operations](docs/OPERATIONS.md) for the container, Access policies, tunnel, backups and recovery. Test the browser login and the service token separately. Start with small disposable samples. Check actual voice quality, latency, quota, the first and last sentence of each chapter, and alignment of a matching recording. Check disk and memory before trying a novel.
4. **Build on the Mac.** Follow the [Apple guide](apple/README.md) for XcodeGen, unsigned simulator builds, signing, paired setup, independent Watch playback, device checks and TestFlight. The unsigned build can start independently of server setup. The native clients target the private HTTPS origin.

The workstation now has `~/.local/bin/cadence` and links from `~/.agents/skills/cadence` and `~/.claude/skills/cadence` to this checkout. Reload agent sessions for discovery. [Skill installation](docs/SKILLS.md) explains which harnesses share the first link. No personal CLI credentials were configured. Run `cadence login` once the service is available.

## Reproduce the local checks

From the project root with the [Linux prerequisites](README.md#try-it-on-linux) installed, run

```sh
(cd web && npm ci && npm test && npm audit)
./scripts/verify.sh
./scripts/check-browser.sh
./scripts/check-image.sh
podman run --rm --network=none -v "$PWD":/src:ro -w /src docker.io/library/swift:6.2 ./scripts/check-swift-linux.sh
```

The image check uses rootless Podman by default. Its build can fetch base images and dependencies. The runtime check uses an isolated network with temporary storage and removes the containers. It leaves the local image tagged `localhost/cadence:local-check`. On Linux with Swift 6 installed, the last script can also run directly.

| Area | Passed locally |
| --- | --- |
| Rust | Formatting, Clippy with warnings denied, locked release builds and 27 tests across the CLI and server. Coverage includes signed Access assertions with disposable keys, extraction, failed jobs, upload sessions, sync conflicts, transaction rollback, ranges and deletion. |
| Narration | Loopback Google and DeepInfra fixtures exercised exact limits, concurrent reservations, retries, month boundaries, HTTP 429, explicit provider choices and saved switch points. Real FFmpeg assembled AAC and processed a companion MP3 with a saved transcript. Groq request construction was checked offline. |
| Web | Locked install, TypeScript, production Vite build, nine Node tests and an npm audit reporting zero known vulnerabilities at check time. Chromium exercised the reader, player, upload choices, narrow layouts at 320 and 390 pixels, and the offline production shell. |
| End to end | A temporary CLI login and real loopback server handled a six-part 50,000,001-byte upload, expected oversized-text rejection, early reading, retries, EPUB, PDF, Markdown, M4A playback, byte-for-byte range reconstruction, bookmarks, offline reload, replay and a server restart. |
| Packaging | Compose configuration validation, shell syntax and SQLite snapshot checks. The production image ran as UID 1000 with a read-only root, served the built UI, extracted Markdown, made a backup, and returned 401 for unsigned web and API requests with Access enforcement enabled. |
| CLI and skill | Installed the real CLI, verified both links and repeated the link step. Thirteen isolated installer cases passed. Offline probes found the skill once each in Codex, Claude Code, Pi and Grok. Other harnesses are documented from installed packages or vendor guidance. |
| Apple | Swift 6.2.4 parsed all 13 Swift files. Five portable CadenceKit tests passed for decoding, timeline lookup, early bookmarks, sync ordering and background callback order. The Linux suite excludes Apple frameworks, Readium and GRDB. |

## Implementation choices

The server remains a single Rust process in one container. It uses a serialized connection to system SQLite, Poppler for PDF, unzip with quick-xml and scraper for EPUB, and a small escaped Markdown renderer. These replace the original plan's SQLx, PDFium and full Markdown parser. The web app uses plain CSS. See [architecture](ARCHITECTURE.md) for the data flow and timing model.

## Remaining risks

- **Apple integration.** Linux cannot type-check the full app targets, validate bundle embedding and entitlements, or simulate audio routes and Watch transfer lifecycles. Check lock-screen commands, small displays, sleep timers, credential delivery, resumed transfers, paired relay and widget refresh on hardware. Whole-book downloads are required before native playback. Initial Watch setup needs the phone.
- **Live services.** Provider acceptance of credentials and requests, real speech and transcription quality, Access delivery, the production tunnel and the systemd timer are unverified. Audio processing can issue thousands of calls. Retry checkpoints consume disk until success or deletion. Long-book speed, memory and costs are unmeasured.
- **Text and timing.** EPUB chapters follow spine items. Multiple navigation points in one document can collapse into a single chapter. PDF uses Poppler line boxes and 15-page sections. Complex pages and split quotes can land approximately. Markdown supports a safe subset, omitting external images, clickable links and some inline styling. Companion alignment can drift across missing or extra passages.
- **Offline state.** Browser storage can be evicted and simultaneous tabs can race. Resume prompts depend on accurate clocks. Server sync history and Google reservations are retained. The database backup excludes book files, so a complete restore also needs a matching media copy.

See [API](docs/API.md) for request and response fields and [AGENTS.md](AGENTS.md) for local working conventions.
