# Choosing narration

Start with a human recording for a book where the performance matters. For a research brief, an article or a book without a suitable recording, try Kokoro. Both paths produce one seekable M4A, chapter markers and sentence times. Playback never calls a speech service.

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

Cadence takes **one** MP3, M4A or M4B with one EPUB, selectable PDF, Markdown or text file. Extract ZIPs first. An audiobook divided across several files needs joining in playback order before upload. Keep the original recording. The server removes its temporary copy after encoding. A DRM-free download describes the file format. Check that you have permission to send the audio to a transcription service. Only the audio goes to Groq. The ebook comparison runs on your server.

### A first test with a known narrator

Try Murray Leinster’s *The Machine That Saved the World*. [Phil Chenevert reads it on LibriVox](https://librivox.org/the-machine-that-saved-the-world-by-murray-leinster/). The page offers a single M4B, about 97 minutes long. [Project Gutenberg has the EPUB](https://www.gutenberg.org/ebooks/26174). At [Groq's listed rate](https://console.groq.com/docs/speech-to-text) the transcription costs about $0.06 before retries. This is a suggested pair. The local test suite does not download it or contact Groq.

Compare the first paragraph, a page after the introduction, the first words after 15 minutes, a chapter boundary and the closing minute. Pause on a recognizable phrase, open Reading, then return without scrolling. Check both the text and the resumed offset. Note the time and the displayed words if either is wrong. See [how the aligner handles differences](../ARCHITECTURE.md#audio-and-timing).

## Choosing a generated voice

Michael (`am_michael`) is the chosen Kokoro voice after the local listening comparison. Use `deepinfra-kokoro` for a full book in that voice, or let Auto use Kokoro when no Google key is configured. Check the hosted version on a short passage with dialogue, names and numbers before starting a long book.

| Choice | 10,000 characters | 500,000 characters | What to listen for |
| --- | ---: | ---: | --- |
| [Kokoro](https://deepinfra.com/hexgrad/Kokoro-82M), default `am_michael` | $0.01 | $0.50 | Comfort over time and pronunciation. Try a second voice before changing models. |
| [Orpheus](https://deepinfra.com/canopylabs/orpheus-3b-0.1-ft), default `tara` | $0.07 | $3.50 | Whether the change in expressiveness helps with dialogue. |
| [Google Chirp 3 HD](https://docs.cloud.google.com/text-to-speech/docs/chirp3-hd), default Aoede | $0 in allowance | $0 in allowance | Compare Google's samples before enabling billing. Cadence blocks explicit Google jobs that exceed its local allowance. |
| [ElevenLabs Multilingual v2](https://elevenlabs.io/pricing/api) | $0.80 | $40 | A potential future comparison at the published usage rate. No Cadence integration. |

Rates checked December 13, 2026, in USD, before taxes, retries and account-specific fees. See [monthly estimates](../ARCHITECTURE.md#provider-costs) and [provider configuration](OPERATIONS.md#narration-settings). With no Google key, Auto uses Kokoro by default. Google remains an optional comparison. A provider selected explicitly uses one voice throughout the book. Auto can switch once. No current setting assigns different actors to characters.

### A useful listening test

1. Start with [Kokoro's demo](https://huggingface.co/spaces/hexgrad/Kokoro-TTS) or the free samples on Google's voice page. Avoid entering private content in a public demo.
2. Once services are configured and a paid trial is intended, upload the same short file twice with different titles and **explicit** providers. A 10,000-character comparison of Kokoro and Orpheus costs about eight cents total. Keep the text and playback speed constant.
3. Listen through headphones on a walk. After ten minutes, judge whether you were following the ideas, whether you had to rewind and whether sentence endings became distracting. Try a chapter of fiction separately. Keep human narration for material where the performance matters.
4. Listen for a fresh start or a pause after every sentence. Cadence requests one segment at a time. A provider's demo that reads a paragraph in one request can sound more connected. Longer requests would also require a new way to locate sentences inside the audio. Changing only the provider cannot address that difference.

For an agent-written briefing, see [writing for a walk](SKILLS.md#writing-for-a-walk).
