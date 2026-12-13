# Cadence product guide

Cadence is Christopher Meyer's private library. The primary use case is to listen on a walk, come home and read the same passage on the phone or computer. The server keeps the durable copy. Devices choose which complete books to keep offline.

This document describes intended behavior. [HANDOFF.md](HANDOFF.md) records the limits of the current implementation. Use the [eleven mockups](docs/mockups/INDEX.md) as the visual baseline.

## Add a book

The browser accepts a dropped ebook, optionally with one recording. The CLI and agent skill support the same pairing. Choose a provider and voice only for synthesized narration. Supply title and author overrides or let the server use EPUB metadata and fall back to the filename. The web library shows processing stage, progress, disk space and errors. Owners can edit metadata, replace cover art, retry a failed job or delete a book.

The service supports unencrypted reflowable EPUB, PDF with selectable text, and UTF-8 Markdown or plain text. A recording must be a single MP3, M4B or M4A. Use the same edition and language as the text. Abridged recordings, alternate translations and long extra passages can cause poor alignment. Scanned PDFs without a text layer should fail visibly.

With Auto, Cadence uses Google Chirp 3 HD while its configured allowance permits, then finishes with DeepInfra. The voice can change once at a sentence boundary. With Google disabled or unconfigured the whole book uses DeepInfra. The upload form shows the server's allowance estimate. Book details and CLI status identify the chosen providers and the reason for a switch. Choose a specific provider for a consistent narrator. A paired recording bypasses speech synthesis. See [narration settings](README.md#choose-narration) for costs and privacy.

The browser can read extracted text before audio is ready. The native clients download ready books. If a provider fails, preserve completed work for retry. Avoid duplicate uploads when the connection drops. Look up the existing job first.

## Reading and listening

| Surface | Behavior |
| --- | --- |
| Listening on iPhone and web | Follow the active sentence in the transcript. Select a sentence to play from there. Manual scrolling pauses automatic following until Jump to playing. Switch chapters or books, skip 15 seconds, scrub, change rate from 0.75× to 3× or stop after 15, 30, 45, 60 minutes or at chapter end. |
| Reading on iPhone and web | Open the original EPUB or PDF to keep illustrations and layout. For PDF, switch to reflowed text when the original page is too small. Read Markdown and plain text as styled HTML. Use paper, typography and margin controls on reflowable content. Save or remove bookmarks and navigate by chapter. |
| Phone in the background | Use AVPlayer, audio session handling and system Now Playing metadata for playback while locked. Check headset commands, interruptions and Bluetooth route changes on hardware. |
| Watch | Browse On Watch and Cloud Library. Download a whole recording and timing data directly. Listen offline, navigate chapters, adjust speed and sleep, and use the system Now Playing page for volume. The widget resumes the last local book. |

A new PDF import uses its outline or infers chapters from heading sizes and labels. Without reliable evidence it keeps one section. The PDF reader still exposes original pages and available outline links.

Switching to Reading pauses playback. For EPUB the target is the passage in the current spine document. For PDF the target is the containing page and a brief visual cue. For Markdown each sentence has an element ID. Returning to Listening uses the selected or visible sentence, or the nearest mapped passage. Page and edition boundaries can make this approximate.

## Offline behavior

The phone stores the original book, timing manifest, audio and any rendered HTML. Watch stores audio and a text-free timeline. Browser playback streams by byte range. A session reuses the open book’s reading files. The browser caches a whole book across sessions only when you choose Save offline. The user should be able to remove one local copy without erasing cloud progress or bookmarks.

A passive open should not publish a new location. Active playback, seeking and reading movement create local changes. Clients retain pending changes across launches, sync when connected and flush on pause or mode transitions. The phone and Watch also relay changes to one another. A newer divergent position can be offered for resume when it crosses a chapter boundary or differs by more than two minutes. Per-bookmark IDs and deletion records let independent edits merge.

## Boundaries

One owner and one Access application. No custom accounts, pairing portal, device token database, annotations, saved highlights, voice regeneration, OCR, DRM removal, per-chapter file management, notes repository integration or Watch text reader. The live sentence accent is temporary playback feedback.

## Acceptance checks

1. Upload each format and inspect the original layout, chapters, extracted text, cover and failure messages. Check a scanned PDF separately.
2. Test one short upload per configured speech provider and a matching recording. Compare the first, middle and final passages against playback.
3. Switch modes in the middle of a sentence. Seek, scrub, change chapters, set timers and use the phone's lock screen.
4. Download on both devices. Leave the phone behind, disable Watch networking after download and play through Bluetooth. Reconnect through each sync route separately.
5. Make independent offline progress and bookmark changes, including a deletion. Check the winning position, alternative resume prompt and bookmarks after reconnect and relaunch.
6. Remove a local download, confirm the cloud copy remains, then delete a disposable cloud book and confirm library refresh on each client.
