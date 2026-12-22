# HTTP contract

All paths below start at `/api/v1`. The production origin is `https://books.christophermeyer.dev`. Browsers use their Access session. Native clients supply `CF-Access-Client-Id` and `CF-Access-Client-Secret`. Send `X-Device-Name` on every mutation. Use JSON unless a different type is listed.

## Library

| Request | Result |
| --- | --- |
| `GET /health` | `database`, `active_jobs`, `free_bytes`, `total_bytes` and `processing` |
| `GET /books` | Array ordered newest first, including `status`, `progress_pct`, `stage`, optional `error` and `progress` |
| `GET /books/{id}` | Same metadata plus live bookmarks and chapters when available |
| `PATCH /books/{id}` | Accepts `title`, `author` and `cover`. Cover is base64 JPEG or PNG without a data URL prefix. |
| `DELETE /books/{id}` | `204` after recording deletion and removing media |
| `POST /jobs/{id}/retry` | `202` for a failed server job. Use the book ID. |
| `POST /books/publish` | `201` (or `200` on idempotent replay) to import a completed PC-processed bundle |
| `GET /events` | SSE revision number on connection and changes. Re-fetch the list or details. Revisions reset on restart. |

Possible job states are `QUEUED`, `PROCESSING`, `READY` and `FAILED`. Use the separate `readable` flag for early web reading. `GET /books/{id}/{asset}` supports a single byte range and ETag validation. Asset names are `source`, `cover`, `rendered`, `manifest`, `timeline` and `audio`. The source is binary. Rendered HTML is served as text for deliberate insertion. The final two assets require `READY`. Audio and binary originals use identity encoding so partial downloads refer to the same byte offsets as full downloads.

### Local processing fields

`GET /health` reports local model and Whisper binary readiness on the server:

```json
{
  "database": "ok",
  "active_jobs": 0,
  "free_bytes": 42000000000,
  "total_bytes": 80000000000,
  "processing": {
    "location": "server",
    "narration_engine": "kokoro-82m",
    "narration_voice": "am_michael",
    "kokoro_model": "quantized",
    "kokoro_ready": true,
    "whisper_model": "small.en",
    "whisper_ready": true,
    "whisper_cli_ready": true,
    "models_dir": "/var/lib/cadence/models",
    "missing": [],
    "corrupt": []
  }
}
```

Book metadata records:
- `provider`: `kokoro` for new self-hosted books. Ready books created before the self-hosted migration retain their stored historical `provider` / `audio_source` fields and continue to play unchanged.
- `voice`: Kokoro voice ID (default `am_michael`), or empty string for human companion recordings.
- `audio_source`: `tts:kokoro` for generated narration or `human` for a supplied recording. The final `manifest.json` carries the same value.
- `processing_location`: `server` for server-processed books or `pc` for bundles published from the CLI.
- `client_job_id`: present on PC-published books; identifies the idempotent import key.

Retrying an unfinished legacy hosted job migrates it to local `kokoro` (`am_michael` unless the saved voice is a valid Kokoro voice) and discards any old hosted scratch checkpoints before re-processing.

## Uploads (server processing)

For at most `50,000,000` combined file bytes, `POST /books` as multipart form data with file field `book`, optional file `audio` and optional strings `title`, `author`, `provider` and `voice`. Both direct and chunked completion return HTTP `202` with `book_id` and `events`.

Both upload paths accept an omitted or empty `provider`, or `kokoro`. Legacy paid provider values (`auto`, `google-chirp3`, `deepinfra-kokoro`, `deepinfra-orpheus`) are rejected with HTTP `400`. For Kokoro narration, `voice` defaults to `am_michael` and must match `[a-z0-9_-]{1,64}`. Supply no `voice` when pairing companion `audio`. Missing local models or `whisper-cli` fail the background job after extraction so the job can be retried once models are installed.

For larger totals (or when uploading bundle files for `/books/publish`), use upload sessions:

1. `POST /uploads` once per file with `{"filename":"...","file_role":"...","total_size_bytes":12345}`.
   Supported roles, extensions and size ceilings:
   - `book`: `epub`, `pdf`, `md`, `markdown`, `txt` (up to `8,000,000,000` bytes)
   - `audio`: `mp3`, `m4b`, `m4a` (up to `8,000,000,000` bytes)
   - `cover`: `jpg`, `jpeg`, `png` (up to `20,000,000` bytes)
   - `rendered`: `html` (up to `50,000,000` bytes)
   - `manifest`, `timeline`: `json` (up to `100,000,000` bytes)
2. Read `upload_id` and `chunk_size_bytes` (`10,000,000`). `PUT` raw bytes to `/uploads/{upload_id}/chunks/{n}`, starting at zero. Every part except the last must be exactly `10,000,000` bytes; the last contains the exact remainder. Repeating an index replaces its content atomically. Success is `204`.
3. For server processing, `POST /uploads/{book_upload_id}/complete` with `{"audio_id":"AUDIO_UPLOAD_ID","title":"Optional override","author":"Optional override","voice":"am_michael"}`. Omit `audio_id` when there is no recording. An empty JSON object is valid. Do not complete the audio session separately.

Missing parts fail before ingestion. Sessions expire after 24 hours. Completion consumes sessions.

## Publishing a PC-processed bundle

When processing runs locally on a PC (`cadence push --where pc`), the CLI uploads each finished artifact via `/uploads` sessions (`book`, `audio` as `.m4a`, `manifest`, `timeline`, optional `cover`, and `rendered` for `md`/`txt`) and calls `POST /books/publish`:

```json
{
  "client_job_id": "0123456789abcdef0123456789abcdef",
  "title": "Optional override",
  "author": "Optional override",
  "provider": "kokoro",
  "voice": "am_michael",
  "audio_source": "tts:kokoro",
  "book_upload_id": "...",
  "audio_upload_id": "...",
  "manifest_upload_id": "...",
  "timeline_upload_id": "...",
  "cover_upload_id": null,
  "rendered_upload_id": null
}
```

The server validates every artifact before committing:
- `client_job_id` must be 32 lowercase hex characters.
- `audio` must be an `.m4a` verified with `ffprobe` for positive duration matching `manifest.duration_ms`.
- `manifest.json` and `timeline.json` must parse cleanly, share identical chapters and sentence boundaries, and have empty `text` and `anchor` fields on every Watch timeline entry.
- `rendered.html` is required for `md`/`txt` and rejected for `epub`/`pdf`.
- `audio_source` must match the manifest and metadata (`tts:kokoro` or `human`).

First import commits the book and a `READY` job atomically, records `client_job_id` in `published_imports`, consumes the upload sessions, emits an SSE update, and returns HTTP `201`:

```json
{
  "book_id": "74eea2c719fb437d855c9667b1a79520",
  "already_published": false,
  "events": "/api/v1/events"
}
```

Replaying the same `client_job_id` (for example after a dropped HTTP response) returns HTTP `200` with `"already_published": true` and the original `book_id`, without creating a duplicate book.

## Sync

`POST /sync` with a nonnegative cursor and up to `1,000` events. Start at zero. A pull-only request uses an empty array. Replace the example IDs with the book's returned ID and unique client event IDs.

```json
{
  "since_seq": 12,
  "events": [{
    "event_id": "9ff9ba3c-b23a-4338-b123-61af14c9c521",
    "kind": "progress",
    "book_id": "74eea2c719fb437d855c9667b1a79520",
    "chapter_index": 0,
    "sentence_id": 2,
    "audio_offset_ms": 8050,
    "last_mode": "listening",
    "updated_at": "2026-12-11T21:04:15.125Z",
    "device_name": "watch",
    "client_seq": 1797023055125
  }]
}
```

For a bookmark set `kind` to `bookmark`, add a stable UUID in `id` and an optional `label`. Removal uses a fresh `event_id`, the same `id` and an RFC 3339 `deleted_at` timestamp. The response contains `new_seq`, `acked` (event IDs), and `changes`. Progress and bookmark changes use the event shape. Library changes contain `id` and `deleted_at`, with `null` for a live book. Fetch `/books` to refresh metadata. Persist the merged state and cursor together. Re-send unacknowledged events with their original IDs.

Application errors generally return a JSON `{"error":"..."}` message. Expect HTTP `400` for invalid inputs or rejected bundle validation, `401` for a rejected origin assertion, `403` for missing mutation headers, `404` for absent entities or files, `416` for invalid byte ranges and framework-specific `4xx` responses for malformed or oversized bodies. Access may intercept a request before it reaches the origin.
