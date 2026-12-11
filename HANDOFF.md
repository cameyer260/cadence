# Session Handoff — Cadence

**Workspace:** `/home/cam/Work/ereader`  
**VPS Reference Notes:** `/home/cam/Work/notes/vps/main.md`  
**Date:** 2026-12-11  
**Status:** Design docs complete and rewritten after feedback; awaiting user review of the updated docs + UI mockups before starting implementation.

---

## 1. Current Repository State

Only design documentation exists so far—no application code has been scaffolded yet:
- `README.md` — Project overview, stack summary, planned layout, CLI usage preview, and deployment/build workflow.
- `PRD.md` — Product specification, Two-Mode UX (`Listening` vs. `Reading`), Apple Watch scope, offline sync, and 2-stage delivery plan.
- `ARCHITECTURE.md` — 100% Rust single-container VPS architecture, 5 Mermaid diagrams, external TTS & Groq Whisper alignment pipelines, canonical `manifest.json` schema, 6-table SQLite WAL schema, REST/SSE API surface, and Cloudflare Access auth design.
- `HANDOFF.md` — This file.

---

## 2. Locked Decisions & Anti-Bloat Rules (Do Not Undo)

Read `PRD.md` and `ARCHITECTURE.md` for full detail, and strictly preserve these user preferences:

- **100% Rust VPS Backend (Single Container, Zero Python):**
  - `cadence-server` (`axum`, `tokio`, `sqlx` SQLite WAL, `reqwest`, `epub`/`scraper`, `pdfium-render`, `pulldown-cmark`, `ffmpeg`) serves the API, runs extraction & audio jobs, and hosts the compiled TypeScript/React/Vite Web SPA on `127.0.0.1:3100`.
  - Native Rust CLI (`cadence`) + reusable agent skill (`skills/cadence/SKILL.md`) linked into `~/.agents/skills/` and connected harnesses.
- **External Audio APIs Only (No Local TTS on VPS):**
  - **Ebook-only uploads:** External TTS via **Google Cloud Chirp 3 HD** (1M free chars/month) or **DeepInfra** (`hexgrad/Kokoro-82M` ~$0.55/novel, `canopylabs/orpheus-3b-0.1-ft` ~$3.85/novel).
  - **Ebook + companion human audiobook (`.m4b` / `.mp3`):** Word-timestamp transcription via **Groq Whisper Large v3 Turbo** ($0.04/hr) + fuzzy N-gram sentence alignment in Rust.
  - **Unified output:** One whole-book mono AAC `audio.m4a` + one `manifest.json` per book.
- **Two Modes (`Listening` ↔ `Reading`):**
  - **Listening Mode (iOS & Web):** Background `AVPlayer` audio (locked screen, AirPods, Lock Screen/Now Playing ±15s), clean extracted text with live sentence highlight, tapping any sentence jumps audio there, speed/sleep timer/chapter & book switcher, toggle to Reading Mode.
  - **Reading Mode (iOS & Web):** Faithful plain native rendering preserving images & layout (`Readium Swift Toolkit` / `epub.js` for EPUB, `PDFKit` / `PDF.js` + Reflowable Text toggle for PDF, styled HTML for Markdown), fonts/themes, TOC, bookmarks, toggle to Listening Mode.
- **Apple Watch:** Standalone offline audiobook player (browse cloud vs. local, direct whole-book Wi-Fi/Cellular download, offline AirPods playback, ±15s/speed/sleep timer, complication, hybrid `WatchConnectivity` + direct VPS sync).
- **VPS & Auth (`/home/cam/Work/notes/vps/main.md`):**
  - Hostinger VPS: Ubuntu 24.04.4 LTS, 2 AMD EPYC vCPUs, ~8 GB RAM, 100 GB disk, no swap; runs as `dev` (in `docker` group); existing `admin-dashboard` on `127.0.0.1:3000`; existing `cloudflared` tunnel `admin-dashboard`; Cloudflare Zero Trust team `noisy-cake-3c9a` (`cameyer06@gmail.com`).
  - Expose `books.christophermeyer.dev → http://127.0.0.1:3100` behind **Cloudflare Access** with two policies: **Allow** (Google login for Web) + **Service Auth** (one Service Token for iPhone, Apple Watch, and CLI). Auto-chunk uploads >50 MB to stay under Cloudflare's 100 MB request cap.
- **Apple Build Environment:** User develops on Omarchy Linux here and uses a **local Mac with Xcode** to archive/upload iOS + watchOS builds to TestFlight (90-day refresh cadence).
- **Explicit Cuts (DO NOT re-add):**
  - No highlights, inline notes, or annotation notebooks (**bookmarks only**).
  - No per-chapter partial downloads (**whole-book downloads only** on iPhone and Apple Watch).
  - No device token management DB/UI/QR pairing (**Cloudflare Access only** + plain `X-Device-Name` header).
  - No ADRs, no "AI-narrated" buzzwords, no jargon like "tap-to-seek", no voice regeneration feature, no Git notes repo integration, and no multi-phase build roadmap.

---

## 3. Where We Left Off

1. **Doc Review Pending:** All three docs (`README.md`, `PRD.md`, `ARCHITECTURE.md`) were just rewritten to remove bloat and adopt the 100% Rust + external TTS/Groq Whisper architecture. The user has not yet read through the rewritten versions and may have feedback/tweaks.
2. **UI Mockups In Progress (External Gemini Browser Chat):** The user is generating high-fidelity UI mockups for iPhone, Apple Watch, and Web in Gemini browser chat and plans to save approved PNGs into `/home/cam/Work/ereader/docs/mockups/{ios,watch,web}/` to serve as the visual reference for implementation.

---

## 4. Immediate Next Steps for the New Agent

1. **Read context first:** Read `PRD.md`, `ARCHITECTURE.md`, `README.md`, and `/home/cam/Work/notes/vps/main.md`.
2. **Process user feedback on the docs:** Apply any final tweaks the user requests after reading the updated docs.
3. **Wire up UI mockups once saved:** When the user adds mockup images under `docs/mockups/`, inspect them, add a concise `docs/mockups/INDEX.md`, and link them from `PRD.md` and `README.md`.
4. **Stage 1 — Local Build & Self-Validation (One Cohesive Pass):**
   - When the user gives the go-ahead to build, implement the entire codebase (`crates/core`, `crates/server`, `crates/cli`, `skills/cadence/SKILL.md`, `web/`, `apple/`, `deploy/`) in one coordinated build (using subagents where helpful).
   - Run every automated test and validation possible locally on this Linux machine (Rust unit/integration tests, EPUB/PDF/Markdown extraction tests, fuzzy alignment tests, mocked Google Chirp / DeepInfra / Groq Whisper provider tests, Web build & browser UI checks, Swift code checks) **without** deploying to the VPS or devices.
5. **Stage 2 — User Deploy, Device Testing & Iteration:**
   - Hand off the validated repo so the user can review, deploy to the Hostinger VPS, build/install iOS + watchOS via Xcode/TestFlight on their Mac, test on hardware, and iterate from real-world feedback.
