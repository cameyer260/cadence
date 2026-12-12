---
name: cadence
description: Upload an ebook or matching audiobook to the owner's Cadence library, list books, check processing status, or retry or delete a job with the local cadence CLI. Use when the user asks to add a book to Cadence or to check on a Cadence upload.
---

Run `cadence ls` first to check connectivity and avoid duplicate uploads. If the command is missing, ask the owner to run `scripts/install-cli.sh` from the Cadence checkout and put `~/.local/bin` on PATH. If the CLI needs credentials, ask the owner to run `cadence login` in a terminal. Never read or print config.toml or service secrets.

- Use `cadence push "/path/book.epub" --watch` for an authorized upload. PDF with selectable text, Markdown and plain text are also supported. Quote filenames.
- Add `--audio "/path/book.m4b"` for a matching recording (.mp3 and .m4a also work). Cadence sends this audio to Groq. Without audio it sends the extracted text to a speech provider. Both operations can incur charges.
- Optional flags are `--title`, `--author`, `--provider` and `--voice`. Omit them unless the owner asks. The server defaults to `auto` unless configured otherwise. Auto can send text to Google and then paid DeepInfra in the same book. The local Google allowance cannot guarantee zero charges. Use `--voice` only with an explicit `--provider` of `google-chirp3`, `deepinfra-kokoro` or `deepinfra-orpheus`. Let the CLI handle chunk sizes.
- Record the printed book ID. Use `cadence status ID` after an interruption before attempting another upload. Use `cadence retry ID` for a failed job once its cause is addressed.
- Use `cadence rm ID` only when the user requested deletion from the cloud library and the intended book is unambiguous. Removing a local download is a separate action in the app.

Report the ID, title and actual status. A queued job still needs processing.
