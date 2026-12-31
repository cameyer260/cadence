---
name: cadence
description: Import ebooks with self-hosted Kokoro narration or align matching audiobooks with local Whisper, choose PC background jobs or VPS processing, and manage the Cadence library with the cadence CLI.
---

## Choose where to process each import

For every new submission, require an explicit processing location. If the user starts an import without specifying one, always ask exactly:

"Should I process the book on this PC or on the VPS?"

Wait for the answer before submitting. Never silently pick a machine, remember a previous selection as the default, or fall back to the other machine. Resume or retry on the originally selected machine; `cadence retry ID` routes to that machine without crossing over.

The upload destination is the library configured in `~/.config/cadence/config.toml`. Processing location is a separate choice: `--where pc` runs on this PC and `--where server` runs on the VPS. Both publish to the same configured library. Do not infer the processing location from the library address.

If `cadence` is missing or lacks these commands, ask the owner to run `scripts/install-cli.sh` from the Cadence checkout and put `~/.local/bin` on PATH. If credentials are needed, ask the owner to run `cadence login` in a terminal. Never read or print `~/.config/cadence/config.toml` or Access service secrets.

## Check for existing work

- For PC imports, run `cadence jobs` first to avoid duplicate local jobs. Check `cadence ls` only when checking the server library and the server is reachable. A disconnected or offline server must never prevent starting or completing local processing; finished output waits for publication. Do not make a successful `cadence ls` a prerequisite for a PC job.
- For VPS imports, run `cadence ls` first to check connectivity and avoid duplicates. If the server is unreachable, report that and retain the user's selection. Do not switch to PC processing.
- After an interruption or a lost response, inspect the existing job with `cadence status ID` before submitting again. Recover with the existing ID rather than creating a duplicate.

## Import an ebook or matching recording

Supported ebooks are EPUB, PDF with selectable text, ordinary UTF-8 Markdown and plain text. Optional companion audio is one matching MP3, M4A or M4B. Quote every file path, especially Downloads filenames with spaces. Let the CLI handle transfer chunk sizes.

Start local PC narration as a durable background job:

```sh
cadence push --where pc "/path/book.epub"
cadence push --where pc "/home/cam/Downloads/Book Title.epub"
```

The command starts the job immediately and returns its stable local job ID. The job survives closing the terminal or agent session. Kokoro narrates on the PC, and the finished bundle uploads to the configured library once the server is reachable. Add `--watch` only if staying attached to monitor progress:

```sh
cadence push --where pc "/path/book.epub" --watch
```

For local PC companion alignment:

```sh
cadence push --where pc "/path/book.epub" --audio "/path/book.m4b"
cadence push --where pc "/home/cam/Downloads/Book Title.epub" --audio "/home/cam/Downloads/Book Title.m4b"
```

This runs local Whisper on the PC, aligns timed words to the ebook text, keeps the original recording performance and publishes the finished bundle. A different edition, translation or abridgement can reduce alignment accuracy.

For VPS processing:

```sh
cadence push --where server "/path/book.epub"
cadence push --where server "/path/book.epub" --audio "/path/book.m4b"
```

These commands upload the input files and queue the job on the server. The PC can disconnect once the server accepts the job. The VPS runs Kokoro for narration or local Whisper for companion alignment, then publishes to the same library.

Optional metadata flags are `--title` and `--author`. For narration, `--voice` overrides the Kokoro default `am_michael` (Michael). Omit overrides unless requested; companion recordings retain their own voice.

```sh
cadence push --where pc "/home/cam/Downloads/Book Title.epub" --title "Book Title" --author "Author Name" --voice am_michael
cadence push --where server "/path/notes.md" --title "Notes"
```

## Monitor, recover and manage the library

```sh
cadence jobs
cadence status ID
cadence retry ID
cadence models status
cadence models install
cadence ls
cadence rm ID
```

- `cadence jobs` lists local PC jobs, including work waiting for the server.
- `cadence status ID` accepts either a local job ID or a server book ID. Check it after interruptions and report the actual stage and progress.
- `cadence retry ID` retries on the original machine, reusing checkpoints or completed output without duplicate books. Address the reported failure first; never change location to recover.
- If local models are missing, use `cadence models status` and `cadence models install` on the processing machine. Model installation needs connectivity; provision models before expecting offline inference. Do not switch machines because models are missing.
- `cadence ls` lists the configured server library when reachable.
- Use `cadence rm ID` only when the user explicitly requests cloud deletion and the intended book is unambiguous. Removing a device's local download is a separate action in the app.

Report the stable local job ID promptly for PC jobs, and the server book ID as soon as available. For VPS submissions, report the accepted server book ID. Include the title, chosen processing machine and actual status; do not invent IDs or imply publication before it succeeds.

| Status | Report to the owner |
| --- | --- |
| `processing` | Work is extracting, narrating, transcribing, aligning or mastering; include the current stage and available progress. A queued job has not finished processing. |
| `waiting_to_upload` | Local processing is complete; the finished bundle is retained until the configured server is reachable. |
| `uploading` | The finished bundle is transferring to the library; publication is not yet confirmed. |
| `failed` | Give the reported cause and the existing ID for recovery on the original machine. |
| `ready` | Publication is confirmed and the book is available in the library; include the server book ID. |
