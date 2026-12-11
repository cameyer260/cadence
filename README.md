# Cadence

Cadence pairs an ebook and a single audiobook with a shared reading position. Upload an EPUB, a PDF with selectable text, Markdown or plain text. Supply a matching MP3, M4A or M4B to use the recording, or select a speech provider for narration.

The Rust service hosts the library, processes one book at a time, and serves the web app. The iPhone and browser can switch between reading and listening. The Watch plays downloaded books without the phone. Each client saves its position locally and reconciles changes with the same server.

**Start with [HANDOFF.md](HANDOFF.md)** for what passed locally, known gaps and the remaining release checks. The [product guide](PRD.md) explains the user experience. The [architecture](ARCHITECTURE.md) covers storage, audio timing and sync. See also the [visual references](docs/mockups/INDEX.md), [HTTP contract](docs/API.md), [operations guide](docs/OPERATIONS.md) and [Mac guide](apple/README.md).

## Try it on Linux

Use a recent stable Rust toolchain with Cargo, rustfmt and Clippy. Install SQLite with development libraries and CLI, FFmpeg with ffprobe, Poppler utilities, zip, unzip and OpenSSL. Web tooling expects Node 24 or newer and npm. Compose v2 or newer is used to check deployment syntax.

From the project root, on a machine with package access, run

```sh
(cd web && npm install && npm run check && npm run build)
./scripts/verify.sh
CADENCE_LOCAL=1 cargo run --locked -p cadence-server
```

Open [the local library](http://127.0.0.1:3100/). This flag disables Access verification and forces the listener to IPv4 loopback. Keep it for local development. The server writes to `./data` unless `CADENCE_DATA` is set. It serves `web/dist` by default. For frontend development run `npm run dev` in `web/` and use the Vite URL. Its API proxy targets loopback port 3100.

**Before uploading a private book**, decide which service may receive its contents. Ebook-only jobs send extracted text to the configured provider. Paired jobs send audio to Groq. Calls may be billable. The automated tests use generated fixtures and never need real provider credentials.

For a first check with no external calls, start with no provider keys in the environment. Upload a short Markdown file. After extraction, the browser can open it in Reading mode even though narration fails for the missing key. Provide the key in the server environment, restart and choose **Retry** in book details to finish audio. A bare local server does not load .env automatically.

| Upload | Provider selection | Server variable |
| --- | --- | --- |
| Ebook | `deepinfra-kokoro` (default) or `deepinfra-orpheus` | `DEEPINFRA_API_KEY` |
| Ebook | `google-chirp3` | `GOOGLE_CLOUD_TTS_KEY` |
| Ebook and recording | Groq Whisper, selected automatically | `GROQ_API_KEY` |

Set `TTS_DEFAULT_PROVIDER` to change the default. The voice field accepts a provider-specific name. Processing time and charges depend on the book, model and account limits.

## Terminal

```sh
./scripts/install-cli.sh
cadence login
cadence push "./Novel.epub" --provider deepinfra-kokoro --voice af_heart --watch
cadence push "./Essay.md" --audio "./Recording.m4b" --watch
cadence ls
cadence status BOOK_ID
cadence retry BOOK_ID
```

The installer builds into `~/.local/bin` and links the [skill](skills/cadence/SKILL.md) under `~/.agents`, `~/.codex` and `~/.claude`, preserving existing entries. Put that binary directory on PATH. Alternatively, invoke `target/release/cadence` after the verification script. Login checks the health endpoint before replacing `~/.config/cadence/config.toml` with a mode 0600 file. Use the loopback URL for development or the HTTPS origin and service token for the private server.

`cadence rm BOOK_ID` deletes cloud files. **Remove download** on a client affects only that device. To edit a title, author or cover, use the book's ••• menu on the web.

## Repository map

| Path | Purpose |
| --- | --- |
| [crates/core](crates/core/src/lib.rs) | Types, timestamps, multipart encoding and limits shared by Rust binaries |
| [crates/server](crates/server/src) | Axum API, Access verification, ingestion worker, extraction, audio and SQLite |
| [crates/cli](crates/cli/src/main.rs) | Native uploader and library commands |
| [web](web/src) | React, TypeScript, Vite, epub.js, PDF.js and offline cache |
| [apple](apple/) | XcodeGen project, CadenceKit, iOS, watchOS and WidgetKit |
| [deploy](deploy/) | Single-container Compose stack, backup script and user timer |
| [scripts](scripts/) | Local validation, CLI installation, Mac checks and Git setup |
