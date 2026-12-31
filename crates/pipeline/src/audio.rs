//! Checkpoint speech or companion timestamps and master a single seekable M4A.
use crate::{
    KokoroEngine, ModelConfig, Synthesizer, TimedWord, Transcriber, WhisperCli, models::voice_name,
    whisper::parse_words,
};
use anyhow::{Context, Result, ensure};
use cadence_core::*;
use once_cell::unsync::OnceCell;
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path, process::Command};

mod bundle;
pub use bundle::{ValidatedBundle, make_timeline, validate_bundle};

const CHUNK_MS: u64 = 900_000;
type Stage<'a> = dyn FnMut(&str, i64) -> Result<()> + 'a;

fn ff() -> Command {
    let mut c = Command::new("ffmpeg");
    c.args([
        "-v",
        "error",
        "-nostdin",
        "-y",
        "-protocol_whitelist",
        "file",
        "-threads",
        "1",
    ]);
    c
}
fn check(c: &mut Command) -> Result<()> {
    ensure!(c.status()?.success(), "ffmpeg failed to process audio");
    Ok(())
}
fn probe(file: &Path, require_m4a: bool) -> Result<u64> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-select_streams",
            "a:0",
            "-show_entries",
            "format=format_name,duration:stream=codec_type,codec_name,duration",
            "-of",
            "json",
        ])
        .arg(file)
        .output()
        .context("cannot run ffprobe")?;
    ensure!(output.status.success(), "invalid audio file");
    let info: Value = serde_json::from_slice(&output.stdout)?;
    let format = &info["format"];
    let audio = &info["streams"][0];
    ensure!(
        audio["codec_type"] == "audio" && audio["codec_name"].is_string(),
        "missing audio stream"
    );
    if require_m4a {
        ensure!(
            format["format_name"]
                .as_str()
                .is_some_and(|names| names.split(',').any(|n| n == "m4a")),
            "expected M4A container"
        );
    }
    let seconds = audio["duration"]
        .as_str()
        .or_else(|| format["duration"].as_str())
        .context("missing audio duration")?
        .parse::<f64>()?;
    ensure!(seconds > 0. && seconds < 360000., "invalid duration");
    Ok((seconds * 1000.).round() as u64)
}

fn checkpoint(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut part =
        tempfile::NamedTempFile::new_in(path.parent().context("missing checkpoint directory")?)?;
    part.write_all(bytes)?;
    part.persist(path)?;
    Ok(())
}

fn check_key(key: &str) -> Result<()> {
    ensure!(
        !key.is_empty()
            && !matches!(key, "." | "..")
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
        "invalid checkpoint model key"
    );
    Ok(())
}

fn narrate(
    scratch: &Path,
    m: &mut Manifest,
    voice: &str,
    model_key: &str,
    synth: &dyn Synthesizer,
    on_stage: &mut Stage<'_>,
) -> Result<()> {
    check_key(model_key)?;
    let voice = voice_name(voice)?;
    let cache = scratch.join("kokoro-v1").join(model_key).join(voice);
    let total = m.sentences.len();
    let mut size = 0;
    on_stage("Narrating", 10)?;
    fs::create_dir_all(&cache)?;
    let mut out = fs::File::create(scratch.join("book.raw"))?;
    for (i, s) in m.sentences.iter_mut().enumerate() {
        let path = cache.join(format!("{}.pcm", s.id));
        if !path
            .metadata()
            .is_ok_and(|f| f.is_file() && f.len() > 0 && f.len() % 2 == 0)
        {
            let bytes = synth.synthesize_pcm(&s.text, voice)?;
            ensure!(
                !bytes.is_empty() && bytes.len() % 2 == 0,
                "invalid PCM for sentence {}",
                s.id
            );
            checkpoint(&path, &bytes)?;
        }
        // Accumulate bytes before rounding so fractional milliseconds never add drift.
        s.start_ms = size / 48;
        size += std::io::copy(&mut fs::File::open(path)?, &mut out)?;
        on_stage("Narrating", 10 + (75 * (i + 1) / total) as i64)?;
    }
    m.audio_source = AUDIO_SOURCE_KOKORO.into();
    m.finish(size / 48);
    Ok(())
}

fn companion(
    scratch: &Path,
    input: &Path,
    m: &mut Manifest,
    whisper_key: &str,
    transcriber: &dyn Transcriber,
    on_stage: &mut Stage<'_>,
) -> Result<()> {
    check_key(whisper_key)?;
    let duration = probe(input, false)?;
    let total = duration.div_ceil(CHUNK_MS);
    let mut transcript = vec![];
    let cache = scratch.join("whisper").join(whisper_key);
    for i in 0..total {
        on_stage("Transcribing", 10 + (i * 75 / total) as i64)?;
        let offset = i * CHUNK_MS;
        let path = cache.join(format!("{i}.json"));
        let words = if path.try_exists()? {
            parse_words(&fs::read(path)?)?
        } else {
            fs::create_dir_all(&cache)?;
            let wav = tempfile::Builder::new()
                .suffix(".wav")
                .tempfile_in(scratch)?;
            check(
                ff().arg("-ss")
                    .arg((offset / 1000).to_string())
                    .arg("-i")
                    .arg(input)
                    .arg("-t")
                    .arg((CHUNK_MS / 1000).to_string())
                    .args([
                        "-map",
                        "0:a:0",
                        "-ac",
                        "1",
                        "-ar",
                        "16000",
                        "-c:a",
                        "pcm_s16le",
                    ])
                    .arg(wav.path()),
            )?;
            let words = transcriber.transcribe_chunk(wav.path())?;
            checkpoint(&path, &serde_json::to_vec(&json!({"words": words}))?)?;
            words
        };
        for w in words {
            let token = word(&w.word);
            if !token.is_empty() {
                transcript.push((token, offset + w.start_ms.min(CHUNK_MS)));
            }
        }
    }
    on_stage("Aligning", 86)?;
    align(m, &transcript, duration)?;
    m.audio_source = AUDIO_SOURCE_HUMAN.into();
    Ok(())
}

// Load the selected engine on the first cache miss. A companion job can run
// without Kokoro installed and a fully checkpointed job can master offline
// even when its model was removed after generation.
struct LocalEngines<'a> {
    config: &'a ModelConfig,
    synth: OnceCell<KokoroEngine>,
    transcriber: OnceCell<WhisperCli>,
}

impl Synthesizer for LocalEngines<'_> {
    fn synthesize_pcm(&self, text: &str, voice: &str) -> Result<Vec<u8>> {
        self.synth
            .get_or_try_init(|| KokoroEngine::new(self.config))?
            .synthesize_pcm(text, voice)
    }
}

impl Transcriber for LocalEngines<'_> {
    fn transcribe_chunk(&self, path: &Path) -> Result<Vec<TimedWord>> {
        self.transcriber
            .get_or_try_init(|| WhisperCli::new(self.config))?
            .transcribe_chunk(path)
    }
}

impl ModelConfig {
    /// Run one local job with checkpoint keys derived from the selected models.
    pub fn build_audio(
        &self,
        dir: &Path,
        manifest: &mut Manifest,
        voice: &str,
        on_stage: &mut Stage<'_>,
    ) -> Result<()> {
        let engines = LocalEngines {
            config: self,
            synth: OnceCell::new(),
            transcriber: OnceCell::new(),
        };
        build_audio(
            dir,
            manifest,
            voice,
            &self.kokoro_model,
            &self.whisper_model,
            &engines,
            &engines,
            on_stage,
        )
    }
}

/// Process the already extracted manifest. Each invocation uses only the engine
/// for the selected route, determined by the presence of the companion file.
/// Callers own the early and final manifest writes and remove scratch on success.
#[allow(clippy::too_many_arguments)]
pub fn build_audio(
    dir: &Path,
    manifest: &mut Manifest,
    voice: &str,
    model_key: &str,
    whisper_key: &str,
    synth: &dyn Synthesizer,
    transcriber: &dyn Transcriber,
    on_stage: &mut Stage<'_>,
) -> Result<()> {
    bundle::check_structure(manifest)?;
    let input = dir.join("companion");
    let human = input.try_exists()?;
    let scratch = dir.join("scratch");
    if human {
        companion(
            &scratch,
            &input,
            manifest,
            whisper_key,
            transcriber,
            on_stage,
        )?;
    } else {
        narrate(&scratch, manifest, voice, model_key, synth, on_stage)?;
    }
    on_stage("Mastering", 92)?;
    normalize(&scratch, manifest, human)
}

fn normalize(dir: &Path, m: &Manifest, human: bool) -> Result<()> {
    let mut meta = fs::File::create(dir.join("chapters.txt"))?;
    writeln!(meta, ";FFMETADATA1")?;
    for c in &m.chapters {
        if c.end_ms > c.start_ms {
            writeln!(
                meta,
                "[CHAPTER]\nTIMEBASE=1/1000\nSTART={}\nEND={}\ntitle={}",
                c.start_ms,
                c.end_ms,
                c.title.replace(['=', ';', '#', '\\', '\r', '\n'], " ")
            )?;
        }
    }
    let mut cmd = ff();
    cmd.current_dir(dir);
    if human {
        cmd.args(["-i", "../companion"]);
    } else {
        cmd.args(["-f", "s16le", "-ar", "24000", "-ac", "1", "-i", "book.raw"]);
    }
    // loudnorm pads a final partial 100 ms frame inside its 3 s lookahead, which
    // delays the closing sentences. Feed it whole frames and cut back to the manifest.
    let filter = format!(
        "apad=whole_dur={}ms,loudnorm=I=-16:TP=-1.5:LRA=11,atrim=end={}ms",
        (m.duration_ms / 100 + 1) * 100,
        m.duration_ms
    );
    check(cmd.args([
        "-f",
        "ffmetadata",
        "-i",
        "chapters.txt",
        "-map",
        "0:a:0",
        "-map_metadata",
        "1",
        "-map_chapters",
        "1",
        "-af",
        &filter,
        "-ac",
        "1",
        "-ar",
        "24000",
        "-c:a",
        "aac",
        "-b:a",
        "56k",
        "-movflags",
        "+faststart",
        "out.m4a",
    ]))?;
    fs::rename(dir.join("out.m4a"), dir.join("../audio.m4a"))?;
    Ok(())
}

fn word(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
// Bounded token edit distance. Favor nearby anchors, allow gaps for omitted passages.
fn distance(a: &[String], b: &[(String, u64)]) -> usize {
    let mut row: Vec<_> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, (y, _)) in b.iter().enumerate() {
            let cost = (prev + usize::from(x != y))
                .min(1 + row[j])
                .min(1 + row[j + 1]);
            prev = row[j + 1];
            row[j + 1] = cost;
        }
    }
    row[b.len()]
}
/// Edit errors of a sentence's first ten tokens against the transcript at `j`,
/// when the window is plausible: under half the tokens wrong.
fn fit(tokens: &[String], t: &[(String, u64)], j: usize) -> Option<usize> {
    let n = tokens.len().min(10);
    if n == 0 || j + n > t.len() {
        return None;
    }
    if !tokens[..n.min(3)].contains(&t[j].0) && (n < 3 || tokens[1] != t[j + 1].0) {
        return None;
    }
    let errors = distance(&tokens[..n], &t[j..j + n]);
    (errors * 2 < n).then_some(errors)
}
fn align(m: &mut Manifest, t: &[(String, u64)], duration: u64) -> Result<()> {
    let tokens: Vec<Vec<String>> = m
        .sentences
        .iter()
        .map(|s| {
            s.text
                .split_whitespace()
                .map(word)
                .filter(|x| !x.is_empty())
                .collect()
        })
        .collect();
    // Whether the next spoken sentence follows a candidate match closely.
    let confirmed = |k: usize, j: usize| {
        let Some(next) = (k + 1..tokens.len()).find(|&x| !tokens[x].is_empty()) else {
            return false;
        };
        let end = j + tokens[k].len();
        (end.saturating_sub(8).max(j + 1)..=end + 8).any(|x| fit(&tokens[next], t, x).is_some())
    };
    let mut cursor = 0usize;
    let mut after = 0usize;
    let mut spoken = 0usize;
    let mut hits = vec![];
    for (k, own) in tokens.iter().enumerate() {
        let n = own.len().min(10);
        if n == 0 {
            continue;
        }
        let mut best = None;
        // Look back past a reading that dropped words, never before the last match.
        let from = cursor.saturating_sub(8 + spoken / 2).max(after);
        for j in from..(cursor + 600).min(t.len()) {
            let Some(errors) = fit(own, t, j) else {
                continue;
            };
            // A short or loose match far from the cursor is more often the same
            // words elsewhere than a skipped passage: require the next sentence too.
            let far = cursor.abs_diff(j);
            if far > 24 && n - errors < 6 && !confirmed(k, j) {
                continue;
            }
            let score = errors * 15 + far.min(100) / 3;
            if best.is_none_or(|(old, _)| score < old) {
                best = Some((score, j))
            }
            if score == 0 {
                break;
            }
        }
        if let Some((_, pos)) = best {
            hits.push((k, pos));
            cursor = pos + own.len();
            after = pos + 1;
            spoken = own.len();
        }
    }
    ensure!(!hits.is_empty(), "no matching speech found");
    let mut last = (0, 0);
    for (i, time) in hits
        .into_iter()
        .map(|(i, p)| (i, t[p].1.min(duration)))
        .chain(std::iter::once((m.sentences.len(), duration)))
    {
        for (j, s) in m.sentences.iter_mut().enumerate().take(i).skip(last.0) {
            s.start_ms =
                last.1 + time.saturating_sub(last.1) * (j - last.0) as u64 / (i - last.0) as u64;
        }
        last = (i, time);
    }
    m.finish(duration);
    Ok(())
}

#[cfg(test)]
mod pipeline_tests;
