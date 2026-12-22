# Cadence

Cadence pairs an ebook and a single audiobook with a shared reading position. Upload an EPUB, a PDF with selectable text, Markdown or plain text. Supply a matching MP3, M4A or M4B to use the recording, or select a speech provider for narration.

The Rust service hosts the library, processes one book at a time, and serves the web app. The iPhone and browser can switch between reading and listening. The Watch plays downloaded books without the phone. Each client saves its position locally and reconciles changes with the same server.

**Start with [HANDOFF.md](HANDOFF.md)** for what passed locally, known gaps and the remaining release checks. The [product guide](PRD.md) explains the user experience. The [architecture](ARCHITECTURE.md) covers storage, audio timing and sync. See also the [visual references](docs/mockups/INDEX.md), [HTTP contract](docs/API.md), [operations guide](docs/OPERATIONS.md) and [Mac guide](apple/README.md).

For a human recording, start with [where to find a matching audiobook](docs/NARRATION.md). For an agent-written essay, try [writing for a walk](docs/SKILLS.md#writing-for-a-walk). Both paths use the same library.

## Testing from Linux with a Mac

With a clean, pushed checkout, configured SSH access and a paired simulator set, run `./scripts/check-mac.sh username@mac-host` after Linux verification. This clones or fast-forwards `~/code/cadence` on the Mac. Builds, UI journeys and signed TestFlight delivery are separate operations. See the [setup and run instructions](apple/README.md#driving-simulators-from-linux).

## Browser preview

These are Chromium screenshots of the production web app with synthetic books. Open the [iPhone and Watch gallery](docs/mockups/index.html) with `xdg-open docs/mockups/index.html` for all eleven original design references.

| Library | Reading | Listening |
| --- | --- | --- |
| [![Three books in the web library](docs/preview/library.png)](docs/preview/library.png) | [![Reading a Markdown chapter](docs/preview/reading.png)](docs/preview/reading.png) | [![Transcript and active sentence](docs/preview/listener.png)](docs/preview/listener.png) |

## Try it on Linux

Use a recent stable Rust toolchain with Cargo, rustfmt and Clippy. Install SQLite with development libraries and CLI, FFmpeg with ffprobe, Poppler utilities including pdftotext, pdftohtml and pdftoppm, zip, unzip and OpenSSL. Web tooling expects Node 24 or newer and npm. The checks also use Docker Compose v2 or newer for configuration validation and Chromium for browser tests. Set `CHROMIUM` to its executable if it lives outside `/usr/bin/chromium`.

From the project root, on a machine with package access, run

```sh
(cd web && npm ci)
./scripts/verify.sh
./scripts/check-browser.sh
CADENCE_LOCAL=1 target/release/cadence-server
```

The verification script builds both Rust binaries and the production web app. It also creates a disposable four-book library and checks a Watch pause arriving twice through different routes. The browser script temporarily uses ports 5173, 4173 and a loopback port assigned by the OS. It exercises a disposable library, including a 50 MB upload. Run `./scripts/check-timelines.sh` to compare real server output across the browser and Swift models using generated books and simulated providers. For Swift and container prerequisites, see [the handoff](HANDOFF.md).

Open [the local library](http://127.0.0.1:3100/). This flag disables Access verification and forces the listener to IPv4 loopback. Keep it for local development. The server writes to `./data` unless `CADENCE_DATA` is set. It serves `web/dist` by default. For frontend development run `npm run dev` in `web/` and use the Vite URL. Its API proxy targets loopback port 3100.

**Before uploading a private book**, decide which service may receive its contents. Ebook-only jobs send extracted text to the configured provider. Paired jobs send audio to Groq. Calls may be billable. The automated tests use generated fixtures and never need real provider credentials.

For a first check with no external calls, start with no provider keys in the environment. Upload a short Markdown file. After extraction, the browser can open it in Reading mode even though narration fails for the missing key. Provide `DEEPINFRA_API_KEY` in the server environment, restart and choose **Retry** in book details to finish audio. A bare local server does not load .env automatically.

## Choose narration

**Kokoro defaults to Michael** (`am_michael`). Select `deepinfra-kokoro` for Michael throughout a new book, or keep Auto and leave the Google key blank. An explicit voice overrides the default. Finished recordings stay as they are.

See [monthly cost examples](ARCHITECTURE.md#provider-costs) for 1, 2, 5, 10 and 20 books with Google, DeepInfra or a supplied recording.

| Upload | Provider selection | Server variable |
| --- | --- | --- |
| Ebook | `auto` (default) | `DEEPINFRA_API_KEY` for fallback, optional `GOOGLE_CLOUD_TTS_KEY` for the first part |
| Ebook | `deepinfra-kokoro` or `deepinfra-orpheus` | `DEEPINFRA_API_KEY` |
| Ebook | `google-chirp3` | `GOOGLE_CLOUD_TTS_KEY` |
| Ebook and recording | Groq Whisper, selected automatically | `GROQ_API_KEY` |

**For zero Google TTS usage**, leave `GOOGLE_CLOUD_TTS_KEY` blank and set `GOOGLE_TTS_MONTHLY_LIMIT=0`. Auto then goes straight to paid DeepInfra. This setup needs no Google Cloud billing account for narration.

**To use Google's allowance first**, supply both speech keys. Keep `TTS_DEFAULT_PROVIDER=auto` and set `GOOGLE_TTS_MONTHLY_LIMIT` to at most `950000` (the default). Cadence reserves a conservative count before every Google request. It switches to DeepInfra at the first sentence that would exceed the local allowance, or after repeated quota errors. A book can change voices once. The default fallback is Kokoro. Set `TTS_FALLBACK_PROVIDER=deepinfra-orpheus` to use Orpheus. Choose an explicit provider for a single voice or a custom voice. Explicit Google jobs respect the same cap and fail if the remaining work won't fit.

Google lists [one million free Chirp 3 HD characters per month](https://cloud.google.com/text-to-speech/pricing) and charges for overages. [Cloud TTS requires billing](https://docs.cloud.google.com/text-to-speech/docs/get-started), and [Cloud signup requires a payment method](https://docs.cloud.google.com/free/docs/free-cloud-features). **The Cadence counter cannot guarantee a zero Google bill.** It cannot see use elsewhere or recover reservations lost with an old database backup. See [allowance and recovery](docs/OPERATIONS.md#narration-settings) before enabling Google.

## Terminal

```sh
./scripts/install-cli.sh
cadence login
cadence push "./Novel.epub" --watch
cadence push "./Story.md" --provider deepinfra-kokoro --voice am_michael --watch
cadence push "./Essay.md" --audio "./Recording.m4b" --watch
cadence ls
cadence status BOOK_ID
cadence retry BOOK_ID
```

The installer builds into `~/.local/bin`. Put that directory on PATH. The shared [skill](skills/cadence/SKILL.md) link under `~/.agents/skills` covers Codex, Pi, Gemini CLI, Grok, Cursor and others. Claude Code gets its own link. Existing entries are preserved. Run `./scripts/install-cli.sh --dry-run` to preview. See [agent discovery and options](docs/SKILLS.md) for explicit paths and alternate installations.

Alternatively, invoke `target/release/cadence` after the verification script. Login checks the health endpoint before replacing `~/.config/cadence/config.toml` with a mode 0600 file. Use the loopback URL for development or the HTTPS origin and service token for the private server.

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
| [scripts](scripts/) | Local validation, CLI installation, container and Apple checks |
