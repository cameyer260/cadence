# HTTP contract

All paths below start at `/api/v1`. The production origin is `https://books.christophermeyer.dev`. Browsers use their Access session. Native clients supply CF-Access-Client-Id and CF-Access-Client-Secret. Send X-Device-Name on every mutation. Use JSON unless a different type is listed.

## Library

| Request | Result |
| --- | --- |
| GET /health | database, active_jobs, free_bytes, total_bytes and tts |
| GET /books | Array ordered newest first, including status, progress_pct, stage, optional error and progress |
| GET /books/{id} | Same metadata plus live bookmarks and chapters when available |
| PATCH /books/{id} | Accepts title, author and cover. Cover is base64 JPEG or PNG without a data URL prefix. |
| DELETE /books/{id} | 204 after recording deletion and removing media |
| POST /jobs/{id}/retry | 202 for a failed job. Use the book ID. |
| GET /events | SSE revision number on connection and changes. Re-fetch the list or details. Revisions reset on restart. |

Possible job states are QUEUED, PROCESSING, READY and FAILED. Use the separate readable flag for early web reading. GET /books/{id}/{asset} supports a single byte range and ETag validation. Asset names are source, cover, rendered, manifest, timeline and audio. The source is binary. Rendered HTML is served as text for deliberate insertion. The final two assets require READY. Audio and binary originals use identity encoding so partial downloads refer to the same byte offsets as full downloads.

### Narration fields

`GET /health` includes the server's current settings and local reservations. A disabled server can have a nonzero remaining count when a key is missing. Check `google_enabled` first.

```json
{
  "tts": {
    "default_provider": "auto",
    "fallback_provider": "deepinfra-kokoro",
    "google_enabled": true,
    "google_limit_chars": 950000,
    "google_reserved_chars": 125000,
    "google_remaining_chars": 825000
  }
}
```

A book's `requested_provider` records the selection after server defaults. `provider` starts with that value, then names the first narrator. `provider_reason` is optional display text. When Auto splits a book, `fallback_provider` names the second narrator and `fallback_from_sentence` is the **zero-based** ID of its first sentence. Display that index plus one to readers. A book narrated entirely by DeepInfra has no split fields. Older books can omit the request and reason.

`audio_source` is `human` for a supplied recording, `tts:auto` while Auto is pending, or `tts:` followed by the selected provider or providers in order. A split can produce `tts:google-chirp3+deepinfra-kokoro`. Use this field to identify companion recordings regardless of provider settings. The final manifest also includes the source.

## Uploads

For at most 50,000,000 combined file bytes, POST /books as multipart form data with file field book, optional file audio and optional strings title, author, provider and voice. Both direct and chunked completion return HTTP 202 with book_id and events.

Both upload paths accept `provider` values `auto`, `google-chirp3`, `deepinfra-kokoro` or `deepinfra-orpheus`. Omit the field to take the configured default. Omit `voice` for Auto. Kokoro uses `am_michael` (Michael) by default, including when Auto falls back to Kokoro. Google voice overrides must have the form `en-US-Chirp3-HD-Aoede`. Supply neither field with paired audio. Invalid choices can fail the upload with HTTP 400. A missing speech key or exhausted explicit Google allowance fails the background job after extraction.

For larger totals, use sessions for both files even if one is small.

1. POST /uploads once for each file. Send for example `{"filename":"recording.m4b","file_role":"audio","total_size_bytes":61234567}`. The ebook role is book. The file size must be between 1 and 8,000,000,000 bytes.
2. Read upload_id and chunk_size_bytes. PUT raw bytes to /uploads/{upload_id}/chunks/{n}, starting at zero. Every part except the last must be exactly 10,000,000 bytes. The last contains the exact remainder. Repeating an index replaces its content. Success is 204.
3. POST /uploads/{book_upload_id}/complete with `{"audio_id":"AUDIO_UPLOAD_ID","title":"Optional override"}`. Omit audio_id when there is no recording. An empty object is valid. Do not complete the audio session separately.

Missing parts fail before ingestion. Sessions expire after 24 hours. Completion consumes sessions. If a response is lost, check the library before re-uploading.

## Sync

POST /sync with a nonnegative cursor and up to 1,000 events. Start at zero. A pull-only request uses an empty array. Replace the example IDs with the book's returned ID and unique client event IDs.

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

For a bookmark set kind to bookmark, add a stable UUID in id and an optional label. Removal uses a fresh event_id, the same id and an RFC 3339 deleted_at timestamp. The response contains new_seq, acked (event IDs), and changes. Progress and bookmark changes use the event shape. Library changes contain id and deleted_at, with null for a live book. Fetch /books to refresh metadata. Persist the merged state and cursor together. Re-send unacknowledged events with their original IDs.

Application errors generally return a JSON error message. Expect HTTP 400 for invalid inputs, 401 for a rejected origin assertion, 403 for missing mutation headers, 404 for absent entities or files, 416 for invalid byte ranges and framework-specific 4xx responses for malformed or oversized bodies. Access may intercept a request before it reaches the origin.
