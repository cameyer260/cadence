# Choosing narration

Start with a human recording for a book where the performance matters. For an article, paper or book without a suitable recording, generate speech locally with Kokoro-82M (`am_michael`). Both paths produce one seekable M4A, chapter markers and sentence times. Everything runs on your own PC or private server with no paid speech APIs and no transmission of private books or recordings to third parties.

## Finding a human performance

Search for the **title, author, language and narrator**. Check whether the edition is unabridged and has the same translation, chapter order and opening paragraphs as your text. Listen to a sample first. A recording with an introduction can still work. An abridgment, an adaptation for radio or a different translation can drift badly.

| Where to look | What you can get |
| --- | --- |
| [Find Audiobooks](https://find-audiobooks.com/) and [AudiobookDB](https://audiobookdb.org/) | Cross-store discovery and edition information. Check file availability at the actual source. |
| [Loyal Books](https://www.loyalbooks.com/) | A useful first stop for classics. For example, the [Emma page](https://www.loyalbooks.com/book/emma-by-jane-austen) lists both M4B and EPUB downloads. |
| [LibriVox](https://librivox.org/search) and [Project Gutenberg](https://www.gutenberg.org/) | Volunteer readings and downloadable texts. LibriVox lists the reader, duration and often a link to the source text. Look for a solo reading or a cast you enjoy. Check the work's public-domain status where you live. |
| [Libro.fm](https://libro.fm/) | A broad catalog of commercial titles. Its [Files menu](https://support.libro.fm/support/solutions/articles/48000695426-how-do-i-download-audiobook-files-to-listen-on-my-computer-) offers a single DRM-free M4B or a collection of MP3 tracks. Choose the M4B. Check the narrator and preview, since [AI labels depend on publisher data](https://blog.libro.fm/an-update-on-libro-fms-response-to-ai-narration/). |
| [Downpour](https://downpour.com/pages/faq) | Another option for commercial recordings. Some publishers require DRM. Confirm that the particular purchase offers an unprotected file. |
| [Libby](https://help.libbyapp.com/en-us/6022.htm) | A good place to listen through a library. A loan downloaded inside the app does not supply Cadence with a standalone file. |

Cadence takes **one** MP3, M4A or M4B with one EPUB, selectable PDF, Markdown or text file. Extract ZIPs first. An audiobook divided across several files needs joining in playback order before upload. Keep the original recording; after encoding, the server or PC worker keeps only the mastered M4A. Transcription and text alignment run locally with `whisper-cli` (`ggml-org/whisper.cpp` `v1.9.6`).

### Companion alignment: `small.en` vs `turbo`

Cadence supports two local Whisper models (`CADENCE_WHISPER_MODEL`):

| Setting | File | Size | License | Notes |
| --- | --- | ---: | --- | --- |
| `small.en` (default) | `ggml-small.en.bin` | ~488 MB | MIT | Fast English alignment with DTW word timestamps. Recommended default for English audiobooks. |
| `turbo` (optional) | `ggml-large-v3-turbo-q5_0.bin` | ~574 MB | MIT | Multilingual fallback for non-English or heavily accented recordings; ~3.8× slower and ~100 MB more RAM on CPU. |

#### Measured real-speech alignment check

Tested locally against Murray Leinster's *The Machine That Saved the World* ([LibriVox M4B read by Phil Chenevert](https://librivox.org/the-machine-that-saved-the-world-by-murray-leinster/), 96.7 minutes, + [Project Gutenberg EPUB #26174](https://www.gutenberg.org/ebooks/26174)):

- **5-minute opening clip (Ryzen 7 9800X3D, 8 threads):** `small.en` transcribed in 23.42 s (12.8× real-time, 650 words) vs `turbo` in 100.18 s (3.0× real-time, 647 words). `small.en` preserved headings and short words (`CHAPTER`, `We`, `end of part 4`) that `turbo` occasionally dropped.
- **Full 96.7-minute book (`small.en`):** end-to-end alignment and M4A mastering finished in 434.24 s (13.37× real-time). Measured timing drift across the opening paragraph, 15-minute chunk boundary, mid-book, chapter boundary at 75 minutes, and closing minute at 96:20 was **≤ 80 ms** (0 ms at 48m and 96:20).

## Self-hosted Kokoro-82M narration

**Michael (`am_michael`)** is the default voice. Cadence runs Kokoro-82M locally in Rust using `loqui-g2p` (MIT, pure Rust with bundled English lexicons and neural fallback—no `espeak-ng` or GPL runtime) and ONNX Runtime CPU (`ort`, Apache-2.0) against pinned weights from `onnx-community/Kokoro-82M-v1.0-ONNX` (Apache-2.0).

| Setting (`CADENCE_KOKORO_MODEL`) | File | Size | License | Notes |
| --- | --- | ---: | --- | --- |
| `quantized` (default) | `model_quantized.onnx` | ~92 MB | Apache-2.0 | Faster, smaller download and ~75 MB lower peak RSS; verified 358/358 words transcribed back by Whisper and matched the reference duration (142.3 s vs 144.0 s reference). |
| `fp32` (optional) | `model.onnx` | ~325 MB | Apache-2.0 | Unquantized baseline for side-by-side listening comparisons (142.5 s on the same passage). |

Additional required files: `tokenizer.json` and `am_michael.bin` (both Apache-2.0, pinned by Hugging Face commit and SHA-256).

### Provisioning and custom voices

Models are never auto-downloaded during book ingestion or tests. Provision them explicitly on each machine that will process books:

```sh
cadence models status
cadence models install           # installs defaults: kokoro quantized + am_michael + whisper small.en
cadence models install --all     # also installs kokoro fp32 and whisper turbo
cadence models verify            # offline SHA-256 verification
```

To try another Kokoro voice file, place `<voice>.bin` under `<models_dir>/kokoro-v1/` and pass `--voice <voice>` to `cadence push` (or the web upload form). Supply no `--voice` when aligning a human recording.

### Processing location: PC vs server

- **Your PC (`cadence push <book> --where pc`)**: best for full novels and long audiobooks. Runs at ~14× real-time on a desktop Ryzen CPU, survives closing your terminal or agent session, works completely offline, and publishes the finished bundle to the server automatically once reachable.
- **The server (web upload or `cadence push <book> --where server`)**: convenient for short articles or when away from your desktop, constrained by the VPS container's CPU and memory limits.

See [architecture](../ARCHITECTURE.md#self-hosted-inference-and-benchmarks) for measured desktop and VPS-capped container benchmarks, and [operations](OPERATIONS.md#models-and-processing-settings) for environment variables and recovery.
