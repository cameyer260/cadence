# Cadence handoff · December 22, 2026 (Completed)

**Self-hosted narration and companion alignment, shared Rust pipeline, explicit PC/server execution, skill overhaul, extraction fixes, benchmarks, container verification and Mac Apple build/UI tests are implemented and verified locally.**

Stay off the VPS and TestFlight until the owner decides to deploy. The owner's live VPS, Cloudflare tunnel/Access configuration, GitHub remote, physical Apple devices and TestFlight were **not** touched during this work.

## What changed

1. **Self-hosted processing pipeline (`crates/pipeline`)**:
   - Replaced all paid/hosted speech APIs (Google Chirp 3 HD, DeepInfra Kokoro/Orpheus, Groq Whisper, Auto routing, API key settings, `google_tts_usage` reservations, billing/quota/fallback controls) with local CPU inference shared between `cadence-server` and `cadence` CLI.
   - **Kokoro-82M narration (`crates/pipeline/src/kokoro.rs`)**: pure-Rust `loqui-g2p` 0.4.0 (MIT, bundled Misaki lexicons + neural fallback; no `espeak-ng`/GPL) + static ONNX Runtime CPU (`ort` 2.0.0-rc.15, Apache-2.0) running pinned `onnx-community/Kokoro-82M-v1.0-ONNX` (Apache-2.0; default `quantized`, optional `fp32`; default voice `am_michael`).
   - **Local Whisper alignment (`crates/pipeline/src/whisper.rs`)**: child-process `whisper-cli` pinned to `ggml-org/whisper.cpp` `v1.9.6` (`-ojf -nfa -dtw <preset>`, BPE word reassembly using DTW centisecond timestamps `t_dtw * 10` ms; exits after each part to return RAM to the OS) using pinned MIT GGML models (`small.en` default, `turbo` optional).
   - **Explicit model provisioning (`crates/pipeline/src/models.rs`, `cadence models status|install|verify`)**: pinned Hugging Face commit URLs and SHA-256 checksums. Zero auto-downloads during ingestion or tests; offline inference works completely with `--network=none` / `unshare -rn` once provisioned.
   - **Shared extraction & mastering (`crates/pipeline/src/extract/`, `crates/pipeline/src/audio/`)**: EPUB multi-chapter `#fragment` splitting, nested TOC dedup, plain/sup footnote stripping, NCX dot-leader trimming, cover `<meta>` handling; PDF dot-leader collapsing, per-chapter even/odd running-header stripping, 20-chapter vs 1-section invariants (never splits by page count); FFmpeg `-16 LUFS` 24 kHz mono 56 kbps M4A mastering, text-free Watch timeline and strict `validate_bundle`.
2. **Explicit execution location & durable PC background jobs (`crates/cli`, `crates/server`)**:
   - `cadence push` requires `--where pc` or `--where server` with no default, no saved choice and no cross-machine retry fallback.
   - `--where pc` stages inputs under `~/.local/state/cadence/jobs/<client_job_id>/`, acquires a `flock` lock, spawns a detached `setsid()` worker (`cadence worker <id>`) that survives closing the terminal/agent session and runs offline, validates the bundle, and automatically publishes it once to the server via `POST /api/v1/books/publish` (`published_imports` idempotency table, HTTP `201` first / `200` replay, cleanup only after confirmed `READY`).
   - Added `cadence jobs`, unified `cadence status <id>` and `cadence retry <id>` (routing to the original machine only), and `cadence models status|install|verify`.
   - Server preserves pre-migration `READY` books and migrates retried unfinished legacy jobs to local Kokoro cleanly after discarding old scratch files; rejects legacy cloud provider names on new uploads with HTTP `400`.
3. **Web UI (`web/`)**:
   - Removed all paid provider selectors, Google allowance notices and fallback UI. Added explicit "Processing on this server" notice, copyable `cadence push --where pc ...` command for long books, `health.processing` model readiness reporting, legacy + self-hosted narrator formatting, and 320px/390px narrow layout wrapping.
4. **Agent skill & installer (`skills/cadence/SKILL.md`, `docs/SKILLS.md`, `scripts/test-install-cli.sh`)**:
   - Removed the "Write a listening brief" feature completely.
   - Requires asking `"Should I process the book on this PC or on the VPS?"` when unspecified, moves `cadence ls` out of the PC critical path, documents exact `--where pc` / `--where server` / status / retry / model commands, and tests 13 isolated installer + skill assertions.
5. **Single container & Compose tuning (`deploy/Dockerfile`, `deploy/docker-compose.yml`, `deploy/.env.example`)**:
   - Upgraded build/runtime images to Debian Trixie (`rust:1-trixie` / `debian:trixie-slim`) required by ONNX Runtime's glibc/libstdc++ baseline.
   - Built `whisper-cli` `v1.9.6` inside the image with runtime-dispatched CPU backends (`-DGGML_BACKEND_DL=ON -DGGML_CPU_ALL_VARIANTS=ON`), delivering both cross-host portability and a >14× Whisper speedup over scalar SSE2 builds.
   - Tuned `deploy/docker-compose.yml` from `1.5 CPU / 1g` (which OOM-killed/saturated memory at 1,024 MB) to `2.0 CPU / 2g` based on Podman cgroup measurements.
6. **Mac testing & Apple app fixes (`scripts/check-mac.sh`, `scripts/check-apple.sh`, `apple/`)**:
   - Adapted `scripts/check-mac.sh` to stream local `git archive HEAD` snapshots into private Mac `mktemp` directories (`~/CadenceRuns/run.XXXXXXXX`), retrieve logs/summaries/screenshots outside Git, and remove only run-owned Mac files and simulators.
   - Added built bundle layout & `Info.plist` assertions to `scripts/check-apple.sh`.
   - Fixed 5 real Apple defects uncovered on Xcode 27.3 / iOS 27.2 / watchOS 27.3: passive EPUB/PDF opens (`TouchObserver`), PDF initial page framing (`PDFDestination`), Details `.borderedProminent` icon contrast (`.foregroundStyle(.black)`), Reading mode light status bar (`.preferredColorScheme`), Watch `"Back"` button collision (`skipBack`/`skipForward`), plus iOS 27 slider thumb tolerance in `CadenceUITests`.

## Measured results vs projections

**Measured hardware:** Linux desktop **AMD Ryzen 7 9800X3D** (16 threads, 32 GB RAM). Container measurements used rootless Podman with `--cpus`, `--memory`, `--memory-swap`, `--read-only`, `--cap-drop ALL`, `--network=none`. **Real VPS performance has NOT been measured**; 10-hour figures are linear projections from measured 2–5 minute clips (and one full 96.7-minute real audiobook).

### Native PC measurements (`CADENCE_THREADS=8`)

| Engine / Case | Measured Sample | Wall Time | Speed | Peak RSS | Peak / Final Disk | `/books` p50 / max | Projected 10-Hour Book |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Kokoro `quantized` (`am_michael`) | 286.0 s prose | 20.44 s | 14.0× RT | 746.6 MB | 27.7 / 1.79 MB | 1.2 / 1.9 ms | ~42.9 min |
| Kokoro `fp32` (`am_michael`) | 286.5 s prose | 20.17 s | 14.2× RT | 822.8 MB | 28.0 / 1.79 MB | 1.2 / 1.8 ms | ~42.2 min |
| Whisper `small.en` | 300.0 s real LibriVox | 21.03 s | 14.3× RT | 1,027.0 MB | 12.3 / 3.0 MB | 1.5 / 5.5 ms | ~42.1 min |
| Whisper `turbo` (`q5_0`) | 300.0 s real LibriVox | 79.79 s | 3.8× RT | 1,130.1 MB | 12.3 / 3.0 MB | 1.2 / 3.4 ms | ~159.6 min |
| Full real book: *The Machine That Saved the World* (`small.en`, EPUB + M4B) | 96.7 min (5,802 s) | 434.24 s | 13.37× RT | — | — | — | ~44.9 min |

### VPS-capped Podman container measurements (`localhost/cadence:local-check`, `CADENCE_THREADS=2`)

| Limits & Engine | Measured Sample | Wall Time | Speed | Cgroup Peak RAM | `/books` p50 / max | Projected 10-Hour Book |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Old `1.5 CPU / 1g` — Kokoro `quantized` | 142.3 s prose | 17.51 s (OOM-killed in prior run) | 8.13× RT | 1,024.0 MB (100% cap) | 1.3 / 8.8 ms | ~1.23 hr (unsafe) |
| Old `1.5 CPU / 1g` — Whisper `small.en` | 120.0 s LibriVox | 25.70 s | 4.67× RT | 1,017.4 MB (99.4% cap) | 1.3 / 23.5 ms | ~2.14 hr (unsafe) |
| **Tuned `2.0 CPU / 2g`** — Kokoro `quantized` | 142.3 s prose | 15.10 s | 9.42× RT | 1,171.0 MB | 1.4 / 2.3 ms | ~1.06 hr |
| **Tuned `2.0 CPU / 2g`** — Kokoro `fp32` | 142.5 s prose | 20.52 s | 6.95× RT | 627.0 MB | 1.3 / 2.0 ms | ~1.44 hr |
| **Tuned `2.0 CPU / 2g`** — Whisper `small.en` | 120.0 s LibriVox | 19.62 s | 6.12× RT | 989.4 MB | 1.4 / 2.0 ms | ~1.64 hr |
| **Tuned `2.0 CPU / 2g`** — Whisper `turbo` | 120.0 s LibriVox | 94.97 s | 1.26× RT | 1,085.5 MB | 1.1 / 2.1 ms | ~7.91 hr |

### Real-book extraction & alignment verification

- **Kokoro voice reference:** Synthesized the Michael reference passage (`~/Downloads/Cadence-voice-test/Read along.md`) locally; quantized duration 142.28 s / fp32 142.53 s vs reference 144.03 s, with 358/358 words transcribed back accurately by Whisper.
- **Whisper alignment accuracy (*The Machine That Saved the World*, 96.7 min LibriVox M4B + Gutenberg EPUB #26174):**
  - 5-min clip comparison: `small.en` 23.42 s (12.8× RT, 650 words, preserved headings/short words) vs `turbo` 100.18 s (3.0× RT, 647 words).
  - Full 96.7-min run (`small.en`): independently checked against spoken audio at intro, 15-min boundary, 30m, 48m (0 ms), 75m chapter boundary, and 96:20 end (0 ms); **max measured drift ≤ 80 ms**.
- **Real 10-book extraction audit:** Exercised all 4 untouched private EPUBs in `~/Downloads` (no private text committed or leaked), 5 Gutenberg EPUBs (*Moby-Dick*, *Ulysses*, *Macbeth*, *Alice*, *The Machine That Saved the World*), *Think Python 2e* PDF, and synthetic PDF/EPUB regression fixtures (including 20-chapter vs 1-section PDF invariants). Fixed TOC dot-leader punctuation explosion in *Think Python 2e* (7,248 → 8), per-chapter even/odd running headers (4 → 0), plain `#fn` footnote links in *LOTR* (50 → 5), and NCX dot-leader tails in *House of Leaves*.

## Verification matrix (real vs simulated)

| Check | Real vs Simulated | Result |
| --- | --- | --- |
| `(cd web && npm ci && npm test && npm audit)` | Real locked install, TypeScript, Vite, 8 Node tests, audit | **PASS** (0 vulnerabilities) |
| `./scripts/verify.sh` | Real Rust fmt, Clippy (`-D warnings`), workspace unit/integration tests, release builds, simulator-library check, web tests, 13 isolated CLI/skill installer cases, backup/recovery, Compose validation | **PASS** |
| `./scripts/check-browser.sh` | Real Chromium against real Rust loopback server + offline service worker + 50 MB chunked upload + CLI integration | **PASS** |
| `./scripts/check-timelines.sh` | Real Rust server + FFmpeg + seeded checkpoints verified by both TypeScript and Swift 6.2 Podman | **PASS** (8/8 timelines) |
| `./scripts/check-image.sh` | Real Podman build & hardened runtime (`UID 1000`, read-only root, `--network=none`, 401 Access check, extraction, backup, `cadence` & `whisper-cli`) | **PASS** |
| `Swift 6.2 Podman ./scripts/check-swift-linux.sh` | Real Swift 6.2 parser across all Swift files + 7 portable `CadenceKit` tests (no Apple frameworks) | **PASS** (7/7) |
| `unshare -rn cargo test -p cadence-pipeline -- --ignored` | Real Kokoro ONNX + real `whisper-cli` models with network namespace disabled | **PASS** (2/2) |
| Fresh-shell offline-PC-to-online-server E2E playbook | Real detached PC workers (Kokoro + Whisper) started with server offline, surviving subshell exit, auto-publishing once server came up, plus server Kokoro + server Whisper, zero duplicates on retry | **PASS** (4/4 routes) |
| `./scripts/check-mac.sh` on Mac (Xcode 27.3, iOS 27.2, watchOS 27.3) | Real Xcode builds, bundle layout check, 7 `CadenceKit` tests, 5 iPhone UI tests (`iPhone 18 Pro`), 1 Watch UI test (`Apple Watch Series 12 42mm`) against synthetic loopback fixture server | **PASS** (verified on clean HEAD; screenshots inspected against mockups) |

## Remaining work for the owner (unverified here)

- **Local machine state (while parked):** Merged onto `main` in `~/Work/ereader`. To keep the machine clean and light while shelved (~44 MB repo), `target/`, `web/node_modules`, `web/dist`, local Podman images, `~/.local/bin/cadence`, and all global agent skill symlinks were removed; the skill stays inside the repo at `skills/cadence/`. When picking Cadence back up, run `(cd web && npm ci) && ./scripts/verify.sh` to rebuild binaries/web assets and `./scripts/install-cli.sh --harness all` from `~/Work/ereader` to reinstall `~/.local/bin/cadence` and link the skill into `~/.agents/skills` and every harness directory on this machine (Claude, Codex, Pi, Gemini, Antigravity, Grok, Cursor, OpenCode, Copilot, Kiro, Qwen, Kimi, Devin, Kilo, Hermes, DSH, and OMP). Cached models (`~/.local/share/cadence/models/`, 1.4 GB) and `~/.local/bin/whisper-cli` remain on disk.
- **Live VPS rollout & benchmarking:** Deploy with `./deploy/deploy.sh`, provision models inside the persistent volume (`cadence models install`), confirm Cloudflare Access + tunnel routing on `books.christophermeyer.dev`, enable the systemd backup timer, and measure actual inference speed/memory on the live VPS vCPUs.
- **Physical Apple hardware:** Test `WatchConnectivity` (`transferUserInfo` credential delivery and paired relay—unavailable in Simulator), Bluetooth/AirPods interruptions, lock-screen Now Playing, Watch complications (`ResumeWidget`), cellular handoff, interrupted downloads over live Cloudflare Access, and battery usage.
- **Signed TestFlight release:** Configure team signing in `apple/project.yml` / `CADENCE_TEAM_ID`, then run `./scripts/testflight.sh archive <build>` and `./scripts/testflight.sh upload <build>` on the Mac.
