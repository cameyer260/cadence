# Cadence handoff · December 11, 2026

**Local implementation complete enough for integration testing. There is no deployed instance or signed build from this session.** Both Rust binaries compile in release mode. The web and Apple sources need full toolchain builds before release. No remote repository, VPS access, tunnel edits, live provider calls, TestFlight upload or global installation took place.

## Start here

1. **Check Git discovery.** The sandbox exposed an empty read-only .git directory. Local history is in .local-git on main. From the root, `git --git-dir=.local-git --work-tree=. status` and `git --git-dir=.local-git --work-tree=. log --oneline` work. Outside the sandbox, run `./scripts/finish-git.sh` if .git is absent. It renames the metadata directory and refuses to replace an existing .git. If a real checkout is visible, inspect both histories before combining anything. The first local commit preserves the original planning documents and mockups.
2. **Install the web dependencies on a networked development machine.** Run `cd web && npm install && npm run check && npm run build`. Retain package-lock.json once generated. Return to the root and run `./scripts/verify.sh`. The script uses an external-dependency syntax bundle if Vite is absent, and prints that limitation.
3. **Try the local library.** See [README](README.md). For an isolated browser smoke check, start `npm run dev -- --host 127.0.0.1 --port 5173 --strictPort` from web and run `node tests/browser.mjs` in another terminal there. The test mocks API responses. Set CHROMIUM to the browser executable if needed. Then test the real loopback API with a disposable file, including a book larger than the direct limit.
4. **Before relying on a full novel**, use short samples to validate provider credentials, audio quality, rate limits, checkpoint reuse, storage and actual alignment. One request per text segment can take substantially longer than the planning estimate. Human audio and text need matching editions.
5. **When ready for the private service**, follow [operations](docs/OPERATIONS.md). Install the CLI and skill on your own workstation with `./scripts/install-cli.sh`. The Mac can independently start with [unsigned simulator checks](apple/README.md). Use physical hardware for playback, Watch transfers and paired relay before distribution.

## What passed here

| Area | Evidence |
| --- | --- |
| Rust | cargo fmt, Clippy across all targets with warnings denied, locked release build of cadence and cadence-server, CLI help |
| 13 Rust tests | Two CLI tests plus eleven server tests. Includes temporary SQLite WAL databases, signed assertions using a disposable RSA key, absent mutation headers, restart recovery, multipart and multi-chunk uploads, scan detection, EPUB spine and quote extraction, escaped Markdown, stale and replayed sync events, transaction rollback, deletion and byte ranges. |
| Audio | Constructed Google, DeepInfra and Groq requests and decoded fixture responses. Real FFmpeg converted generated tones, assembled AAC, and exercised a paired MP3 using a saved transcript. In-process Axum requests checked a ranged M4A and a text-free Watch timeline. |
| Web | Four Node tests for time lookup, conflict ordering, dropped connections and edits during acknowledgement, and a 50 MB-plus paired upload. TSX and CSS bundled with esbuild using external packages. Vite config, worker and browser smoke script passed syntax checks. |
| Packaging | Compose config validated with a placeholder audience, shell scripts passed syntax checks, and a temporary SQLite snapshot passed quick_check. Parsed project YAML and asset JSON, checked target references, compared Swift delimiter counts and verified the eleven copied JPEG hashes. |

The sandbox denied sockets, including the Herdr control channel, the package registries and Chromium startup. The requested Claude delegation could not run. No substitute Codex agents were spawned. The web registry cache lacked React and Vite dependencies. No Swift toolchain was installed. The API tests use a router in memory. Live HTTP streaming, real Cloudflare assertion delivery, external voices and transcription, production browser rendering, Docker image construction, timer execution under systemd, Swift compilation and hardware behavior remain unverified. The Swift checks above are structural only.

## Implementation choices and known gaps

- The server remains Rust with no Python runtime. It uses a small binding to system SQLite, Poppler utilities for PDF, unzip with quick-xml and scraper for EPUB, and an escaped Markdown subset. These replaced planned dependencies unavailable in the local cache. There is no SQLx pool, PDFium or full CommonMark renderer. The SQL schema uses JSON bodies for flexible fields. The CLI uses text progress. Web styling uses plain CSS.
- EPUB chapter boundaries follow spine items. Multiple navigation entries within one document are folded together. Complex formatting, duplicate filenames, split text nodes and multi-column PDFs can map imprecisely. PDF boxes cover participating lines. The server uses 15-page sections even when the original reader exposes a PDF outline. Markdown external images, links and rich inline formatting are not reproduced. Reflowed PDF on iOS uses explicit sentence selection for position changes.
- The aligner can drift or interpolate long gaps. Retry checkpoints are per segment, with four concurrent speech calls and sequential transcription parts. A failed job retains scratch files until success or deletion. No long-book CPU, memory, duration or cost measurements were made.
- Native apps require the complete download before opening. The Watch relies on an initial paired credential relay. Its volume control is on the separate system Now Playing page. Verify background transfer callbacks, route handling, sleep timers, lock screen, widget refresh, and small-screen layout on hardware. The widget updates on open and pause. Resume prompts are best effort. Offline browser storage depends on profile quota and eviction. Simultaneous tabs can race. The server retains sync history indefinitely.
- The UI follows the [iPhone and Watch references](docs/mockups/INDEX.md). No web image was present. System UI remains under Apple's control. There has been no visual sign-off.

Read [the product guide](PRD.md), [architecture](ARCHITECTURE.md) and [API contract](docs/API.md) for details. [AGENTS.md](AGENTS.md) records working conventions for later sessions.
