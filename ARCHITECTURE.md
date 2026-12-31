# Cadence architecture

One Rust server process owns the SQLite database, the media directory and the server job queue. A shared Rust library (`crates/pipeline`) implements extraction, self-hosted Kokoro-82M synthesis, local `whisper.cpp` transcription, text-to-audio alignment, FFmpeg mastering, Watch timeline generation and bundle validation for both `cadence-server` and the native `cadence` CLI. Each book has a stable ID: the original file provides reading layout, the manifest connects sentences to time and layout, and the final audio is one seekable M4A. No third-party speech APIs exist and no client needs speech credentials.

**How to read this design.** Run `mdview ARCHITECTURE.md` from the checkout and click any diagram to enlarge it. [HANDOFF.md](HANDOFF.md) distinguishes measured local/simulator verification from remaining live VPS and physical device checks.

## Request path

```mermaid
flowchart LR
    Browser[Web browser] -->|Google session| Access[Cloudflare Access]
    CLI[Rust CLI and skill] -->|Service token| Access
    Phone[iPhone] -->|Service token| Access
    Watch[Watch] -->|Service token| Access
    Phone <-->|WatchConnectivity| Watch
    CLI --- LocalPipe["PC background worker (Kokoro + whisper-cli)"]
    Access --> Tunnel[Existing cloudflared tunnel]
    Tunnel -->|127.0.0.1 port 3100| Rust[Axum server]
    Rust --> SPA[Compiled React app]
    Rust --> DB[(SQLite WAL)]
    Rust --> Files[(Local media and models)]
    Rust --- ServerPipe["Server worker (Kokoro + whisper-cli)"]
```

The server checks the signed Access assertion on both static files and API requests. It accepts RS256 keys for the configured team, checks issuer, audience, expiry and the optional not-before time, and caches public keys for an hour. Unknown keys fail closed. Browser cookies and the machine service token are handled at the edge. The origin does not store that token. Mutations also require an `X-Device-Name` header (not an authentication credential).

`CADENCE_LOCAL=1` disables Access and forces IPv4 loopback. `CADENCE_LOCAL_PORT` defaults to `3100` and accepts `0` for an ephemeral test port. The production container binds its internal interface and Compose publishes `127.0.0.1:3100` only. See [operations](docs/OPERATIONS.md).

### Why one container

Compose packages the compiled web app, `cadence-server`, `cadence`, `whisper-cli` (with runtime-dispatched `ggml-cpu` backends so the same image runs portably across x86-64 hosts while using AVX2/AVX-512 when available), FFmpeg, Poppler, `unzip`, SQLite, CA certificates and fonts together on Debian Trixie (`debian:trixie-slim`, required by ONNX Runtime's glibc/libstdc++ baseline). It enforces restart policy, CPU and memory ceilings, a read-only root filesystem, dropped Linux capabilities and one writable `/var/lib/cadence` mount. There is no Python runtime.

## Upload, PC processing and server queue

```mermaid
sequenceDiagram
    participant C as Browser or CLI
    participant L as Detached PC Worker
    participant A as Rust API
    participant D as SQLite and files
    participant W as Server Worker
    alt Server processing (web or --where server)
        C->>A: Multipart (<= 50 MB) or chunked upload sessions
        A->>D: Store originals and commit QUEUED job
        A-->>C: 202 with book ID
        W->>D: Claim oldest QUEUED job, extract & mark readable
        W->>D: Run local Kokoro or whisper-cli + align + FFmpeg
        W->>D: Commit READY and remove scratch files
        A-->>C: SSE signals library refresh
    else PC processing (--where pc)
        C->>L: Stage job in XDG state dir & spawn detached setsid worker
        C-->>C: Return stable client_job_id immediately
        L->>L: Extract, run local Kokoro or whisper-cli, align, FFmpeg, validate_bundle
        L->>A: Upload finished bundle via /uploads + POST /books/publish (idempotent)
        A->>D: Validate bundle, commit READY + published_imports atomically
        A-->>L: 201 Created (or 200 on replay) with server book_id
        L->>L: Clean local work dir only after confirmed READY
    end
```

### Explicit execution location (no default, no cross-machine fallback)

Every `cadence push` requires `--where pc` or `--where server`. There is no default, no saved last choice and no silent fallback between machines.

- **PC jobs (`--where pc`)** stage inputs under `~/.local/state/cadence/jobs/<client_job_id>/` (respecting `XDG_STATE_HOME`), hold a per-job `flock` lock and spawn a detached background process (`cadence worker <id>` with `setsid()`) that survives closing the terminal or agent session. Processing runs completely offline when the server is unreachable; finished output stays in `waiting_to_upload` and retries publication automatically with backoff (or immediately via `cadence retry <id>`). `POST /api/v1/books/publish` is idempotent by `client_job_id`, so lost replies or retries never duplicate books. Local work directories are cleaned only after publication is confirmed `READY`.
- **Server jobs (web or `--where server`)** serialize one job at a time via SQLite `UPDATE ... RETURNING`. Interrupted `PROCESSING` jobs reset to `QUEUED` on restart. Failed jobs preserve inputs and checkpoints for `cadence retry <book_id>` or the web Retry button. Retrying an unfinished pre-migration hosted job cleans old scratch files and migrates it to local Kokoro (`am_michael` unless a valid Kokoro voice was set).

## Extracted text

Shared extraction lives in [crates/pipeline/src/extract.rs](crates/pipeline/src/extract.rs), [epub.rs](crates/pipeline/src/extract/epub.rs) and [pdf.rs](crates/pipeline/src/extract/pdf.rs).

- **EPUB** streams entries via `unzip`, parses OPF/NCX/NAV with `quick-xml` and reads XHTML with `scraper`. Spine order determines sequence. When a single spine XHTML document hosts multiple TOC `#fragment` targets, the extractor splits chapters at those element IDs and deduplicates nested TOC headings. Inline footnote links (superscript notes and internal `#` note links/brackets) are excluded from spoken sentences while preserving original EPUB markup for Reading mode. NCX dot-leader tails are trimmed. Embedded JPEG/PNG covers (including `<meta name="cover">` with either attribute order) are extracted. Each sentence records archive href, byte progression and a 24-char prefix/suffix text quote.
- **PDF** uses Poppler's `pdftotext -bbox-layout`. It reads blocks in Poppler order, collapses dot-leader runs, strips repeated margin lines, numeric page labels, and per-chapter even/odd running headers, joins hyphenated wraps and unions participating word boxes. Coordinates are fractions of page width and height from top-left. Page numbers begin at one. `pdftoppm` renders page 1 for the cover. No selectable text yields `NO_TEXT_LAYER`.
- **Markdown and text** generate escaped HTML with fixed tags in Rust. Headings at levels 1 and 2 start chapters; plain text gets one `Beginning` section. Raw HTML cannot supply active markup.

Sentence IDs, chapter indices and paragraph indices start at zero. The splitter guards against punctuation-only segments (such as bare `.` tokens from table-of-contents dot leaders), handles common abbreviations, initials, decimals and East Asian punctuation, and caps segments at 450 UTF-8 bytes.

### How PDF chapters are chosen

1. **Document outline (`pdftohtml`).** Unwraps book-level wrappers, expands parts containing chapters, matches titles on destination pages and rejects weak/disordered outlines.
2. **Typography.** Estimates line type size from median word-box height relative to length-weighted body text; promotes repeated short headings ≥ 20% taller than body text while excluding drop caps, running heads and contents listings.
3. **Explicit labels.** Recognizes patterns like `Chapter One`, `Part II`, `Prologue` and Roman numeral sequences when typography is inconclusive.
4. **No evidence.** Keeps one continuous `Beginning` section. A long PDF is **never** split arbitrarily by page count (e.g., never every 15 pages).

## Audio and timing

```mermaid
flowchart TD
    Extract[Extracted sentences] --> Input{Companion recording}
    Input -->|No| Kokoro["Local Kokoro-82M (loqui-g2p + ONNX Runtime CPU)"]
    Kokoro --> PCM["24 kHz mono PCM checkpoint per sentence (scratch/kokoro-v1/<variant>/<voice>/)"]
    PCM --> Sum[Accumulate exact sample counts]
    Input -->|Yes| Parts[15 minute 16 kHz mono WAV parts]
    Parts --> Whisper["whisper-cli v1.9.6 (-ojf -nfa -dtw <preset>)"]
    Whisper --> Cache["Word timestamp checkpoints (scratch/whisper/<model>/)"]
    Cache --> Match[Match words and interpolate gaps]
    Sum --> Encode[FFmpeg loudnorm -16 LUFS, 24 kHz mono 56 kbps AAC, chapter tags, faststart]
    Match --> Encode
    Encode --> Validate["validate_bundle + manifest.json + text-free timeline.json"]
```

- **Kokoro-82M narration (`crates/pipeline/src/kokoro.rs`):** Text is phonemized in pure Rust via `loqui-g2p` 0.4.0 (MIT, bundled Misaki English lexicons + embedded neural fallback—no `espeak-ng` or GPL dependency) and synthesized with ONNX Runtime CPU (`ort`, Apache-2.0) using pinned weights from `onnx-community/Kokoro-82M-v1.0-ONNX` (default `quantized`, optional `fp32`; default voice `am_michael`). Each sentence produces a 24 kHz signed 16-bit mono PCM checkpoint (`48 bytes = 1 ms`). Summing preceding bytes before dividing by 48 gives drift-free millisecond start times.
- **Whisper companion alignment (`crates/pipeline/src/whisper.rs`, `crates/pipeline/src/audio.rs`):** FFmpeg splits the recording into 15-minute 16 kHz mono WAV chunks. `whisper-cli` (`ggml-org/whisper.cpp` `v1.9.6`) runs as a child process with `-ojf -nfa -dtw <preset>` (and exits immediately afterward, returning all ~1 GB of model memory to the OS). BPE subword tokens are reassembled into words using DTW centisecond timestamps (`t_dtw * 10` ms, falling back to `offsets.from` when `t_dtw < 0`). The aligner matches up to 10 leading words per sentence with edit distance, lookahead/lookback guards and gap interpolation; final mastering encodes the original recording.
- **Mastering & validation (`crates/pipeline/src/audio/bundle.rs`):** Both paths pad to a 100 ms frame before FFmpeg single-pass `loudnorm` (`-16 LUFS`), trim to exact duration, encode 24 kHz mono AAC at 56 kbps with chapter markers and `faststart`, and run `validate_bundle` (checking source, `ffprobe` audio duration, manifest/timeline parity, and text-free Watch timeline).

## Self-hosted inference and benchmarks

**Important distinction:** All measurements below ran locally on a Linux desktop (**AMD Ryzen 7 9800X3D**, 16 hardware threads, 32 GB RAM). Container measurements used Podman with `--cpus` and `--memory`/`--memory-swap` cgroup ceilings against the hardened `localhost/cadence:local-check` image (`--read-only`, `--network=none`). Real VPS vCPU throughput and shared-host contention have **not** been measured directly because deployment stayed local. Ten-hour figures are **linear projections** from the measured 2–5 minute samples, not measured 10-hour runs.

### Measured on native Linux PC (Ryzen 7 9800X3D, `CADENCE_THREADS=8`)

| Engine & Variant | Measured Sample | Measured Wall Time | Measured Speed | Peak RSS | Peak / Final Disk | `/books` API p50 / max | Projected 10-Hour Book* |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Kokoro `quantized` (`am_michael`) | 286.0 s prose | 20.44 s | 14.0× RT | 746.6 MB | 27.7 / 1.79 MB | 1.2 / 1.9 ms | ~42.9 min |
| Kokoro `fp32` (`am_michael`) | 286.5 s prose | 20.17 s | 14.2× RT | 822.8 MB | 28.0 / 1.79 MB | 1.2 / 1.8 ms | ~42.2 min |
| Whisper `small.en` | 300.0 s real LibriVox | 21.03 s | 14.3× RT | 1,027.0 MB | 12.3 / 3.0 MB | 1.5 / 5.5 ms | ~42.1 min |
| Whisper `turbo` (`q5_0`) | 300.0 s real LibriVox | 79.79 s | 3.8× RT | 1,130.1 MB | 12.3 / 3.0 MB | 1.2 / 3.4 ms | ~159.6 min |
| Full real book: *The Machine That Saved the World* (`small.en`, EPUB + M4B) | 96.7 min (5,802 s) | 434.24 s (7m 14s) | 13.37× RT | — | — | — | ~44.9 min |

### Measured inside VPS-capped Podman container (`localhost/cadence:local-check`, `CADENCE_THREADS=2`)

| Scenario & Limits | Measured Sample | Measured Wall Time | Measured Speed | Cgroup Peak RAM | `/books` API p50 / max | Projected 10-Hour Book* |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Old `1.5 CPU / 1g` — Kokoro `quantized` | 142.3 s prose | 17.51 s (OOM-killed on prior run) | 8.13× RT | **1,024.0 MB** (100% cap) | 1.3 / 8.8 ms | ~1.23 hr (unsafe) |
| Old `1.5 CPU / 1g` — Whisper `small.en` | 120.0 s LibriVox | 25.70 s | 4.67× RT | **1,017.4 MB** (99.4% cap) | 1.3 / 23.5 ms | ~2.14 hr (unsafe) |
| **Tuned `2.0 CPU / 2g`** — Kokoro `quantized` | 142.3 s prose | 15.10 s | 9.42× RT | 1,171.0 MB | 1.4 / 2.3 ms | ~1.06 hr |
| **Tuned `2.0 CPU / 2g`** — Kokoro `fp32` | 142.5 s prose | 20.52 s | 6.95× RT | 627.0 MB | 1.3 / 2.0 ms | ~1.44 hr |
| **Tuned `2.0 CPU / 2g`** — Whisper `small.en` | 120.0 s LibriVox | 19.62 s | 6.12× RT | 989.4 MB | 1.4 / 2.0 ms | ~1.64 hr |
| **Tuned `2.0 CPU / 2g`** — Whisper `turbo` | 120.0 s LibriVox | 94.97 s | 1.26× RT | 1,085.5 MB | 1.1 / 2.1 ms | ~7.91 hr |

*\*Linear projections scale wall time proportionally to audio length; actual 10-hour synthesis also temporarily holds ~3.5 GB of intermediate PCM checkpoints until FFmpeg mastering finishes and cleans `scratch/`. A 10-hour finished 56 kbps M4A is ~252 MB.*

Because the old `1g` limit OOM-killed Kokoro and squeezed Whisper `small.en` to 99.4% of RAM, `deploy/docker-compose.yml` is tuned to **`mem_limit: 2g`** and **`cpus: "2.0"`** (keeping peak cgroup memory ≤ 58% of limit and API latency ≤ 2.3 ms).

## Reading position

```mermaid
flowchart LR
    Time[Whole-book milliseconds] -->|Binary search| Sentence[Sentence ID]
    Sentence --> EPUB[EPUB href and quote]
    Sentence --> PDF[PDF page and bounding box]
    Sentence --> HTML[HTML span]
    EPUB -->|Visible quote or progression| Sentence
    PDF -->|First mapped sentence| Sentence
    HTML -->|Visible or tapped span| Sentence
    Sentence -->|Seek to start| Time
```

The [manifest types](crates/core/src/lib.rs) define the wire format. The Watch timeline leaves out anchors and sets each text field to an empty string. The iPhone uses Readium 3.5.0 with a local `GCDHTTPServer`, PDFKit (`PDFDestination` framing) and `WKWebView`; all three iOS readers guard passive opens with user-interaction detection (`TouchObserver` for EPUB/PDF and `touchstart` for HTML) so opening Reading never overwrites the saved offset. The browser uses epub.js, PDF.js and the same server-generated HTML.

### How to check timing

Run `./scripts/check-timelines.sh` from the repo root. It sends the same four sentences through EPUB, PDF, Markdown and text, with and without companion audio, using a temporary server database, the real job queue, FFmpeg, and seeded checkpoints. TypeScript and Swift (local or Swift 6.2 Podman) both verify playback positions and untimed bookmarks. For low-level M4A transition accuracy and 15-minute alignment boundaries, run `cargo test --locked -p cadence-pipeline audio::pipeline_tests`. For real-model offline inference verification (requires provisioned models), run `cargo test --locked -p cadence-pipeline -- --ignored`.

## Storage and replay

The [schema](crates/server/schema.sql) is applied at startup using WAL, `synchronous=FULL`, foreign keys, a 5-second busy timeout and one serialized SQLite connection.

| Table | Role |
| --- | --- |
| `books` | Book ID, metadata, source hash, sizes, readiness and deletion time |
| `jobs` | One row per book with status, stage, percentage, attempts and last error |
| `reading_progress` | Winning progress event per book |
| `bookmarks` | Winning event per bookmark UUID including removals |
| `upload_sessions` | File role, name, total size and 24-hour expiry |
| `sync_log` | Monotonic sequence, unique incoming event ID, entity key and winning payload |
| `published_imports` | Idempotent `client_job_id -> book_id` map for PC-published bundles |

```text
data/
  db/cadence.db                    SQLite and live WAL sidecars
  models/
    kokoro-v1/                     tokenizer.json, am_michael.bin, model_quantized.onnx[, model.onnx]
    whisper/                       ggml-small.en.bin[, ggml-large-v3-turbo-q5_0.bin]
  uploads/<id>/0                   Numbered 10 MB parts, expired after 24 hours
  books/<id>/
    source.<ext>                   Original bytes (.markdown normalized to .md)
    cover.jpg                      Optional
    rendered.html                  Markdown and text
    manifest.json                  Full timing and anchors
    timeline.json                  Watch text-free timing
    audio.m4a                      Final recording
    companion                      Retained until success
    scratch/                       Checkpoints until success
      kokoro-v1/<variant>/<voice>/<id>.pcm
      whisper/<model>/<part>.json
  backups/                         Daily checked database snapshots
```

### Offline reconciliation and Watch sync

```mermaid
sequenceDiagram
    participant W as Watch
    participant P as Phone
    participant S as Server
    W->>W: Save position and queue event in SQLite
    W-->>P: Relay same event ID when paired
    P->>P: Merge and queue
    W->>S: Submit pending events and cursor
    S-->>W: Acknowledgements, winners and new cursor
    P->>S: Submit relayed events and cursor
    S-->>P: Deduplicate IDs and return winners
```

Apple clients store library metadata, positions, bookmarks, pending events and sync cursor in GRDB SQLite, with whole-book media under Application Support. The browser uses `localStorage` for state/outbox, Cache Storage for explicitly saved books and a service worker for the app shell.

Pending writes coalesce by entity. The server normalizes UTC timestamps to milliseconds and orders by `updated_at`, `client_seq`, then `event_id` lexicographically. Replayed IDs are acknowledged without repeating mutations. Clients remove only acknowledged events so a delayed ack for an older checkpoint can never discard a newer pause. See [the API contract](docs/API.md) for request and response shapes.
