# Cadence architecture

One Rust process owns the SQLite database, the media directory and the job queue. Each book has a stable ID. The original file provides the reading layout, the manifest connects sentences to time and layout, and the final audio is a single seekable file. Neither the browser nor Apple clients need provider credentials.

**How to read this design.** The first diagram shows the planned private service. Local checks use disposable books and loopback substitutes for speech providers. The Apple targets still need simulator and device validation. Run `mdview ARCHITECTURE.md` from the checkout and click any diagram to enlarge it.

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

`CADENCE_LOCAL=1` disables Access and forces IPv4 loopback. `CADENCE_LOCAL_PORT` defaults to 3100 and accepts 0 for an ephemeral test port. The production container binds its internal network interface and Compose publishes the host loopback port only. See [operations](docs/OPERATIONS.md).

### Why one container

The Rust binary can run directly under systemd. Compose packages the compiled web app and the versions of FFmpeg, Poppler, unzip, SQLite, CA certificates and fonts installed in the image together. It also defines restart policy, CPU and memory limits, a read-only root, and one writable data directory. Docker uses additional disk and adds an image build to each release. The existing dashboard is a Rust executable on port 3000 under a [systemd user unit](https://github.com/cameyer260/vps/blob/main/tools/admin.service). Cadence uses port 3100. FFmpeg, Poppler and unzip are child processes started as needed. A native unit could manage Cadence and enforce resource limits too. The reason to keep the container is to ship the same tested versions of the web files and media tools on every host. The tunnel and backup schedule stay with systemd.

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

### One book, four requests

The queue serializes the expensive processing jobs. Reading, streaming, uploads and sync can continue. This keeps the temporary audio from several long books from filling the disk together. The concurrency inside a job hides network latency. For example, the worker can request sentences 10, 11, 12 and 13. If 12 finishes first it saves that result and can start 14. Assembly reads the numbered files in book order. A four-request limit controls simultaneous requests, not requests per minute. Companion transcription processes one part at a time.

### Extracted text

- **EPUB** uses unzip to stream specific entries, quick-xml to parse the package and scraper to read content. Spine order determines sequence. The first matching navigation or NCX label by filename, a heading, or a numbered fallback supplies each section title. Image-only sections add no sentences. The extractor recognizes embedded JPEG and PNG covers. Each sentence records archive path, approximate byte progression and a text quote with up to 24 surrounding characters on either side.
- **PDF** uses Poppler's pdftotext bounding-box layout. It reads blocks in Poppler order, removes repeated margin lines and numeric margin labels, joins hyphenated wraps and unions participating line boxes. Coordinates are fractions of page width and height from top left. Page numbers begin at one. Chapters follow the outline and heading analysis below. Original readers can also expose document outlines. pdftoppm renders the first page for the cover. No selectable text yields NO_TEXT_LAYER.
- **Markdown and text** use escaped HTML with fixed tags generated in Rust. Markdown headings at levels one and two, including underlined headings, start chapters. Plain text gets one Beginning section. The parser joins hard-wrapped lines before splitting paragraphs into segments. The Markdown subset handles headings, simple lists, pipe tables, blockquotes and fences. Common inline syntax is reduced to its text. Raw HTML cannot supply active markup. The client can look up each sentence by its span ID.

Sentence IDs, chapter indices and paragraph indices start at zero. The splitter looks for periods, question marks and exclamation marks followed by whitespace or the end of a block, including closing quotes and brackets. It handles common abbreviations, initials, decimals and several East Asian punctuation marks. It uses rules and can misread unfamiliar abbreviations or dialogue. Each segment is capped at 450 UTF-8 bytes, preferring spaces. An exceptionally long unbroken token can split between characters. Chapter sentence bounds are inclusive. Seek positions are whole-book milliseconds. Before audio finishes all times are zero. Preserve sentence IDs during that interval.

The server keeps the original book and constructs a second representation for narration. A font size, a page break or a new line on screen can change when a reader adjusts the text. A sentence ID stays attached to the extracted words. A heading may be both a chapter label and spoken text. Pictures, charts and mathematical notation embedded as images receive no visual interpretation. Captions represented as text can be spoken. A drawing or diagram stays available in the original PDF or EPUB. Markdown image syntax contributes its label, and the renderer omits the remote image.

### How PDF chapters are chosen

A PDF can describe the position of every letter without identifying a single chapter. The [PDF extractor](crates/server/src/extract/pdf.rs) looks for several kinds of evidence in order.

1. **Document outline.** Poppler’s `pdftohtml` exposes bookmarks and destination pages. The extractor looks inside a book-level wrapper and expands parts that contain chapters. It tries to find each title in that page's text, which allows a boundary partway down a page. If the title is missing it uses the first available text at or after the destination. It rejects weak outlines such as a list of page numbers, mostly disordered destinations or only early front matter.
2. **Typography.** The median word-box height on a line estimates its type size. The main text size is a median weighted by text length away from the margins. Repeated short headings at least 20 percent taller than the main text are candidates. The largest repeated size usually wins. The extractor considers placement and excludes likely drop caps, repeated running heads, contents listings and ordinary prose. Bold text alone supplies no size signal.
3. **Labels.** Explicit headings such as “Chapter One”, “Part II”, “Prologue” and a sequence of Roman numerals can identify boundaries when typography is inconclusive. A label and nearby title may form one chapter name. Most explicit word patterns are English.
4. **No evidence.** A document without enough reliable headings gets a single Beginning chapter. A long PDF is never split solely by page count. Front matter before the first detected chapter stays readable.

Inferred boundaries apply to new processing. Ready books keep their existing manifests and progress. Original PDF pages, layout and illustrations remain intact. Distinctive typefaces of similar height, missing bookmarks, complex multi-column layouts and unusual languages can still mislead the parser. See [generated examples](crates/server/src/extract/tests.rs) for supported and ambiguous cases.

### Narration and the Google allowance

The [router](crates/server/src/tts.rs) records the requested provider on upload. After text extraction, it computes the longest prefix of uncached sentences that fits the remaining local Google allowance. Auto uses Google for those sentences, then the configured DeepInfra provider for the rest. An absent Google key or a zero limit sends the whole new book to DeepInfra. A missing DeepInfra key leaves the job retryable. An explicit provider never changes. Explicit Google must have room for all uncached sentences before it starts. Only US English Chirp 3 HD voice names are accepted for Google.

Planning the split does not spend the allowance. Before each Google request, including retries, the server starts an immediate SQLite transaction. It totals existing reservations, checks the proposed cost against the configured limit, then commits a row before transmitting any text. The cost is at least one unit and otherwise equals the number of UTF-8 bytes in the input, a conservative estimate for non-ASCII text. The HTTP client cannot follow redirects or retry Google on its own. An error, deletion or restart never refunds a reservation. Database errors stop the job.

The server groups usage by calendar month. From 23:00 UTC on the last day until 09:00 UTC on the first, it checks and charges both adjacent months to cover UTC and Pacific boundaries with an extra hour on either side. During that window the most heavily used month determines the available amount. This limits local submissions only. [Operations](docs/OPERATIONS.md#narration-settings) covers billing exposure and recovery.

The split is persisted before the fallback starts. A reservation refusal or an HTTP 429 that survives retries moves it earlier in Auto. A request already in flight can still consume a reservation even when the final audio uses DeepInfra for that sentence. Other provider failures stop the job for review. On retry, the saved split can move earlier but never later, and its fallback voice stays fixed. The worker only combines checkpoints from the selected provider for each sentence. A month change alone will not move a partially narrated book back to Google.

Suppose the local allowance has 60 units left and three consecutive segments cost 35, 40 and 18. Google gets the 35-unit segment. The 40-unit segment goes to DeepInfra in full, as does the 18-unit segment. There is no attempt to squeeze the shorter sentence into the remaining 25 units. A new book can still use that balance. The chapter stays intact. A very long grammatical sentence can span several segments, so a change can occasionally occur inside a long sentence.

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

The Google request uses synchronous LINEAR16 and defaults to en-US-Chirp3-HD-Aoede. The OpenAI-compatible DeepInfra speech route requests WAV from hexgrad/Kokoro-82M with am_michael or canopylabs/orpheus-3b-0.1-ft with tara. Each segment is decoded to signed 16-bit mono PCM. At 24 kHz, 48 bytes equal one millisecond. The sum of preceding segments gives each start time. This preserves timing boundaries but can produce audible prosody changes between sentences. Thousands of calls can be necessary for a novel.

**Option A timing example.** Raw speech has 24,000 samples per second, one channel, and two bytes per sample. Divide the total number of preceding bytes by 48 and round down to get the next start in milliseconds. Summing bytes first avoids rounding each clip separately.

| Segment | Raw bytes | Start | End |
| --- | ---: | ---: | ---: |
| The light went out. | 72,000 | 0 ms | 1,500 ms |
| A door opened. | 48,000 | 1,500 ms | 2,500 ms |
| Who was there? | 84,000 | 2,500 ms | 4,250 ms |

At 2,499 ms the second segment is active. At 2,500 ms the third takes over. Leading or trailing silence belongs to the returned clip. The timestamps locate clips, not individual spoken syllables.

**Option B uses the recording's clock.** Only audio goes to [Groq Whisper](https://console.groq.com/docs/speech-to-text). A word 2.5 seconds into chunk two starts at 902,500 ms in the book. Cadence compares that list of words with the locally extracted text, so the same alignment logic works for each supported ebook format.

For a recording, ffprobe determines duration. FFmpeg produces 64 kbps speech chunks for whisper-large-v3-turbo with verbose JSON word timings. The aligner lowercases alphanumeric tokens, compares up to ten leading words per sentence using token edit distance, and penalizes candidates far from the estimated cursor. It searches up to 600 words ahead. It can look back eight words plus half the length of the preceding matched sentence to allow for omissions. Starts must advance. A short or weak match more than 24 words away must also fit the following sentence nearby. This helps keep a repeated phrase in a later chapter from pulling the match forward. Missing sentences share the gap between matches. An entirely unmatched transcript fails. Sparse matches can yield inaccurate timing without failing. Final encoding uses the original recording.

Both paths pad the end to a whole 100 ms frame before loudness adjustment and trim back to the intended duration to keep the final clip boundaries aligned. Both use FFmpeg's single-pass loudnorm filter targeting −16 LUFS, 24 kHz mono AAC at 56 kbps, chapter tags and faststart. A ten-hour final file is roughly 252 MB before container overhead. Synthesized audio needs about 3.5 GB of temporary PCM for ten hours because individual files and their concatenation coexist. Companion uploads can also temporarily occupy double their input size. Allow extra disk and monitor peak memory on long, image-heavy books.

AAC is the compressed audio format inside the M4A file. Mono keeps one channel for speech. The sample rate is 24,000 measurements per second. The target bitrate is 56,000 bits per second, about 7,000 bytes per second. Chapter markers and timing records are positions in one continuous file. An HTTP range request can start partway through that file.

Provider responses with 429 or server errors and transport failures get up to four attempts. Completed PCM or JSON checkpoints survive retries. A response lost before checkpointing can still be charged twice. Rates, quota and provider availability are outside the server's control.

## Provider costs

See [choosing narration](docs/NARRATION.md) for human recordings, a test pair and a way to compare voices.

Prices checked December 12, 2026. These are usage estimates in US dollars before taxes, retries and other account activity. The relevant inputs are the text submitted for synthesis and the duration of recordings submitted for transcription. Replaying a finished book does not invoke a speech API.

| Service | Published rate | How Cadence uses it |
| --- | --- | --- |
| [Google Chirp 3 HD](https://cloud.google.com/text-to-speech/pricing) | First 1 million characters per month free, then $30 per million | Optional. Cadence caps local reservations at 950,000 units and cannot see outside usage. |
| [DeepInfra Kokoro](https://deepinfra.com/hexgrad/Kokoro-82M) | $0.99 per million characters | Default paid fallback or explicit choice |
| [DeepInfra Orpheus](https://deepinfra.com/canopylabs/orpheus-3b-0.1-ft) | $7 per million characters | Alternative fallback or explicit choice |
| [Groq Whisper Large v3 Turbo](https://console.groq.com/docs/model/whisper-large-v3-turbo) | $0.04 per audio hour | Matching recording only. No synthesis charge for this path. |

Assume 500,000 submitted characters per generated book, mostly ASCII, or 10 hours per supplied recording. Each column represents a different way to process the month's books. Auto estimates assume an unused 950,000-unit budget, no Google overages, and no failed requests.

| Books per month | Kokoro only | Auto then Kokoro | Orpheus only | Auto then Orpheus | Supplied recordings |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | $0.50 | $0.00 | $3.50 | $0.00 | $0.40 |
| 2 | $0.99 | $0.05 | $7.00 | $0.35 | $0.80 |
| 5 | $2.48 | $1.53 | $17.50 | $10.85 | $2.00 |
| 10 | $4.95 | $4.01 | $35.00 | $28.35 | $4.00 |
| 20 | $9.90 | $8.96 | $70.00 | $63.35 | $8.00 |

For a mixed month, multiply the number of **paid** millions of characters by the appropriate rate, then add $0.04 per hour of supplied audio. For instance, five generated books using only Kokoro plus two ten-hour recordings cost about $3.28. The maximum monthly saving from 950,000 ASCII characters on Google is about $0.94 against Kokoro or $6.65 against Orpheus. For the no-Google setup and restore precautions see [operations](docs/OPERATIONS.md#narration-settings).

## Reading position

```mermaid
flowchart LR
    Time[Whole-book milliseconds] -->|Binary search| Sentence[Sentence ID]
    Sentence --> EPUB[EPUB href and quote]
    Sentence --> PDF[PDF page and bounding box]
    Sentence --> HTML[HTML span]
    EPUB -->|Visible quote or progression| Sentence
    PDF -->|First mapped sentence| Sentence
    HTML -->|Visible or tapped span| Sentence
    Sentence -->|Seek to start| Time
```

The [manifest types](crates/core/src/lib.rs) define the wire format. The Watch timeline leaves out anchors and sets each text field to an empty string. The iPhone uses Readium with a local publication server, PDFKit and WKWebView. The browser uses epub.js, PDF.js and the same server-generated HTML. Browser playback uses an audio element. Apple playback uses AVPlayer with MediaPlayer commands. Each samples the playhead at about 100 ms. Persisted updates are less frequent.

**Precision depends on the direction.** Opening Reading from a known time can target an exact text span, a quote inside an EPUB document or a region of a PDF page. The reverse direction is harder. A newly visible page contains many sentences. A page turn alone does not tell the reader which word the owner was looking at. A deliberate sentence choice is a stronger signal. A passive switch should preserve the saved millisecond offset. The sleep timer pauses playback after the chosen wall-clock interval or at the end of the current chapter. It does not put the system to sleep.

The browser reconstructs a normalized text index for each open EPUB section. This lets a quote cross an italic word, a line break or an excluded footnote marker. When a quote appears twice, the surrounding words help select the right copy. A tie goes to the location closest to the saved fraction through the chapter. A missing quote can leave the reader at the chapter start. After a deliberate scroll or page turn, the browser maps the first visible location to a matched sentence, with a chapter fraction as a fallback. The iPhone source passes a quote and progression to Readium on open and currently estimates the return position from progression. That path still needs simulator tests.

For PDF, the original layout keeps the selected page and flashes the region around a sentence. A page change selects the first mapped sentence on or after the new page. Reflow uses the extracted text. In the HTML reader a deliberate tap on a sentence identifies it directly. A scroll reports a sentence near the top of the viewport. After a change of sentence, playback starts at its beginning.

### How to check timing

Run `./scripts/check-timelines.sh` from the repo root. It sends the same four sentences through EPUB, PDF, Markdown and text, with and without companion audio. The tests use a temporary server database, the real job queue, FFmpeg, and local substitutes for speech APIs. The synthetic Google budget falls one byte short of covering the third sentence. The companion example includes an introduction and a changed word. The tests check submitted text, the MP3 that would go to Groq, the preserved ebook, generated M4A, chapter markers, sentence timing and the Watch's text-free timeline. TypeScript and Swift then read the server results and check playback positions and untimed bookmarks. The script uses Swift locally or the Swift 6.2 Podman image.

To measure encoding separately, run `cargo test --locked -p cadence-server audio::pipeline_tests -- --nocapture`. One test decodes the finished M4A and measures 35 transitions from known silent gaps to tones. Another uses a 16-minute recording with two synthetic transcripts and checks missing and repeated phrases around a 15-minute boundary. These checks cannot measure real speech recognition accuracy or where a particular book renders on an iPhone. Browser interaction and Mac testing are separate checks.

## Storage and replay

The [schema](crates/server/schema.sql) is applied at startup. The database uses WAL with FULL synchronization, foreign keys, a five-second busy timeout and one serialized connection to system SQLite. Identifiers and counters are ordinary columns. Book metadata and event bodies use JSON text. All variable SQL values use bound parameters.

| Table | Role |
| --- | --- |
| books | Book ID, metadata, source hash, sizes, readiness and deletion time |
| jobs | One row per book with status, stage, percentage, attempts and last error |
| reading_progress | Winning progress event per book |
| bookmarks | Winning event per bookmark UUID including removals |
| upload_sessions | File role, name, total size and expiry. The directory contains received parts. |
| sync_log | Monotonic sequence, unique incoming event ID, entity key and winning payload |
| google_tts_usage | Per-attempt reservations by month, book ID, sentence, attempt, cost and time. Contains no text or keys. |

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
    scratch/                Transcripts, segments and intermediate files until success
      <provider>/<id>.pcm   TTS checkpoint by provider and sentence ID
  backups/                  Database snapshots
```

The server derives paths from the configured data directory, book ID, source format and asset name. SQLite keeps the book record, sizes, state and sync information. The large files live outside the database. A successful companion job keeps the processed M4A and discards the uploaded recording, so retain your original recording elsewhere.

```mermaid
flowchart TD
    API[Cadence API] --- DB[(Server SQLite)]
    API --- Media[Original book, M4A, manifest and timeline]
    API <-->|Library and changes| Native[CadenceKit on iPhone and Watch]
    Native --- Local[(SQLite on each device)]
    Native --- Phone[Phone files including original and full manifest]
    Native --- Wrist[Watch audio and text-free timeline]
    API <-->|Library and changes| Browser[Web app]
    Browser --- State[localStorage for state and unsent changes]
    Browser --- Cache[Cache Storage for app and saved books]
```

- **iPhone and Watch** each use GRDB to store a local SQLite snapshot of library status, positions, bookmarks, pending events and sync cursor. Media live separately under Application Support. The Watch can receive bookmark records via sync even though the Watch player offers no bookmark editor.
- **Browser** stores a small library and sync state automatically. In a ready book's ••• menu choose **Save offline** to cache its media, source, manifest and any rendered text in this browser profile. **Remove download** deletes the local copy. The production service worker separately caches the web app. Storage belongs to the origin, including scheme and port. Clearing site data, private browsing cleanup or storage pressure can remove it. See [browser storage and eviction](https://developer.mozilla.org/en-US/docs/Web/API/Storage_API/Storage_quotas_and_eviction_criteria).
- **Database backups** run at 03:15 in the server's local time once the timer is enabled. The files stay under `data/backups/` on the same disk. Re-uploading creates a new ID and does not automatically restore a deleted book's progress or bookmarks.

### What a browser fetches

An unsaved book opens its manifest. In Reading, the browser loads the original EPUB or PDF or the generated HTML for Markdown or text. It asks the browser to defer audio loading. Listening allows metadata loading and byte-range requests as you play and seek. An open-ended range may extend to the end of the book. The browser decides when to stop buffering. An entire EPUB or PDF is required for the current reader. Switching modes or changing type in one session reuses the source or parsed PDF in memory. Closing the book releases it. The next session can revalidate files with the server.

A saved recording can play from Cache Storage through a local blob URL. If the browser has evicted the audio, the online player falls back to streaming. This is separate from the small amount of state stored for every visitor. The [browser suite](web/tests/browser.mjs) measures requests against a controlled range server, while the [integration suite](web/tests/integration.mjs) checks the real Rust API and offline replay.

### A walk with just the Watch

The Watch reads the downloaded M4A and a read-only timeline. The playhead lives in SQLite. The network carries progress events, synchronization requests and library refreshes. Audio is already on the Watch.

| Moment | What the app attempts |
| --- | --- |
| Playback | Sample roughly every 100 ms. Save locally after two more seconds of **audio position**. A seek or pause also commits progress. |
| Phone relay | Relay progress on the first save and roughly every ten seconds of wall time. Pause requests another relay of pending progress and an immediate server sync. |
| Connectivity available | Sync directly with the server about every 20 seconds while scheduled. Also try when the network returns, the app changes phase or you tap Sync now. |
| Spotty signal | Keep the newest pending progress for each book on disk. A failed transmission leaves it pending. An acknowledgement for an older checkpoint cannot erase a later pause. |
| Back near the phone | A received event is merged locally and forwarded to the server with the same event ID. If the phone already got the server copy, the second arrival changes nothing. |

There are two independent paths. [watchOS routes network traffic](https://developer.apple.com/documentation/watchos-apps/keeping-your-watchos-app-s-content-up-to-date) through the paired phone, Wi-Fi or cellular. Using the phone as a network proxy does not by itself update the phone app. Separately, WatchConnectivity can [wake a reachable iPhone app](https://developer.apple.com/documentation/watchconnectivity/wcsession/sendmessage%28_%3Areplyhandler%3Aerrorhandler%3A%29) with a message or [queue a background transfer](https://developer.apple.com/documentation/watchconnectivity/wcsession/transferuserinfo%28_%3A%29) for later. Neither route guarantees a particular delivery time. The OS can suspend a paused app before its final network request completes. Reopening either device gives it another chance to sync. In particular, a disconnected Watch that never delivered its final position must reconnect and run again or finish its queued relay.

The [player](apple/Packages/CadenceKit/Sources/CadenceKit/Player.swift), [library](apple/Packages/CadenceKit/Sources/CadenceKit/Library.swift) and [bridge](apple/Packages/CadenceKit/Sources/CadenceKit/Network.swift) implement these rules. Simulator fixtures deliberately isolate the demo library from WatchConnectivity. Test actual routing, background delivery and audio interruptions on hardware.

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
