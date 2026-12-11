# Cadence architecture

One Rust process owns the SQLite database, the media directory and the job queue. Each book has a stable ID. The original file provides the reading layout, the manifest connects sentences to time and layout, and the final audio is a single seekable file. Neither the browser nor Apple clients need provider credentials.

## Request path

```mermaid
flowchart LR
    Browser[Web browser] -->|Google session| Access[Cloudflare Access]
    CLI[Rust CLI and skill] -->|Service token| Access
    Phone[iPhone] -->|Service token| Access
    Watch[Watch] -->|Service token| Access
    Phone <-->|WatchConnectivity| Watch
    Access --> Tunnel[Existing cloudflared tunnel]
    Tunnel -->|127.0.0.1 port 3100| Rust[Axum server]
    Rust --> SPA[Compiled React app]
    Rust --> DB[(SQLite WAL)]
    Rust --> Files[(Local media)]
    Rust -->|Text| Speech[DeepInfra or Google]
    Rust -->|Audio| Groq[Groq Whisper]
```

The server checks the signed Access assertion on both static files and API requests. It accepts RS256 keys for the configured team, checks issuer, audience, expiry and the optional not-before time, and caches public keys for an hour. Unknown keys fail closed. A signing key rollover may require refreshing the cache by restarting the service. Browser cookies and the machine service token are handled at the edge. The origin does not store that token. Mutations also require an X-Device-Name header. It is not an authentication credential.

Local mode explicitly disables Access and forces loopback binding. The production container binds its internal network interface and Compose publishes the host loopback port only. See [operations](docs/OPERATIONS.md).

## Upload and processing

```mermaid
sequenceDiagram
    participant C as Browser or CLI
    participant A as Rust API
    participant D as SQLite and files
    participant W as Worker
    alt Combined size at most 50,000,000 bytes
        C->>A: Multipart book and optional audio
    else Larger upload
        C->>A: Create one session per file
        C->>A: PUT numbered chunks
        C->>A: Complete book with optional audio ID
    end
    A->>D: Store originals and commit queued job
    A-->>C: 202 with book ID
    W->>D: Claim oldest queued job
    W->>D: Write untimed manifest and mark readable
    W->>D: Cache speech or transcripts
    W->>D: Publish audio, timeline and timed manifest
    W->>D: Commit READY and remove scratch files
    A-->>C: SSE signals a library refresh
```

One job runs at a time. The worker claims jobs with SQLite UPDATE RETURNING. Interrupted PROCESSING jobs return to QUEUED at startup. A failed job keeps the input and scratch files. Retry uses the same book ID and options. Completed chunk writes replace a file atomically. Completion verifies all parts and streams them to a temporary book directory while hashing the ebook. The book directory is renamed before registering the database rows. SQLite and disk cannot commit as one transaction. An abrupt stop can leave unreferenced directories. Check the database before manually removing any.

### Extracted text

- **EPUB** uses unzip to stream specific entries, quick-xml to parse the package and scraper to read content. Spine order determines sequence. The first matching navigation or NCX label by filename, a heading, or a numbered fallback supplies each section title. Image-only sections add no sentences. The extractor recognizes embedded JPEG and PNG covers. Each sentence records archive path, approximate byte progression and a text quote with up to 24 surrounding characters on either side.
- **PDF** uses Poppler's pdftotext bounding-box layout. It reads blocks in Poppler order, removes repeated margin lines and numeric margin labels, joins hyphenated wraps and unions participating line boxes. Coordinates are fractions of page width and height from top left. Page numbers begin at one. The worker groups every 15 pages. Original readers can also expose document outlines. pdftoppm renders the first page for the cover. No selectable text yields NO_TEXT_LAYER.
- **Markdown and text** use escaped HTML with fixed tags generated in Rust. Headings at levels one and two start chapters. The Markdown subset handles headings, simple lists, pipe tables, blockquotes and fences. Common inline syntax is reduced to its text. Raw HTML cannot supply active markup. The client can look up each sentence by its span ID.

Sentence IDs, chapter indices and paragraph indices start at zero. Sentence boundaries use punctuation and common abbreviation rules, with long segments broken near 450 UTF-8 bytes. Chapter sentence bounds are inclusive. Seek positions are whole-book milliseconds. Before audio finishes all times are zero. Preserve sentence IDs during that interval.

### Audio and timing

```mermaid
flowchart TD
    Extract[Extracted sentences] --> Input{Companion recording}
    Input -->|No| Calls[Up to four concurrent speech requests]
    Calls --> PCM[One mono 24 kHz PCM checkpoint per segment]
    PCM --> Sum[Accumulate sample counts]
    Input -->|Yes| Parts[15 minute 16 kHz MP3 parts]
    Parts --> Whisper[Cache Whisper word timestamps]
    Whisper --> Match[Match words and interpolate gaps]
    Sum --> Encode[FFmpeg loudness filter and chapter metadata]
    Match --> Encode
    Encode --> Publish[Whole book AAC and two timing files]
```

The Google request uses synchronous LINEAR16 and defaults to en-US-Chirp3-HD-Aoede. The OpenAI-compatible DeepInfra speech route requests WAV from hexgrad/Kokoro-82M with af_heart or canopylabs/orpheus-3b-0.1-ft with tara. Each segment is decoded to signed 16-bit mono PCM. At 24 kHz, 48 bytes equal one millisecond. The sum of preceding segments gives each start time. This preserves timing boundaries but can produce audible prosody changes between sentences. Thousands of calls can be necessary for a novel.

For a recording, ffprobe determines duration. FFmpeg produces 64 kbps speech chunks for whisper-large-v3-turbo with verbose JSON word timings. The aligner lowercases alphanumeric tokens, compares up to ten leading words per sentence using token edit distance, and penalizes candidates far from the estimated cursor. It can search eight words back and 600 ahead while keeping matched starts increasing. Missing sentences share the gap between matches. An entirely unmatched transcript fails. Sparse matches can yield inaccurate timing without failing. Final encoding uses the original recording.

Both paths use FFmpeg's single-pass loudnorm filter targeting −16 LUFS, 24 kHz mono AAC at 56 kbps, chapter tags and faststart. A ten-hour final file is roughly 252 MB before container overhead. Synthesized audio needs about 3.5 GB of temporary PCM for ten hours because individual files and their concatenation coexist. Companion uploads can also temporarily occupy double their input size. Allow extra disk and monitor peak memory on long, image-heavy books.

Provider responses with 429 or server errors and transport failures get up to four attempts. Completed PCM or JSON checkpoints survive retries. A response lost before checkpointing can still be charged twice. Rates, quota and provider availability are outside the server's control.

## Reading position

```mermaid
flowchart LR
    Time[Whole-book milliseconds] -->|Binary search| Sentence[Sentence ID]
    Sentence --> EPUB[EPUB href and quote]
    Sentence --> PDF[PDF page and bounding box]
    Sentence --> HTML[HTML span]
    EPUB -->|Nearest progression| Sentence
    PDF -->|First mapped sentence| Sentence
    HTML -->|Visible or tapped span| Sentence
    Sentence -->|Seek to start| Time
```

The [manifest types](crates/core/src/lib.rs) define the wire format. The Watch timeline leaves out anchors and sets each text field to an empty string. The iPhone uses Readium with a local publication server, PDFKit and WKWebView. The browser uses epub.js, PDF.js and the same server-generated HTML. Browser playback uses an audio element. Apple playback uses AVPlayer with MediaPlayer commands. Each samples the playhead at about 100 ms. Persisted updates are less frequent.

## Storage and replay

The [schema](crates/server/schema.sql) is applied at startup. The database uses WAL, foreign keys, a five-second busy timeout and one serialized connection to system SQLite. Identifiers and counters are ordinary columns. Book metadata and event bodies use JSON text. All variable SQL values use bound parameters.

| Table | Role |
| --- | --- |
| books | Book ID, metadata, source hash, sizes, readiness and deletion time |
| jobs | One row per book with status, stage, percentage, attempts and last error |
| reading_progress | Winning progress event per book |
| bookmarks | Winning event per bookmark UUID including removals |
| upload_sessions | File role, name, total size and expiry. The directory contains received parts. |
| sync_log | Monotonic sequence, unique incoming event ID, entity key and winning payload |

```text
data/
  db/cadence.db             SQLite and live WAL sidecars
  uploads/<id>/0            Numbered parts, expired after 24 hours
  books/<id>/
    source.<ext>            Original bytes, .markdown normalized to .md
    cover.jpg               Optional
    rendered.html           Markdown and text
    manifest.json           Full timing and anchors
    timeline.json           Watch timing
    audio.m4a               Final recording
    companion               Retained until success
    scratch/                Retry checkpoints, removed after success
  backups/                  Database snapshots
```

### Offline reconciliation

```mermaid
sequenceDiagram
    participant W as Watch
    participant P as Phone
    participant S as Server
    W->>W: Save position and queue event in SQLite
    W-->>P: Relay same event ID when paired
    P->>P: Merge and queue
    W->>S: Submit pending events and cursor
    S-->>W: Acknowledgements, winners and new cursor
    P->>S: Submit relayed events and cursor
    S-->>P: Deduplicate IDs and return winners
```

An Apple client stores a Codable snapshot of the library, records, pending changes and cursor in GRDB. The browser uses localStorage for that state, Cache Storage for explicitly downloaded books and a production service worker for the shell. Use a trusted browser profile. Offline data remains readable there after an Access session expires.

Progress uses the book ID. Bookmarks have independent IDs and a deleted_at tombstone. Pending writes coalesce by entity. The server normalizes UTC timestamps to milliseconds and compares updated_at, client_seq, then event_id lexicographically. Accurate device clocks matter. Replayed IDs are acknowledged without another mutation. A stale incoming event logs the existing winner so the client learns the result. A sync transaction returns the latest change per entity since the cursor. Clients remove only acknowledged events and refresh the library separately. Book deletions retain a database tombstone and remove server files. The append-only sync log currently has no compaction.

See [the API examples](docs/API.md) for concrete requests and response shapes.
