# Cadence — Product Requirements Document (PRD)

**Status:** v1.0  
**Owner:** Christopher Meyer  
**Platforms:** Native iOS, Native watchOS, Web (`books.christophermeyer.dev`), Linux/macOS CLI + Agent Skill  
**Backend:** Self-hosted Rust server on existing Hostinger VPS behind Cloudflare Tunnel & Cloudflare Access  
**Apple Distribution:** TestFlight (built on local Mac with Xcode; refreshed every 90 days)

---

## 1. Overview

**Cadence** is a self-hosted, offline-first personal e-reader and audiobook platform. Upload an **EPUB**, **PDF**, or **Markdown** file once—from the web or your terminal—and Cadence turns it into a synced book and audiobook you can download and use offline across your **iPhone**, **Apple Watch**, and **Web Browser**.

Every book supports two audio sources through the exact same experience:
1. **Ebook only → External TTS API:** Cadence extracts the book's text and synthesizes natural narration through fast, low-cost external TTS APIs (**Google Cloud Chirp 3 HD** or **DeepInfra Kokoro / Orpheus**), finishing a full novel in ~1–2 minutes without loading down the VPS.
2. **Ebook + Real Human Audiobook (`.m4b` / `.mp3`) → Whisper Alignment:** If you also have a human-narrated audiobook file, upload both together. Cadence transcribes the audio timestamps via **Groq Whisper** (~$0.40 for a 10-hour book) and aligns them to the ebook's sentences so you get real human narration with sentence highlighting and Reading/Listening sync.

### Core Goal
Do a small set of things exceptionally well, with zero bloat:
- Upload books easily (Web UI, CLI, or AI agent skill).
- Choose which books to download locally on iPhone and Apple Watch.
- Listen offline with screen-locked background playback and Lock Screen controls.
- Read books natively with their original formatting, images, and graphics intact.
- Switch effortlessly between **Listening Mode** and **Reading Mode** without losing your exact place.
- Keep reading/listening progress and bookmarks in sync across iPhone, Apple Watch, and Web, even after long offline stretches.

---

## 2. Format Scope & Non-Goals

### Supported Formats (v1)
| Input | Extensions | Reading Mode (iOS / Web) | Listening Mode |
|---|---|---|---|
| **EPUB** | `.epub` (EPUB 2 & 3, reflowable) | Native Readium Swift Toolkit / `epub.js` | Extracted text with active sentence highlight |
| **PDF** | `.pdf` (embedded text layer) | Native Apple PDFKit / `PDF.js` (plus optional Reflowable Text toggle) | Extracted text with active sentence highlight |
| **Markdown & Plain Text** | `.md`, `.markdown`, `.txt` | Clean styled HTML (matching EPUB typography & themes) | Extracted text with active sentence highlight |
| **Optional Companion Audio** | `.m4b`, `.mp3`, `.m4a` | Paired with an EPUB/PDF/MD above | Real human audio aligned to the book's sentences |

### Explicitly Out of Scope
- Highlights, inline notes, and annotation notebooks (bookmarks only).
- Per-chapter partial downloads (downloads are whole-book only).
- Device token management portals or multi-user accounts.
- Git notes repo integration.
- DRM removal or DRM-encrypted ebooks.
- OCR for image-only scanned PDFs without a text layer (flagged clearly on upload).
- Full text reading on Apple Watch (Watch is an offline audiobook player only).

---

## 3. Core User Experience

### 3.1 Listening Mode (iPhone & Web)
Built for listening with your phone in your pocket, on AirPods/Bluetooth/CarPlay, or glancing at the screen to follow along:
- **Background Playback (iOS):** Continues playing reliably with the phone locked or in other apps; handles calls, Siri, and Bluetooth connect/disconnect cleanly.
- **Lock Screen & Now Playing Modal:** Displays book cover, book and chapter title, playback scrubber, Play/Pause, and **±15s skip** controls. Tapping the Now Playing modal opens Cadence directly in **Listening Mode** at your current spot.
- **Listening View UI:** Displays the clean extracted text of the current chapter/paragraphs with:
  - Clear visual highlighting on the **currently spoken sentence**.
  - Automatic scrolling that keeps the active sentence in view (pauses if you manually scroll, showing a **"Jump to Playing"** button).
  - Clicking or tapping any sentence jumps playback directly to that sentence.
- **Playback Controls:** Play/Pause, Skip Back 15s, Skip Forward 15s, chapter switcher, playback speed (`0.75x` – `3.0x`), sleep timer (`15m`, `30m`, `45m`, `60m`, `End of chapter`), quick book switcher, and a prominent button to **Switch to Reading Mode**.

### 3.2 Reading Mode (iPhone & Web)
A proper e-reader that renders books plainly so illustrations, figures, diagrams, and layout stay intact:
- **EPUB:** Native **Readium Swift Toolkit** on iOS (`epub.js` on Web) with customizable font family, font size, margins, pagination/scroll, and color themes (Light, Sepia, Dark, OLED Black).
- **PDF:** Native **Apple PDFKit** on iOS (`PDF.js` on Web) preserving original page layouts and images, with pinch-to-zoom, page scrubber, and outline TOC—plus an optional **"Reflowable Text"** toggle when you want clean phone-sized text without audio.
- **Markdown / Plain Text:** Styled HTML matching the EPUB themes and typography, preserving headings, lists, blockquotes, tables, and code blocks.
- **Reader Tools:** Table of Contents, reading progress (`%` + chapter/page indicator), **Bookmarks** (save/remove current spot and jump to saved bookmarks), and a prominent button to **Switch to Listening Mode** from your current spot.

### 3.3 Switching Between Listening and Reading
| Transition | Behavior |
|---|---|
| **Listening → Reading (EPUB)** | Pauses audio and opens Readium directly on the page/paragraph matching the active sentence. |
| **Reading → Listening (EPUB)** | Maps your current visible page (or tapped passage) to the nearest sentence and opens Listening Mode ready to play from that timestamp. |
| **Listening → Reading (PDF)** | Pauses audio, jumps PDFKit to the sentence's page, and briefly flashes a subtle highlight over the sentence's area on the page. |
| **Reading → Listening (PDF)** | Maps the visible PDF page to its first sentence (or tapped text) and opens Listening Mode ready to play. |
| **Listening ↔ Reading (Markdown)** | Direct 1:1 sentence ID mapping in both directions. |
| **Apple Watch → iPhone** | After listening on your Apple Watch during a walk, opening the book on your iPhone picks up at the exact same spot—whether you resume in Listening Mode or Reading Mode. |

---

## 4. Cloud Library & Selective Downloads

- **Cloud vs. Local Visibility:** Both iPhone and Apple Watch display your full library from the VPS alongside clear local status: **In Cloud** or **Downloaded** (plus processing status while a newly uploaded book is still generating/aligning audio).
- **Whole-Book Downloads Only:**
  - **iPhone:** Tap once to download a book locally (downloads the original EPUB/PDF/MD file, sentence manifest, and whole-book `.m4a` audio). Tap once to remove local files and free space while keeping the book and your progress on the VPS.
  - **Apple Watch:** Tap once to download the book's `.m4a` audio and lightweight metadata directly over Wi-Fi or Cellular for offline playback. Remove finished books directly from the Watch.
- **Storage View:** Simple storage summary on iPhone and Watch showing space used per downloaded book and easy one-tap removal.

---

## 5. Apple Watch App

Scoped strictly as a fast, reliable **offline audiobook player**:
- Browse downloaded books and your cloud library.
- Download whole books directly from the VPS over Wi-Fi or Cellular in the background.
- Play offline directly to AirPods/Bluetooth headphones without carrying your iPhone.
- Controls: Play/Pause, ±15s skip, chapter list, playback speed, sleep timer, Digital Crown volume, and a Watch face complication / Smart Stack widget to resume quickly.
- Syncs progress immediately to your iPhone over `WatchConnectivity` when paired, and directly to the VPS over Wi-Fi/Cellular when standalone.

---

## 6. Uploading, Web Interface, CLI & Agent Skill

### 6.1 Web App (`books.christophermeyer.dev`)
Protected by your existing Cloudflare Access Google login (`cameyer06@gmail.com`):
- **Upload & Library Management:** Drag and drop an EPUB, PDF, or Markdown file (plus an optional companion `.m4b`/`.mp3` audiobook file). Automatically chunks uploads over 50 MB to stay safely under Cloudflare's 100 MB request body limit. Optional provider override (e.g., Google Chirp 3 HD vs. DeepInfra Kokoro/Orpheus), title/author/cover editing, live processing status, VPS disk usage indicator, and book deletion.
- **Synced Web Reader & Listener:** Full Listening Mode and Reading Mode right in the browser, synced with your iPhone and Apple Watch.

### 6.2 Terminal CLI (`cadence`)
Single native Rust binary (`~/.local/bin/cadence`) authenticating over HTTPS with your Cloudflare Access Service Token:
- `cadence login` — saves server URL and Cloudflare Access Service Token to `~/.config/cadence/config.toml` (`chmod 600`).
- `cadence push <book-file> [--audio <audiobook-file>] [--provider <name>] [--title "..."] [--author "..."] [--watch]` — uploads over HTTPS (auto-chunked >50 MB), triggers ingestion + TTS or Whisper alignment immediately, shows upload progress, and with `--watch` streams live processing status until ready.
- `cadence ls` — lists books, format, processing status, and current progress.
- `cadence status <book-id>` — checks processing progress for a book.
- `cadence rm <book-id>` — removes a book from the VPS.

### 6.3 Agent Skill (`cadence`)
Ship a reusable `SKILL.md` in the repository and link it into your agent skills directory (`~/.agents/skills/` and connected harnesses) so any AI assistant can push books, check ingestion status, or list your library using the `cadence` CLI directly on your behalf.

---

## 7. Audio Synthesis & Alignment Providers

- **Default External TTS:** Configured via server environment variables—supporting **Google Cloud Chirp 3 HD** (1M free characters/month, ~1.8 novels/month free) and **DeepInfra** (`hexgrad/Kokoro-82M` at ~$0.55/novel and `canopylabs/orpheus-3b-0.1-ft` at ~$3.85/novel). No bloated voice catalog required—just clean, natural default voices per provider with an optional `--provider` / `--voice` override when uploading.
- **Optional Human Audiobook Alignment:** When a `.m4b`/`.mp3` file is supplied alongside an ebook, Cadence transcribes word timestamps via **Groq Whisper Large v3 Turbo** ($0.04/audio hour, ~$0.40 per 10-hour book) and runs fuzzy text alignment in Rust to map spoken timestamps to the ebook's sentences.
- **Output Format:** One mono AAC `.m4a` file per book (48–64 kbps, 24 kHz, `-16 LUFS` loudness normalized, `+faststart`) — ~220–290 MB for a 10-hour novel, playing natively across iOS, watchOS, and all web browsers.

---

## 8. Offline-First Sync

- Every progress update or bookmark change writes immediately to local SQLite on iPhone/Watch and queues in a local persistent **Outbox**.
- Sync flushes automatically whenever connectivity returns (`NWPathMonitor`), on playback pause, on mode switch, periodically during active playback/reading (~every 20s), and via `WatchConnectivity` between Watch and iPhone.
- **Conflict Resolution:**
  - **Progress:** Timestamped Last-Write-Wins (`updated_at` UTC), where only active reading/listening movement generates updates (simply opening a book does not clobber newer progress from another device). If two genuine offline sessions diverge by >2 minutes or different chapters, the app keeps the latest active position and displays a quick non-blocking prompt (*"Resume from Watch at Ch. 5, 14:20?"*).
  - **Bookmarks:** UUID-keyed records with `deleted_at` tombstones so bookmarks added or removed offline on different devices merge cleanly without overwriting each other.

---

## 9. Build & Delivery Workflow

1. **Stage 1 — Local Build & Self-Validation:** Build the complete stack (`cadence-server`, `cadence` CLI, `web/`, `apple/` iOS + watchOS apps, `skills/cadence/`, and `deploy/` configs) in one cohesive pass, running all unit, integration, extraction, alignment, and frontend checks possible locally without touching the VPS or devices.
2. **Stage 2 — Deploy, Device Testing & Iteration:** Deploy the single Rust container to the Hostinger VPS, wire up `books.christophermeyer.dev` on the existing Cloudflare Tunnel & Access setup, archive and upload the iOS + watchOS build to TestFlight from your Mac via Xcode, test end-to-end on real hardware, and iterate from hands-on use.
