# Cadence

Cadence pairs an ebook and a single audiobook with a shared reading position. Upload an EPUB, a PDF with selectable text, Markdown or plain text. Supply a matching MP3, M4A or M4B to align the human recording with local Whisper, or generate speech locally with self-hosted Kokoro-82M (`am_michael`).

The Rust service hosts the library, processes one server job at a time, and serves the web app. The native Rust CLI shares the exact same processing pipeline so you can explicitly choose to process long books on your PC (`--where pc`, as a durable offline-capable background job that auto-publishes when the server is reachable) or on the server (`--where server`). The iPhone and browser switch between reading and listening, and the Watch plays downloaded books without the phone. Each client saves its position locally and reconciles changes with the same server.

**Returning later?** Open [WHERE-I-LEFT-OFF.html](WHERE-I-LEFT-OFF.html) in a browser (`xdg-open WHERE-I-LEFT-OFF.html`) for a plain-English refresher of what's built, benchmarks, screenshots and rollout steps. See [HANDOFF.md](HANDOFF.md) for the technical handoff, [PRD.md](PRD.md) for user experience, [ARCHITECTURE.md](ARCHITECTURE.md) for local inference/storage/sync, [docs/mockups/INDEX.md](docs/mockups/INDEX.md) for visual references, [docs/NARRATION.md](docs/NARRATION.md), [docs/API.md](docs/API.md), [docs/OPERATIONS.md](docs/OPERATIONS.md) and [apple/README.md](apple/README.md).

## Testing from Linux with a Mac

With a clean local checkout, configured SSH access and a paired simulator set, run `./scripts/check-mac.sh username@mac-host` after Linux verification. The runner streams a local `git archive HEAD` snapshot into a private temporary directory on the Mac, runs Xcode builds, bundle checks and simulator UI suites against a loopback fixture library, pulls back reports and screenshots, and deletes only the temporary snapshot. Builds, UI journeys and signed TestFlight delivery are separate operations. See [apple/README.md](apple/README.md#driving-simulators-from-linux).

## Browser preview

These are Chromium screenshots of the production web app with synthetic books. Open the [iPhone and Watch gallery](docs/mockups/index.html) with `xdg-open docs/mockups/index.html` for all eleven original design references.

| Library | Reading | Listening |
| --- | --- | --- |
| [![Three books in the web library](docs/preview/library.png)](docs/preview/library.png) | [![Reading a Markdown chapter](docs/preview/reading.png)](docs/preview/reading.png) | [![Transcript and active sentence](docs/preview/listener.png)](docs/preview/listener.png) |

## Try it on Linux

Use a recent stable Rust toolchain with Cargo, rustfmt and Clippy. Install SQLite with development libraries and CLI, FFmpeg with ffprobe, Poppler utilities (`pdftotext`, `pdftohtml`, `pdftoppm`), `zip`, `unzip` and OpenSSL. Web tooling expects Node 24 or newer and npm. The checks also use Docker Compose v2 or newer for configuration validation and Chromium for browser tests. Set `CHROMIUM` to its executable if it lives outside `/usr/bin/chromium`. Companion alignment additionally uses `whisper-cli` built from `ggml-org/whisper.cpp` `v1.9.6` (bundled inside the container image; install on PATH or set `CADENCE_WHISPER_BIN` for native PC runs).

From the project root, on a machine with package access, run

```sh
(cd web && npm ci)
./scripts/verify.sh
./scripts/check-browser.sh
CADENCE_LOCAL=1 target/release/cadence-server
```

The verification script builds both Rust binaries (`cadence-server` and `cadence`) and the production web app, runs Rust and web tests, exercises the isolated skill installer, checks backup/recovery and validates Compose. The browser script temporarily uses ports 5173, 4173 and an OS-assigned loopback port, exercising a disposable library including a 50 MB chunked upload. Run `./scripts/check-timelines.sh` to verify real server output across TypeScript and Swift, and `./scripts/check-image.sh` to verify the single container image.

Open [the local library](http://127.0.0.1:3100/). `CADENCE_LOCAL=1` disables Access verification and forces the listener to IPv4 loopback for local development. The server writes to `./data` unless `CADENCE_DATA` is set and serves `web/dist` by default. For frontend development run `npm run dev` in `web/` and use the Vite URL.

## Self-hosted narration and alignment

All narration and companion alignment run locally—no paid speech APIs, no per-book charges, and no external transmission of private books or recordings.

- **Kokoro-82M narration** (default voice `am_michael`): runs in Rust via `loqui-g2p` (MIT) and ONNX Runtime CPU (`ort`), using `quantized` by default (`CADENCE_KOKORO_MODEL=quantized|fp32`).
- **Whisper companion alignment**: runs via `whisper-cli` (`ggml-org/whisper.cpp` `v1.9.6`), using `small.en` by default (`CADENCE_WHISPER_MODEL=small.en|turbo`).

Models are never auto-downloaded during ingestion or tests. Provision them once per machine with:

```sh
cadence models status
cadence models install           # installs kokoro quantized + am_michael + whisper small.en
cadence models install --all     # also installs kokoro fp32 and whisper turbo
cadence models verify            # offline SHA-256 verification
```

See [choosing narration](docs/NARRATION.md) for human audiobook sources, `small.en` vs `turbo` measurements and custom voices, and [operations](docs/OPERATIONS.md#models-and-processing-settings) for container model storage and resource tuning.

## Terminal

```sh
./scripts/install-cli.sh --harness all
cadence login

# Explicit processing location is required on every push (no default, no cross-machine fallback):
cadence push "./Novel.epub" --where pc
cadence push "./Novel.epub" --where pc --audio "./Recording.m4b"
cadence push "./Story.md" --where server --watch
cadence push "./Essay.md" --where server --audio "./Recording.m4b" --watch

# Monitor and manage PC background jobs and server books:
cadence jobs
cadence status ID
cadence retry ID
cadence ls
cadence rm BOOK_ID
```

`--where pc` starts a durable detached background worker that survives closing your terminal or agent session, processes completely offline even if the server is down, and automatically publishes the finished bundle once the server is reachable. Add `--watch` to stay attached or `--foreground` to run inline. `--where server` uploads raw inputs to the server queue.

The installer builds `cadence` into `~/.local/bin` and links [skills/cadence/SKILL.md](skills/cadence/SKILL.md) into `~/.agents/skills` and `~/.claude/skills` by default, or into every supported harness directory on the machine with `--harness all` (Claude, Codex, Pi, Gemini, Antigravity, Grok, Cursor, OpenCode, Copilot, Kiro, Qwen, Kimi, Devin, Kilo, Hermes, DSH and OMP). Run `./scripts/install-cli.sh --dry-run` to preview. See [agent discovery and options](docs/SKILLS.md) for details.

Login checks the health endpoint before replacing `~/.config/cadence/config.toml` with a mode 0600 file. `cadence rm BOOK_ID` deletes cloud files; **Remove download** on a client affects only that device. To edit a title, author or cover, use the book's `•••` menu on the web.

## Repository map

| Path | Purpose |
| --- | --- |
| [crates/core](crates/core/src/lib.rs) | Types, timestamps, multipart encoding, publish payloads and limits shared by Rust binaries |
| [crates/pipeline](crates/pipeline/src/lib.rs) | Shared extraction (EPUB/PDF/Markdown/text), Kokoro ONNX, Whisper CLI, alignment, mastering and bundle validation |
| [crates/server](crates/server/src/main.rs) | Axum API, Access verification, server worker, idempotent bundle publish and SQLite |
| [crates/cli](crates/cli/src/main.rs) | Native CLI, detached PC job runner, model provisioning and library commands |
| [web](web/src) | React, TypeScript, Vite, epub.js, PDF.js and offline cache |
| [apple](apple/) | XcodeGen project, CadenceKit, iOS, watchOS and WidgetKit |
| [deploy](deploy/) | Single-container Compose stack, backup script and user timer |
| [scripts](scripts/) | Local validation, CLI installation, container, timeline and Mac simulator checks |
