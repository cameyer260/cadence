# Cadence — System Architecture

This document describes the system design for **Cadence**: a single-container **100% Rust** backend running on your Hostinger VPS behind Cloudflare Tunnel and Cloudflare Access, paired with external audio APIs, a compiled Web UI, a native Rust CLI + agent skill, and native iOS and Apple Watch apps.

---

## 1. System Context & Network Topology

Cadence reuses your existing `cloudflared` tunnel (`admin-dashboard`) and Cloudflare Zero Trust account (`noisy-cake-3c9a`), routing `books.christophermeyer.dev` to `127.0.0.1:3100`. No public ports are opened on the VPS; SSH stays strictly over Tailscale (`agent-vps`). All heavy audio work runs on fast external APIs over outbound HTTPS, keeping the VPS lightweight and idle RAM around ~30–50 MB.

```mermaid
flowchart TB
    subgraph Clients["Client Devices"]
        iOS["iPhone App (SwiftUI + Readium + PDFKit + AVPlayer)"]
        Watch["Apple Watch App (watchOS + AVPlayer)"]
        Browser["Web Browser (Admin UI + Synced Web Reader)"]
        CLI["Linux / macOS Terminal (cadence Rust CLI + Agent Skill)"]
    end

    subgraph Edge["Cloudflare Edge (books.christophermeyer.dev)"]
        CFAccess["Cloudflare Access Dual Policy"]
        CFWeb["Policy 1: Allow Google Login (Browser)"]
        CFService["Policy 2: Service Auth Token (iOS / Watch / CLI)"]
        CFTunnel["Cloudflare Tunnel"]
        CFAccess --> CFWeb
        CFAccess --> CFService
        CFWeb --> CFTunnel
        CFService --> CFTunnel
    end

    subgraph VPS["Hostinger VPS (Ubuntu 24.04 · 2 EPYC vCPU · 8 GB RAM · 100 GB Disk · No Swap)"]
        Cloudflared["cloudflared Connector (dev systemd user service)"]
        ExistingAdmin["Existing admin-dashboard (127.0.0.1:3000)"]

        subgraph CadenceContainer["Single Rust Docker Container (cadence-server · 127.0.0.1:3100)"]
            Server["Rust axum API + Static Web UI + Background Job Runner"]
            Extract["Rust Extractors (epub / pdfium-render / pulldown-cmark)"]
            AudioPipe["Audio Pipeline (reqwest + Fuzzy Aligner + ffmpeg)"]
            Server --> Extract
            Server --> AudioPipe
        end

        DB[("SQLite WAL (cadence.db)")]
        Media[("Book & Audio Volume (/var/lib/cadence/books)")]

        Server <--> DB
        Server <--> Media
        Cloudflared --> ExistingAdmin
        Cloudflared --> Server
    end

    subgraph ExternalAPIs["External Audio APIs (Outbound HTTPS)"]
        GoogleTTS["Google Cloud Chirp 3 HD (1M free chars/mo)"]
        DeepInfra["DeepInfra (Kokoro-82M / Orpheus-3B)"]
        Groq["Groq Whisper Large v3 Turbo ($0.04/hr alignment)"]
    end

    Browser -->|"HTTPS + CF Session Cookie"| CFAccess
    CLI -->|"HTTPS + CF Service Token"| CFAccess
    iOS -->|"HTTPS + CF Service Token"| CFAccess
    Watch -->|"Wi-Fi / LTE + CF Service Token"| CFAccess
    Watch <-->|"WatchConnectivity (Progress & Credentials Relay)"| iOS
    CFTunnel <-->|"Outbound Encrypted Tunnel"| Cloudflared
    AudioPipe -->|"TTS Synthesis"| GoogleTTS
    AudioPipe -->|"TTS Synthesis"| DeepInfra
    AudioPipe -->|"Human Audiobook Transcription"| Groq
```

---

## 2. Component Breakdown

Everything lives in one repository with a shared Rust workspace and zero Python runtime:

| Component | Stack | Responsibilities |
|---|---|---|
| **`crates/core`** | Rust | Shared DTOs, canonical sentence/anchor models, sync delta payloads, and chunked upload helpers shared between server and CLI. |
| **`crates/server`** | Rust (`axum`, `tokio`, `sqlx` SQLite WAL, `reqwest`, `epub`/`scraper`, `pdfium-render`, `pulldown-cmark`, `ffmpeg` CLI, `jsonwebtoken`) | Single VPS binary/container (~30–50 MB idle RAM). Serves REST + SSE API and compiled static Web SPA; validates Cloudflare Access headers; extracts EPUB/PDF/Markdown text and format anchors; runs async TTS synthesis or Groq Whisper forced alignment; stitches whole-book `.m4a` + `manifest.json`; serves HTTP `Range` downloads and `/api/v1/sync`. |
| **`crates/cli`** | Rust (`clap`, `reqwest`, `indicatif`) | Native `cadence` binary (`~/.local/bin/cadence`) for Linux/macOS. Uploads books (plus optional companion `.m4b`/`.mp3`) with automatic >50 MB chunking, streams live SSE processing status (`--watch`), lists and deletes books. |
| **`skills/cadence/`** | Agent Skill (`SKILL.md`) | Linked into `~/.agents/skills/` and connected harnesses so AI assistants can run `cadence push`, `cadence ls`, and `cadence status` cleanly on your behalf. |
| **`web/`** | TypeScript + React + Vite + Tailwind (`epub.js`, `pdfjs-dist`, `marked`) | Compiled static SPA served directly by `cadence-server`. Drag-and-drop upload (ebook + optional companion audio), live job progress, metadata/cover editing, disk usage indicator, and synced Web Listening & Reading Modes. |
| **`apple/CadenceKit`** | Swift Package (`GRDB.swift`, `URLSession`, Keychain, `NWPathMonitor`) | Shared core for iOS and watchOS: local SQLite cache, persistent Outbox sync engine, authenticated whole-book background downloads, and canonical anchor resolution. |
| **`apple/CadenceiOS`** | SwiftUI + `Readium Swift Toolkit` + `PDFKit` + `WKWebView` + `AVFoundation` + `MediaPlayer` | Native iPhone app: Cloud vs. Downloaded library, whole-book downloads, Listening Mode (background `AVPlayer`, Lock Screen/Now Playing ±15s, live sentence highlighting), Reading Mode (EPUB, PDF + Reflowable toggle, Markdown, bookmarks), and seamless mode handoff. |
| **`apple/CadenceWatch`** | SwiftUI + `AVFoundation` + `WatchConnectivity` + `WidgetKit` | Standalone watchOS offline audiobook player: browse cloud/local books, direct Wi-Fi/Cellular whole-book audio downloads, offline AirPods playback, ±15s/speed/sleep timer, complication, and hybrid sync. |

---

## 3. Book Ingestion, TTS & Whisper Alignment Pipeline

Both audio paths—**external TTS** (when uploading only an ebook) and **human audiobook alignment** (when uploading an ebook paired with an `.m4b`/`.mp3`)—produce the exact same final artifacts per book: one whole-book mono AAC `audio.m4a` and one `manifest.json`.

```mermaid
sequenceDiagram
    actor User
    participant Client as Web UI or cadence CLI
    participant Server as cadence-server (Rust)
    participant DB as SQLite (WAL)
    participant API as External Audio API (TTS or Groq)

    User->>Client: Upload EPUB / PDF / MD (+ optional .m4b/.mp3)
    alt Any file > 50 MB (bypass Cloudflare 100 MB cap)
        Client->>Server: POST /api/v1/uploads, PUT 10 MB chunks, POST complete
    else Files <= 50 MB
        Client->>Server: POST /api/v1/books (multipart)
    end

    Server->>DB: Insert book (PROCESSING) + job row
    Server-->>Client: 202 Accepted (book_id, SSE events URL)

    Server->>Server: Extract text, chapters, sentences, format anchors, cover.jpg
    Server-->>Client: SSE event - Extracted (Reading Mode ready)

    alt Path A: Ebook Only (External TTS API)
        loop Parallel sentence batches (cached locally for safe retry)
            Server->>API: Synthesize text via Google Chirp 3 HD or DeepInfra (Kokoro / Orpheus)
            API-->>Server: Audio bytes per sentence / batch
        end
        Server->>Server: Measure exact sentence start_ms / end_ms
        Server->>Server: Stitch + normalize via ffmpeg into whole-book audio.m4a (-16 LUFS, +faststart)
    else Path B: Ebook + Human Audiobook (.m4b / .mp3)
        Server->>Server: Split audio into ~15 min mono FLAC/MP3 chunks via ffmpeg
        loop Parallel audio chunks
            Server->>API: Transcribe via Groq Whisper Large v3 Turbo (word timestamps)
            API-->>Server: Timestamped words JSON
        end
        Server->>Server: Run Rust fuzzy N-gram alignment matching transcript to book sentences
        Server->>Server: Normalize audio via ffmpeg into whole-book audio.m4a (-16 LUFS, +faststart)
    end

    Server->>Server: Write manifest.json + audio.m4a atomically (with chapter markers)
    Server->>DB: Mark book READY (duration_ms, audio_size_bytes) + append SYNC_LOG
    Server-->>Client: SSE event - Book READY (~1-2 min total)
```

### 3.1 Format Extraction in Rust
- **EPUB (`epub` / `zip` + `scraper`):** Reads the spine in order, maps TOC entries to chapters, cleans HTML into paragraphs and sentences, extracts embedded cover art, and stores each sentence's `href`, intra-chapter `progression` (`0.0–1.0`), and W3C `TextQuote` (`exact`, 24-char `prefix`, 24-char `suffix`) for Readium lookup.
- **PDF (`pdfium-render`):** Extracts page text spans with exact coordinates, sorts multi-column layouts in reading order, strips repeating top/bottom margin headers/footers/page numbers, de-hyphenates wrapped line breaks, maps chapters from PDF bookmarks (or ~15-page sections if none exist), renders page 1 to `cover.jpg`, and stores each sentence's `page_number` and normalized bounding box `[x0, y0, x1, y1]`. Flags scanned image-only PDFs with no text layer clearly as `NO_TEXT_LAYER`.
- **Markdown / Plain Text (`pulldown-cmark`):** Splits sections on `#` / `##` headings, strips Markdown syntax for spoken text, and emits clean pre-sanitized HTML containing `data-sid="s{id}"` spans for exact 1:1 Listening ↔ Reading mapping.

### 3.2 External Audio Providers & Retry Safety
- **TTS Provider Config (env vars):**
  - `TTS_DEFAULT_PROVIDER`: `google-chirp3` | `deepinfra-kokoro` | `deepinfra-orpheus`
  - **Google Cloud Chirp 3: HD** — first 1,000,000 characters/month free (~1.8 novels/month), then $30/1M chars. Uses natural HD default voice (optional override).
  - **DeepInfra** — single API key supporting both `hexgrad/Kokoro-82M` ($0.99/1M chars ≈ ~$0.55/novel) and `canopylabs/orpheus-3b-0.1-ft` ($7.00/1M chars ≈ ~$3.85/novel) via an OpenAI-compatible REST endpoint.
- **Groq Whisper Alignment:**
  - Uses `whisper-large-v3-turbo` ($0.04/audio hour ≈ ~$0.40 for a 10-hour human audiobook) returning word-level timestamps.
  - Rust fuzzy N-gram sequence aligner walks the transcript against normalized book sentences using a sliding window + edit-distance scoring—cleanly skipping narrator publisher intros/outros and handling minor wording differences between print and audio editions without drifting off track.
- **Checkpoint Safety:** Intermediate chunk audio/transcript responses are cached in a scratch folder during book processing so if an external API call fails transiently, retries reuse completed chunks rather than re-paying for them.
- **Output Audio:** One whole-book mono AAC `.m4a` (`48–64 kbps`, `24 kHz`, `-16 LUFS`, `+faststart`, embedded chapter markers) — ~220–290 MB for a 10-hour book.

---

## 4. Two-Mode Sync Bridge (`Listening` ↔ `Reading`)

Listening Mode displays extracted text with live sentence highlighting, while Reading Mode renders the original file plainly (preserving images, charts, and layout). Both modes stay anchored to the exact same sentence through `manifest.json`.

```mermaid
flowchart LR
    subgraph Canonical["Canonical Book Manifest (manifest.json)"]
        SID["Canonical Position: (book_id, sentence_id, audio_offset_ms)"]
        Timing["Audio Timing: start_ms, end_ms"]
        Anchors["Format Anchors (by Format)"]
        SID --> Timing
        SID --> Anchors
    end

    subgraph Listening["Listening Mode (iOS · Watch · Web)"]
        Player["AVPlayer / HTML5 Audio (single audio.m4a)"]
        Transcript["Extracted Text View (Active Sentence Highlight + Tap Sentence to Jump)"]
        Player <-->|"100ms Time Observer and Binary Search start_ms / end_ms"| Transcript
    end

    subgraph Reading["Reading Mode (iOS · Web)"]
        EPUB["EPUB: Readium Swift / epub.js"]
        PDF["PDF: PDFKit / PDF.js"]
        MD["Markdown: Styled HTML Renderer"]
    end

    Timing <--> Player
    Anchors <-->|"href + progression + TextQuote"| EPUB
    Anchors <-->|"page_number + normalized bbox"| PDF
    Anchors <-->|"1:1 data-sid attribute"| MD
```

### 4.1 Canonical `manifest.json` Schema
```json
{
  "book_id": "01JFN9X3W8K2M7Q4R5T6V8W9YZ",
  "format": "epub",
  "audio_source": "tts:deepinfra-kokoro",
  "duration_ms": 34812400,
  "chapters": [
    { "index": 0, "title": "Chapter 1: Into the Woods", "sentence_start": 0, "sentence_end": 184, "start_ms": 0, "end_ms": 842310 }
  ],
  "sentences": [
    {
      "id": 0,
      "chapter_index": 0,
      "paragraph_index": 0,
      "text": "The train pulled out of Boston just before midnight.",
      "start_ms": 0,
      "end_ms": 3420,
      "anchor": {
        "epub": {
          "href": "OEBPS/Text/ch01.xhtml",
          "progression": 0.0124,
          "quote": {
            "exact": "The train pulled out of Boston just before midnight.",
            "prefix": "Chapter 1 ",
            "suffix": " Snow clung to the"
          }
        }
      }
    }
  ]
}
```

For **PDF**, `anchor` stores `{"pdf": {"page_number": 14, "bbox": [0.112, 0.245, 0.884, 0.298]}}`.  
For **Markdown**, `anchor` stores `{"markdown": {"element_id": "s0"}}`.

### 4.2 Switching Modes
- **Listening → Reading:** Pause `AVPlayer` → look up `sentences[sentence_id].anchor` → jump Readium (`Locator`), PDFKit (`page_number` + brief soft highlight flash on `bbox`), or Markdown HTML (`#s{id}`).
- **Reading → Listening:** Read visible Readium location (`href` + `progression` / viewport text), PDFKit visible `page_number`, or topmost Markdown `[data-sid]` → map to nearest `sentence_id` → open Listening Mode highlighted on that sentence and seek `AVPlayer` to `start_ms`.

---

## 5. Data Model & On-Disk Storage Layout

### 5.1 Lean SQLite Schema (WAL Mode — 6 Tables)

SQLite runs with `PRAGMA journal_mode=WAL;`, `PRAGMA foreign_keys=ON;`, and `PRAGMA busy_timeout=5000;`.

```mermaid
erDiagram
    BOOKS {
        TEXT id PK
        TEXT title
        TEXT author
        TEXT format
        TEXT source_filename
        TEXT source_sha256
        INTEGER source_size_bytes
        TEXT audio_source
        TEXT status
        TEXT error_code
        TEXT error_message
        INTEGER chapter_count
        INTEGER sentence_count
        INTEGER duration_ms
        INTEGER audio_size_bytes
        TEXT created_at
        TEXT updated_at
        TEXT deleted_at
    }

    JOBS {
        INTEGER id PK
        TEXT book_id FK
        TEXT job_type
        TEXT status
        INTEGER progress_pct
        TEXT stage_label
        INTEGER attempts
        TEXT last_error
        TEXT created_at
        TEXT started_at
        TEXT finished_at
    }

    READING_PROGRESS {
        TEXT book_id PK,FK
        INTEGER chapter_index
        INTEGER sentence_id
        INTEGER audio_offset_ms
        REAL overall_progression
        TEXT format_locator_json
        TEXT last_mode
        TEXT device_name
        INTEGER client_seq
        TEXT updated_at
    }

    BOOKMARKS {
        TEXT id PK
        TEXT book_id FK
        INTEGER chapter_index
        INTEGER sentence_id
        TEXT label
        TEXT format_locator_json
        TEXT device_name
        TEXT created_at
        TEXT updated_at
        TEXT deleted_at
    }

    UPLOAD_SESSIONS {
        TEXT id PK
        TEXT filename
        TEXT file_role
        INTEGER total_size_bytes
        INTEGER chunk_size_bytes
        INTEGER received_chunks
        TEXT metadata_json
        TEXT expires_at
    }

    SYNC_LOG {
        INTEGER seq PK
        TEXT entity_type
        TEXT entity_id
        TEXT action
        TEXT device_name
        TEXT created_at
    }

    BOOKS ||--o{ JOBS : "processed_by"
    BOOKS ||--o| READING_PROGRESS : "tracks"
    BOOKS ||--o{ BOOKMARKS : "has"
```

### 5.2 VPS Storage Layout (`/var/lib/cadence`)
```text
/var/lib/cadence/
├── db/
│   ├── cadence.db               # SQLite database (WAL mode)
│   ├── cadence.db-wal
│   └── cadence.db-shm
├── uploads/
│   └── <upload_session_id>/     # Temporary 10 MB upload chunks + TTS/Whisper scratch cache
├── books/
│   └── <book_ulid>/
│       ├── source.<epub|pdf|md> # Original file for Reading Mode
│       ├── cover.jpg            # 600px JPEG cover thumbnail
│       ├── rendered.html        # For Markdown: pre-sanitized HTML with data-sid spans
│       ├── manifest.json        # Chapters, sentences, audio timestamps & Reading anchors
│       └── audio.m4a            # Whole-book mono AAC audio (48-64 kbps, +faststart)
└── backups/
    └── cadence-YYYY-MM-DD.db    # Rolling 14-day nightly VACUUM INTO snapshots
```

---

## 6. Offline-First Sync Protocol

`CadenceiOS` and `CadenceWatch` share `CadenceKit`, backed by local SQLite (`GRDB.swift`) with a persistent `outbox_events` table. All progress and bookmark writes save locally immediately and sync asynchronously when online.

```mermaid
sequenceDiagram
    participant Watch as Apple Watch (Offline Walk)
    participant iPhone as iPhone (Local GRDB + Outbox)
    participant Server as cadence-server (/api/v1/sync)

    Note over Watch: Phone-free walk playing Ch 5 (14:20)
    Watch->>Watch: Save progress locally + enqueue Outbox event

    alt Watch has Wi-Fi / Cellular (Standalone)
        Watch->>Server: POST /api/v1/sync (since_seq + Watch outbox)
        Server->>Server: Deduplicate event_id, merge LWW + tombstones
        Server-->>Watch: 200 OK (new_seq + deltas)
    else Watch reconnects to paired iPhone first
        Watch->>iPhone: WatchConnectivity transferUserInfo / applicationContext
        iPhone->>iPhone: Merge Watch progress into local DB + Outbox
    end

    Note over iPhone: iPhone regains connectivity (NWPathMonitor satisfied)
    iPhone->>Server: POST /api/v1/sync (since_seq + iPhone outbox)
    Server->>Server: Deduplicate event_id, merge progress & bookmarks
    Server-->>iPhone: 200 OK (new_seq + book/progress/bookmark deltas)
    iPhone->>iPhone: Clear acked outbox rows and refresh UI
```

### Sync & Conflict Rules
- **Idempotent Events:** Each outbox operation carries a client UUID (`event_id`) so retries after dropped connections never duplicate mutations.
- **Progress Merging:** Only active playback/reading movement creates a progress mutation (opening a book passively will not overwrite newer progress). Conflicts use UTC `updated_at` (tie-broken by `client_seq`). If a pulled update differs from an unsynced local session by >2 minutes or another chapter, the app displays a quick non-blocking banner (*"Resume from Watch at Ch. 5, 14:20?"*).
- **Bookmarks Merging:** UUID-keyed records with `deleted_at` soft-delete tombstones merge cleanly across devices without losing concurrent edits.

---

## 7. HTTP & SSE API Surface

Served under `/api/v1` at `https://books.christophermeyer.dev`:

| Method & Path | Purpose | Notes |
|---|---|---|
| `GET /api/v1/health` | Health & disk space check | Reports SQLite status, active jobs, and free VPS disk space. |
| `POST /api/v1/books` | Direct upload (<=50 MB) | Multipart: `book`, optional `audio` (`.m4b`/`.mp3`), optional `provider`, `title`, `author`. |
| `POST /api/v1/uploads` | Start chunked upload (>50 MB) | Returns `upload_id` & `chunk_size_bytes` (10 MB) for large PDFs or audiobooks. |
| `PUT /api/v1/uploads/{id}/chunks/{n}` | Upload single chunk | Idempotent chunk write. |
| `POST /api/v1/uploads/{id}/complete` | Finalize upload & start processing | Links optional book + audio upload sessions and enqueues processing job. |
| `GET /api/v1/books` | List cloud library | Returns metadata, status, size, duration, and current progress. |
| `GET /api/v1/books/{id}` | Single book details | Includes processing progress, chapter list summary, and bookmarks. |
| `PATCH /api/v1/books/{id}` | Edit metadata / cover | Updates title, author, or replaces `cover.jpg`. |
| `DELETE /api/v1/books/{id}` | Delete book | Records `SYNC_LOG` deletion tombstone and deletes files on disk. |
| `GET /api/v1/books/{id}/source` | Download original ebook | HTTP `Range` + `ETag` (for Readium, PDFKit, `PDF.js`). |
| `GET /api/v1/books/{id}/rendered` | Download Markdown HTML | Pre-sanitized HTML with `data-sid` anchors (Markdown books only). |
| `GET /api/v1/books/{id}/cover` | Fetch cover thumbnail | Cacheable JPEG with `ETag`. |
| `GET /api/v1/books/{id}/manifest` | Fetch `manifest.json` | Gzip/Brotli compressed whole-book chapters, sentences, timestamps & anchors. |
| `GET /api/v1/books/{id}/audio` | Stream / download `audio.m4a` | Full HTTP `Range` support for seeking and resumable iPhone/Watch downloads. |
| `GET /api/v1/events` | Server-Sent Events (SSE) | Live extraction, TTS, and Whisper alignment progress for Web UI and `cadence --watch`. |
| `POST /api/v1/jobs/{id}/retry` | Retry failed job | Re-runs failed book job reusing any cached chunk results. |
| `POST /api/v1/sync` | Bidirectional delta sync | Accepts outbox progress/bookmark batch + `since_seq`; returns `new_seq` + deltas. |

---

## 8. Authentication (Cloudflare Access Only)

Because the Hostinger VPS firewall drops all inbound traffic on the public IP, every request to `books.christophermeyer.dev` must pass through **Cloudflare Access** (team `noisy-cake-3c9a`)—eliminating the need for a separate custom token database or pairing portal:

1. **Web Browser Policy (`Allow`):** Identical to `admin.christophermeyer.dev` — `cameyer06@gmail.com` via Google login (email code fallback, 168-hour session). `cadence-server` verifies Cloudflare's `Cf-Access-Jwt-Assertion` header against Cloudflare's cached public JWKS.
2. **iOS, Apple Watch & CLI Policy (`Service Auth`):** One Cloudflare Access Service Token (`CF-Access-Client-Id` + `CF-Access-Client-Secret`). Requests with these headers bypass browser login redirects cleanly, working natively with `URLSession` background downloads, standalone Apple Watch cellular/Wi-Fi, and the `cadence` CLI.
3. **Device Attribution & Credential Storage:**
   - Clients send a lightweight `X-Device-Name` header (`iphone`, `watch`, `web`, `cli`) for progress sync attribution.
   - **CLI:** Stored in `~/.config/cadence/config.toml` (`chmod 600`).
   - **iPhone:** Entered once in Settings and saved in iOS Keychain (`kSecAttrAccessibleAfterFirstUnlock` for locked-screen background downloads/sync).
   - **Apple Watch:** Automatically synced from iPhone over `WatchConnectivity` into watchOS Keychain.

---

## 9. VPS Deployment & Operations

Designed directly for your Hostinger VPS (**Ubuntu 24.04.4 LTS · 2 AMD EPYC vCPUs · ~8 GB RAM · 100 GB disk · no swap · `dev` user in `docker` group**):

- **Single Container (`docker-compose.yml` under `/home/dev/projects/cadence`):**
  - `cadence-server` bound strictly to `127.0.0.1:3100:3100` with `restart: unless-stopped`, `mem_limit: 1g`, `cpus: "1.5"`.
  - Typical idle usage: **~30–50 MB RAM, ~0% CPU**; peaks modestly during `ffmpeg` audio stitching or PDF extraction—leaving massive headroom alongside `admin-dashboard` (`127.0.0.1:3000`).
  - API keys (`GOOGLE_CLOUD_TTS_KEY` / service account JSON, `DEEPINFRA_API_KEY`, `GROQ_API_KEY`) loaded from a `0600` `.env` file on the VPS (never committed to Git).
- **`cloudflared` Ingress:** Add `books.christophermeyer.dev` → `http://127.0.0.1:3100` to the existing `admin-dashboard` Cloudflare Tunnel.
- **Disk Budget & Backups (100 GB Host):**
  - Each 10-hour book uses ~250 MB (`audio.m4a` + source + manifest) → 100 full books fit in ~25–30 GB. `/api/v1/health` exposes free disk space to the Web UI.
  - A lightweight `dev` systemd user timer runs `sqlite3 /var/lib/cadence/db/cadence.db "VACUUM INTO '/var/lib/cadence/backups/cadence-$(date +%F).db'"` nightly (14-day rolling retention).

---

## 10. Apple Client & TestFlight Details

- **Background Audio (iOS & watchOS):** `AVAudioSession` configured with `.playback` and `.spokenAudio`; single `AVPlayer` playing the local whole-book `audio.m4a` (zero chapter-seam stutters); `MPNowPlayingInfoCenter` + `MPRemoteCommandCenter` bound for Play/Pause, ±15s skip, scrub bar, artwork, and chapter titles.
- **Whole-Book Downloads:** `URLSessionConfiguration.background` downloads `audio.m4a`, `manifest.json`, and (on iPhone) `source.<ext>` reliably with screen locked or wrist lowered, supporting resume via HTTP `Range`.
- **Reading Mode (iOS):** `Readium Swift Toolkit` for EPUB, `PDFKit` for PDF (plus Reflowable Text toggle), and themed `WKWebView` for Markdown.
- **Xcode / TestFlight:** Single Xcode workspace under `apple/` containing `CadenceKit`, `CadenceiOS`, and `CadenceWatch`; archived and uploaded to TestFlight from your local Mac via Xcode Organizer every 90 days.
