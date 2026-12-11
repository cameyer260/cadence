# Cadence

**A self-hosted, offline-first personal e-reader and audiobook platform for iPhone, Apple Watch, Web, and CLI.**

Upload an **EPUB**, **PDF**, or **Markdown** file once—from your browser, your terminal, or an AI agent skill—and Cadence prepares a synced book and audiobook on your VPS that you can download and use offline across your devices.

> **Docs:**
> - [PRD.md](./PRD.md) — Product requirements, Listening vs. Reading Mode UX, Apple Watch scope, sync behavior, and build workflow.
> - [ARCHITECTURE.md](./ARCHITECTURE.md) — System design, Mermaid diagrams, 100% Rust server pipeline, SQLite schema, API endpoints, and Cloudflare Access setup.

---

## What It Does

- **Listening Mode & Reading Mode:**
  - **Listening Mode** plays audio in the background with your phone locked (AirPods, Bluetooth, CarPlay, Lock Screen / Dynamic Island Play/Pause and ±15s skip). Opening the app shows the extracted text for where you are in the book with **real-time sentence highlighting**—tapping any sentence jumps the audio straight to that sentence.
  - **Reading Mode** renders EPUBs (**Readium Swift Toolkit** / `epub.js`), PDFs (**PDFKit** / `PDF.js`, plus an optional Reflowable Text toggle), and Markdown plainly so images, graphics, and formatting stay intact, with fonts/themes, TOC, and bookmarks.
  - **Fluid Switching:** Switch between Listening and Reading at any time—or finish listening on your Apple Watch during a walk and open the book on your iPhone—and pick up at the exact same spot.
- **Two Audio Paths (Same Seamless Output):**
  - **Ebook only → External TTS API (~1–2 min/book):** Synthesizes whole-book audio via **Google Cloud Chirp 3 HD** (first 1M chars/month free, ~1.8 novels/month) or **DeepInfra** (`Kokoro-82M` ~$0.55/novel, `Orpheus-3B` ~$3.85/novel).
  - **Ebook + Real Human Audiobook (`.m4b` / `.mp3`) → Whisper Alignment:** Upload an ebook together with a human audiobook file; Cadence transcribes word timestamps via **Groq Whisper** (~$0.40 per 10-hour book) and aligns them to your book's sentences in Rust.
- **Whole-Book Offline Downloads:** See which books live in the cloud vs. locally on your iPhone and Apple Watch, download full books with one tap, and remove local files anytime while keeping your cloud library and synced progress intact.
- **Standalone Apple Watch Player:** Download full audiobooks directly over Wi-Fi or Cellular, listen offline on AirPods without your iPhone, and sync progress back over `WatchConnectivity` or directly to your VPS.
- **Web Admin + Synced Web Reader (`books.christophermeyer.dev`):** Drag-and-drop uploads (auto-chunked >50 MB), live processing status, metadata/cover editing, and full synced Web Listening & Reading Modes behind your existing Cloudflare Access Google login.
- **Rust CLI (`cadence`) + Agent Skill:** Upload and manage books straight from your terminal, plus a `SKILL.md` linked across your agent harnesses so AI assistants can push and inspect books via `cadence`.

---

## Stack at a Glance

| Layer | Technology | Role |
|---|---|---|
| **Server & Pipeline** | **100% Rust** (`axum`, `tokio`, `sqlx` SQLite WAL, `reqwest`, `epub`/`scraper`, `pdfium-render`, `pulldown-cmark`, `ffmpeg`) | Single lightweight Docker container (~30–50 MB idle RAM) handling API, extraction, external TTS / Groq Whisper alignment, whole-book `.m4a` assembly, `/api/v1/sync`, and static Web UI hosting. |
| **CLI & Skill** | **Rust** (`clap`, `reqwest`, `indicatif`) + `skills/cadence/SKILL.md` | Native `cadence` binary for chunked HTTPS uploads and library management, linked as a reusable skill across agent harnesses. |
| **Web App** | TypeScript + React + Vite (`epub.js`, `PDF.js`, `marked`) | Upload/Library UI + Synced Web Listening & Reading Modes served from `cadence-server`. |
| **Apple Apps** | Swift + SwiftUI (`CadenceKit`, `GRDB.swift`, `Readium`, `PDFKit`, `AVFoundation`, `WatchConnectivity`) | Native iPhone reader/audiobook app + standalone Apple Watch offline audiobook player via TestFlight. |
| **Networking & Auth** | Cloudflare Tunnel (`cloudflared`) + Cloudflare Access | Reuses existing VPS tunnel (`127.0.0.1:3100`); Google login for browsers, one Cloudflare Access Service Token for iPhone, Apple Watch, and CLI. |

---

## Planned Repository Layout

```text
cadence/
├── PRD.md                   # Product specification
├── ARCHITECTURE.md          # System design & Mermaid diagrams
├── README.md                # Project overview
├── Cargo.toml               # Rust workspace manifest
├── crates/
│   ├── core/                # Shared DTOs, anchor/sync models, chunked upload logic
│   ├── server/              # Single Rust VPS binary (API, extractors, TTS/Whisper pipeline, static web host)
│   └── cli/                 # cadence CLI binary
├── skills/
│   └── cadence/
│       └── SKILL.md         # Agent skill wrapping the cadence CLI (linked across harnesses)
├── web/                     # TypeScript/React/Vite Web Admin + Synced Reader/Listener
├── apple/                   # Xcode workspace for iOS + watchOS
│   ├── Packages/CadenceKit/ # Shared Swift package (GRDB cache, Outbox sync, Keychain, API)
│   ├── CadenceiOS/          # iPhone app (Listening Mode + Readium/PDFKit/MD Reading Mode)
│   └── CadenceWatch/        # Apple Watch standalone offline audiobook player
└── deploy/
    ├── Dockerfile           # Single Rust + ffmpeg + pdfium container
    ├── docker-compose.yml   # Hostinger VPS stack (127.0.0.1:3100, restart: unless-stopped)
    ├── backup-db.sh         # Nightly SQLite VACUUM INTO rolling snapshot script
    └── deploy.sh            # VPS deployment script for `dev` user
```

---

## CLI Usage Preview

```bash
# One-time setup (saves URL + Cloudflare Access Service Token to ~/.config/cadence/config.toml, chmod 600)
cadence login

# Upload an EPUB, PDF, or Markdown file (auto-chunks >50 MB) and watch TTS progress live
cadence push ~/Downloads/dune.epub --watch

# Override TTS provider for a specific book (default comes from VPS config)
cadence push ~/Downloads/paper.pdf --provider deepinfra-orpheus

# Pair an ebook with a real human audiobook (aligned automatically via Groq Whisper)
cadence push ~/Downloads/dune.epub --audio ~/Downloads/dune.m4b --watch

# List library or check status
cadence ls
cadence status <book-id>
cadence rm <book-id>
```

---

## Deployment & Build Workflow

### 1. Local Build & Self-Validation
Build the entire project (`crates/`, `web/`, `apple/`, `skills/cadence/`, `deploy/`) in one cohesive pass on this machine and run all automated tests possible locally (Rust API/extraction/alignment tests, mocked TTS & Whisper tests, web build/UI checks, Swift package checks) before touching the VPS or Apple devices.

### 2. Deploy, Device Testing & Iteration
1. **VPS (`/home/dev/projects/cadence` on Hostinger VPS):**
   - Put external API keys (`GOOGLE_CLOUD_TTS_KEY`, `DEEPINFRA_API_KEY`, `GROQ_API_KEY`) in a `0600` `.env` file on the VPS.
   - Start the single `cadence-server` container on `127.0.0.1:3100` (`restart: unless-stopped`, coexisting cleanly with `admin-dashboard` on `127.0.0.1:3000`).
   - Add `books.christophermeyer.dev → http://127.0.0.1:3100` to the existing `admin-dashboard` Cloudflare Tunnel, and configure a Cloudflare Access Application with two policies: **Allow** (`cameyer06@gmail.com` via Google login) and **Service Auth** (one Service Token for iPhone, Apple Watch, and CLI).
   - Enable the nightly SQLite backup timer (`deploy/backup-db.sh`).
2. **CLI & Agent Skill:** Install `cadence` to `~/.local/bin/cadence`, run `cadence login`, and symlink `skills/cadence` into `~/.agents/skills/` and your agent harnesses.
3. **iPhone & Apple Watch (Local Mac + Xcode):** Open `apple/` in Xcode on your Mac, archive and upload to **TestFlight**, install on iPhone and Apple Watch, enter the Cloudflare Service Token once in iOS Settings (auto-relayed to Watch via `WatchConnectivity`), and iterate based on real-world use. Refresh the TestFlight build every 90 days.
