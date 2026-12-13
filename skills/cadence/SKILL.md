---
name: cadence
description: Turn research or a conversation into a self-contained Markdown listening brief for Cadence, upload ebooks or matching audiobooks, and manage jobs with the cadence CLI. Use when the owner asks for a Cadence brief, an audio-ready walk read, or work on the Cadence library.
---

## Write a listening brief

When asked to turn research, questions or a conversation into something to listen to, save one UTF-8 Markdown file. A writing request alone ends with that file. Only send material to the library when the owner requests an upload.

1. Inventory the questions, including side questions, constraints, points of confusion and later corrections. Pick a length proportional to the topic. If a walk duration is given, budget roughly 145 words per minute and report that the duration is an estimate.
2. Write for someone listening without the conversation or a screen. Open with the motivating problem. Explain unfamiliar terms, prerequisites and units before using them. Build a connected argument with concrete examples, transitions and a conclusion. Cut conversational filler. Name unresolved questions and distinguish evidence from inference.
3. Research when requested or needed. Verify important claims with reliable sources. Attribute evidence naturally in the prose and use descriptive Markdown link labels so listeners hear meaningful words. Avoid naked URLs, reference-number clutter, wide tables, code dumps, and references such as “above” or “as we discussed.” Keep material essential to comprehension in the spoken text.
4. Use one top-level heading for each major chapter. Cadence also makes second-level headings into chapters. Use smaller headings sparingly. Headings are read aloud. Avoid a standalone book title that would create a title-only chapter. Keep paragraphs focused and individual sentences comfortably under 450 UTF-8 bytes.
5. Check the draft against the full question inventory, read the transitions as uninterrupted speech, and remove repeated introductions. Give the owner the file path, approximate listening time and any material unknowns. Keep private source notes out of the file unless requested.

## Work with the library

For library operations, run `cadence ls` first to check connectivity and avoid duplicate uploads. If the command is missing, ask the owner to run `scripts/install-cli.sh` from the Cadence checkout and put `~/.local/bin` on PATH. If the CLI needs credentials, ask the owner to run `cadence login` in a terminal. Never read or print config.toml or service secrets.

- Use `cadence push "/path/book.epub" --watch` for an authorized upload. PDF with selectable text, Markdown and plain text are also supported. Quote filenames.
- Add `--audio "/path/book.m4b"` for a matching recording (.mp3 and .m4a also work). Cadence sends this audio to Groq. Without audio it sends the extracted text to a speech provider. Both operations can incur charges.
- Optional flags are `--title`, `--author`, `--provider` and `--voice`. Omit them unless the owner asks. The server defaults to `auto` unless configured otherwise. Auto can send text to Google and then paid DeepInfra in the same book. The local Google allowance cannot guarantee zero charges. Use `--voice` only with an explicit `--provider` of `google-chirp3`, `deepinfra-kokoro` or `deepinfra-orpheus`. Let the CLI handle chunk sizes.
- Record the printed book ID. Use `cadence status ID` after an interruption before attempting another upload. Use `cadence retry ID` for a failed job once its cause is addressed.
- Use `cadence rm ID` only when the user requested deletion from the cloud library and the intended book is unambiguous. Removing a local download is a separate action in the app.

Report the ID, title and actual status. A queued job still needs processing.
