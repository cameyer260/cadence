# Cadence product guide

Cadence is Christopher Meyer's private library. The primary use case is to listen on a walk, come home and read the same passage on the phone or computer. The server keeps the durable copy. Devices choose which complete books to keep offline.

This document describes intended behavior. [HANDOFF.md](HANDOFF.md) records the verified state and remaining device/deployment checks. Use the [eleven mockups](docs/mockups/INDEX.md) as the visual baseline.

## Add a book

Cadence supports two explicit processing locations with no automatic default and no cross-machine fallback:

- **Web browser (`server`)**: drop an ebook (optionally with one recording) in the upload form. The form explicitly states that processing runs on the server and displays a copyable `cadence push --where pc` command for long books.
- **CLI and agent skill (`--where pc` or `--where server`)**: every `cadence push` must specify `--where pc` or `--where server`. The CLI never remembers a previous location and never falls back to the other machine on retry.
  - `--where pc` stages the book locally, spawns a durable detached background worker (which survives closing the terminal or agent session and runs offline without reaching the server), validates the finished bundle, and automatically publishes it once to the server via idempotent bundle import.
  - `--where server` uploads raw inputs to the server queue and processes them there.

Supply title and author overrides or let Cadence read EPUB metadata and fall back to the filename. The web library shows processing stage, progress, disk space, model readiness and errors. Owners can edit metadata, replace cover art, retry a failed server job or delete a book. Local PC jobs are tracked with `cadence jobs`, `cadence status <id>` and `cadence retry <id>`.

Supported formats: unencrypted reflowable EPUB, PDF with selectable text, and UTF-8 Markdown or plain text. A companion recording must be a single MP3, M4B or M4A matching the edition and language of the text. Abridged recordings, alternate translations and long extra passages can cause poor alignment. Scanned PDFs without a text layer fail visibly with `NO_TEXT_LAYER`.

All narration and companion alignment run locally with self-hosted models—**Kokoro-82M** (default voice `am_michael`, quantized ONNX) for narration and **whisper.cpp** (default `small.en`, optional `turbo`) for companion alignment. No third-party speech APIs are called and private books or audio never leave your PC or private server. A paired recording bypasses speech synthesis.

For server jobs, the browser can read extracted text before audio finishes. Native clients download ready books. Failed jobs preserve checkpoints on the machine where they started so retries resume without duplicating completed work.

## Reading and listening

| Surface | Behavior |
| --- | --- |
| Listening on iPhone and web | Follow the active sentence in the transcript. Select a sentence to play from there. Manual scrolling pauses automatic following until Jump to playing. Switch chapters or books, skip 15 seconds, scrub, change rate from 0.75× to 3× or stop after 15, 30, 45, 60 minutes or at chapter end. |
| Reading on iPhone and web | Open the original EPUB or PDF to keep illustrations and layout. For PDF, switch to reflowed text when the original page is too small. Read Markdown and plain text as styled HTML. Use paper, typography and margin controls on reflowable content. Save or remove bookmarks and navigate by chapter. |
| Phone in the background | Use AVPlayer, audio session handling and system Now Playing metadata for playback while locked. Check headset commands, interruptions and Bluetooth route changes on hardware. |
| Watch | Browse On Watch and Cloud Library. Download a whole recording and timing data directly. Listen offline, navigate chapters, adjust speed and sleep, and use the system Now Playing page for volume. The widget resumes the last local book. |

A new PDF import uses its outline or infers chapters from heading sizes and labels. Without reliable evidence it keeps one section; it never splits arbitrarily by page count. The PDF reader still exposes original pages and available outline links.

Switching to Reading pauses playback. For EPUB the target is the passage in the current spine document. For PDF the target is the containing page and a brief visual cue. For Markdown each sentence has an element ID. Returning to Listening uses the selected or visible sentence, or the nearest mapped passage. Page and edition boundaries can make this approximate.

## Offline behavior

The phone stores the original book, timing manifest, audio and any rendered HTML. Watch stores audio and a text-free timeline. Browser playback streams by byte range. A session reuses the open book's reading files. The browser caches a whole book across sessions only when you choose Save offline. The user can remove one local copy without erasing cloud progress or bookmarks.

A passive open must never publish a new location. Active playback, seeking and reading movement create local changes. Clients retain pending changes across launches, sync when connected and flush on pause or mode transitions. The phone and Watch also relay changes to one another. A newer divergent position can be offered for resume when it crosses a chapter boundary or differs by more than two minutes. Per-bookmark IDs and deletion records let independent edits merge.

## Boundaries

One owner and one Cloudflare Access application. No custom accounts, pairing portal, device token database, paid speech APIs, listening-brief generator, voice catalog, annotations, saved highlights, voice regeneration, OCR, DRM removal, per-chapter file management, notes repository integration or Watch text reader. The live sentence accent is temporary playback feedback.

## Acceptance checks

1. Upload each format and inspect the original layout, chapters, extracted text, cover and failure messages. Check a scanned PDF separately.
2. Process books through all four routes—PC Kokoro, PC Whisper, server Kokoro, and server Whisper—including offline PC processing that auto-publishes once the server comes online without creating duplicates on retry.
3. Switch modes in the middle of a sentence. Seek, scrub, change chapters, set timers and use the phone's lock screen. Confirm passive opens across EPUB, PDF, Markdown and text never move the saved offset.
4. Download on both devices. Leave the phone behind, disable Watch networking after download and play through Bluetooth. Reconnect through each sync route separately.
5. Make independent offline progress and bookmark changes, including a deletion. Check the winning position, alternative resume prompt and bookmarks after reconnect and relaunch.
6. Remove a local download, confirm the cloud copy remains, then delete a disposable cloud book and confirm library refresh on each client.
