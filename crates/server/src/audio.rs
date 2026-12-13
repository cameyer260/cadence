use crate::{
    App,
    tts::{self, GOOGLE, Route, Tts},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use cadence_core::*;
use futures::{StreamExt, stream};
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// A provider's final HTTP error status after any retries.
#[derive(Debug)]
pub struct Http(pub u16);
impl std::fmt::Display for Http {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "provider returned HTTP {}", self.0)
    }
}
impl std::error::Error for Http {}

fn key(name: &str) -> Result<String> {
    std::env::var(name)
        .ok()
        .filter(|s| !s.is_empty())
        .with_context(|| format!("configure {name} and retry"))
}
fn speech(
    client: &Client,
    t: &Tts,
    provider: &str,
    voice: &str,
    input: &str,
    secret: &str,
) -> RequestBuilder {
    if provider == GOOGLE {
        let voice = if voice.is_empty() {
            tts::DEFAULT_GOOGLE_VOICE
        } else {
            voice
        };
        client.post(&t.google_url).header("X-Goog-Api-Key",secret)
 .json(&json!({"input":{"text":input},"voice":{"languageCode":"en-US","name":voice},"audioConfig":{"audioEncoding":"LINEAR16","sampleRateHertz":24000}}))
    } else {
        let (model, default) = if provider == "deepinfra-kokoro" {
            ("hexgrad/Kokoro-82M", "af_heart")
        } else {
            ("canopylabs/orpheus-3b-0.1-ft", "tara")
        };
        let voice = if voice.is_empty() { default } else { voice };
        client
            .post(&t.deepinfra_url)
            .bearer_auth(secret)
            .json(&json!({"model":model,"input":input,"voice":voice,"response_format":"wav"}))
    }
    .timeout(t.timeout)
}
fn whisper(client: &Client, bytes: &[u8], secret: &str) -> RequestBuilder {
    let (mime, body) = form(
        &[
            ("model", "whisper-large-v3-turbo"),
            ("response_format", "verbose_json"),
            ("timestamp_granularities[]", "word"),
        ],
        &[("file", "part.mp3", bytes)],
    );
    client
        .post("https://api.groq.com/openai/v1/audio/transcriptions")
        .bearer_auth(secret)
        .header("content-type", mime)
        .body(body)
}
/// Up to four attempts. `before` runs ahead of every submission and can veto it.
async fn send(
    request: RequestBuilder,
    backoff: Duration,
    mut before: impl FnMut(u32) -> Result<()>,
) -> Result<Vec<u8>> {
    for n in 0..4 {
        before(n)?;
        let result = request.try_clone().context("request body")?.send().await;
        match result {
            Ok(r) if r.status().is_success() => return Ok(r.bytes().await?.to_vec()),
            Ok(r) if n == 3 || !(r.status().is_server_error() || r.status().as_u16() == 429) => {
                return Err(Http(r.status().as_u16()).into());
            }
            Err(_) if n == 3 => bail!("provider unreachable"),
            _ => tokio::time::sleep(backoff * (1 << n)).await,
        }
    }
    unreachable!()
}
/// One segment of speech. Every Google submission, retries included, is reserved
/// first, and only while the sentence is still before the fallback split.
#[allow(clippy::too_many_arguments)]
async fn synthesize(
    app: &App,
    id: &str,
    segment: usize,
    provider: &str,
    voice: &str,
    text: &str,
    stop: &AtomicBool,
    split: &Mutex<usize>,
) -> Result<Vec<u8>> {
    let t = &app.tts;
    let live = || {
        ensure!(
            !stop.load(Ordering::SeqCst),
            "narration stopped after an earlier failure"
        );
        Ok(())
    };
    if provider == GOOGLE {
        let voice = tts::google_voice(voice)?;
        let secret = t
            .google_key
            .as_deref()
            .context("configure GOOGLE_CLOUD_TTS_KEY and retry")?;
        let chars = tts::cost(text);
        let request = speech(&t.google_client, t, provider, voice, text, secret);
        let raw = send(request, t.backoff, |attempt| {
            live()?;
            // Hold the split while reserving so a switch cannot slip in between.
            let split = split.lock().unwrap_or_else(|e| e.into_inner());
            if segment >= *split {
                return Err(tts::refused("the fallback took over this sentence".into()));
            }
            let charge = tts::Charge {
                book: id,
                segment,
                attempt,
                chars,
            };
            tts::reserve(&app.db(), t.google_limit, chrono::Utc::now(), &charge)
        })
        .await?;
        decode(provider, raw)
    } else {
        let secret = t
            .deepinfra_key
            .as_deref()
            .context("configure DEEPINFRA_API_KEY and retry")?;
        let request = speech(&app.client, t, provider, voice, text, secret);
        send(request, t.backoff, |_| live()).await
    }
}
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
fn probe(file: &Path) -> Result<u64> {
    let r = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .output()?;
    let seconds = std::str::from_utf8(&r.stdout)?
        .trim()
        .parse::<f64>()
        .context("invalid companion audio")?;
    ensure!(seconds > 0. && seconds < 360000., "invalid duration");
    Ok((seconds * 1000.).round() as u64)
}
fn decode(provider: &str, raw: Vec<u8>) -> Result<Vec<u8>> {
    if provider == GOOGLE {
        let v: Value = serde_json::from_slice(&raw)?;
        Ok(STANDARD.decode(v["audioContent"].as_str().context("empty speech")?)?)
    } else {
        Ok(raw)
    }
}
fn pcm(dir: &Path, i: usize, bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.starts_with(b"RIFF"),
        "expected WAV from speech service"
    );
    let wav = dir.join(format!("{i}.wav"));
    fs::write(&wav, bytes)?;
    let tmp = dir.join(format!("{i}.part"));
    check(
        ff().arg("-i")
            .arg(&wav)
            .args(["-ac", "1", "-ar", "24000", "-f", "s16le"])
            .arg(&tmp),
    )?;
    ensure!(tmp.metadata()?.len() > 0, "empty audio");
    fs::rename(tmp, dir.join(format!("{i}.pcm")))?;
    fs::remove_file(wav)?;
    Ok(())
}
fn combine(dir: &Path, caches: &[std::path::PathBuf], m: &mut Manifest) -> Result<()> {
    let mut out = fs::File::create(dir.join("book.raw"))?;
    let mut size = 0;
    for (s, cache) in m.sentences.iter_mut().zip(caches) {
        s.start_ms = size / 48;
        size += std::io::copy(
            &mut fs::File::open(cache.join(format!("{}.pcm", s.id)))?,
            &mut out,
        )?;
    }
    m.finish(size / 48);
    Ok(())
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
fn words(json: &[u8], offset: u64) -> Result<Vec<(String, u64)>> {
    let v: Value = serde_json::from_slice(json)?;
    let mut out = vec![];
    for w in v["words"]
        .as_array()
        .context("missing Whisper word timestamps")?
    {
        let token = word(w["word"].as_str().context("missing word")?);
        let ms = (w["start"].as_f64().context("missing timestamp")? * 1000.).round() as u64;
        if !token.is_empty() {
            out.push((token, offset + ms))
        }
    }
    Ok(out)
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

/// Google refused this automatic sentence: budget, a moved split, or a quota
/// error after backoff. Anything else, such as HTTP 400, fails the job.
fn switchable(e: &anyhow::Error) -> bool {
    e.is::<tts::Refused>() || e.downcast_ref::<Http>().is_some_and(|h| h.0 == 429)
}
/// Synthesize every sentence missing from its narrator's cache. Each provider has
/// its own cache directory. Google voices sentences below the split and the
/// fallback the rest; the split only moves earlier, so voices never alternate.
/// After a failure no new request starts, but requests already sent finish and
/// keep their checkpoints.
async fn narrate(app: &App, id: &str, route: &Route, m: &mut Manifest, dir: &Path) -> Result<()> {
    let split = Mutex::new(route.google_until);
    let at = |i: usize| *split.lock().unwrap_or_else(|e| e.into_inner()) > i;
    let provider = |i: usize| if at(i) { GOOGLE } else { route.other.as_str() };
    let cached = |i: usize| dir.join(provider(i)).join(format!("{i}.pcm")).exists();
    for p in [GOOGLE, route.other.as_str()] {
        fs::create_dir_all(dir.join(p))?;
    }
    let total = m.sentences.len();
    let mut count = 0;
    // Each pass either finishes, fails, or moves the split earlier.
    for _ in 0..=total + 1 {
        let missing: Vec<_> = m
            .sentences
            .iter()
            .filter(|s| !cached(s.id))
            .map(|s| (s.id, s.text.clone()))
            .collect();
        if missing.is_empty() {
            let (_, source, _, _) = tts::describe(
                m,
                *split.lock().unwrap_or_else(|e| e.into_inner()),
                &route.other,
            );
            m.audio_source = source;
            let caches: Vec<_> = m
                .sentences
                .iter()
                .map(|s| dir.join(provider(s.id)))
                .collect();
            return combine(dir, &caches, m);
        }
        count = count.max(total - missing.len());
        let stop = AtomicBool::new(false);
        let (split, stop, book): (_, _, &Manifest) = (&split, &stop, m);
        let jobs = stream::iter(missing)
            .map(|(i, text)| async move {
                ensure!(!stop.load(Ordering::SeqCst), "narration stopped");
                app.active(id)?;
                let p = provider(i);
                let voice = if route.automatic {
                    ""
                } else {
                    route.voice.as_str()
                };
                match synthesize(app, id, i, p, voice, &text, stop, split).await {
                    Ok(bytes) => {
                        let cache = dir.join(p);
                        tokio::task::spawn_blocking(move || pcm(&cache, i, &bytes)).await??;
                        Ok(true)
                    }
                    Err(e) if route.automatic && p == GOOGLE && switchable(&e) => {
                        let mut s = split.lock().unwrap_or_else(|e| e.into_inner());
                        if i < *s {
                            let reason =
                                format!("Google TTS stopped at sentence {} after {e:#}", i + 1);
                            tts::record(app, id, book, i, &route.other, Some(&reason))?;
                            *s = i;
                        }
                        Ok(false)
                    }
                    Err(e) => Err(e),
                }
            })
            .buffer_unordered(4);
        tokio::pin!(jobs);
        let mut failure = None;
        while let Some(result) = jobs.next().await {
            let result = result.and_then(|done| {
                if done {
                    count += 1;
                    if count % total.div_ceil(80) == 0 {
                        app.stage(id, "Narrating", (10 + 75 * count.min(total) / total) as i64)?;
                    }
                }
                Ok(())
            });
            if let Err(e) = result {
                stop.store(true, Ordering::SeqCst);
                failure.get_or_insert(e);
            }
        }
        if let Some(e) = failure {
            return Err(e);
        }
    }
    bail!("narration did not settle")
}
pub async fn build(app: &App, m: &mut Manifest) -> Result<()> {
    let id = &m.book_id.clone();
    let root = app.dir(id);
    let dir = root.join("scratch");
    if !dir.exists() {
        fs::create_dir(&dir)?;
    }
    let human = root.join("companion").exists();
    let client = &app.client;
    if human {
        let input = root.join("companion");
        let duration = probe(&input)?;
        let total = duration.div_ceil(900000);
        let mut transcript = vec![];
        for i in 0..total {
            app.stage(id, "Transcribing", 10 + (i * 75 / total) as i64)?;
            let cache = dir.join(format!("{i}.json"));
            if !cache.exists() {
                let secret = key("GROQ_API_KEY")?;
                let path = dir.join("chunk.mp3");
                let mut cmd = ff();
                cmd.arg("-ss")
                    .arg((i * 900).to_string())
                    .arg("-i")
                    .arg(&input)
                    .args([
                        "-t", "900", "-vn", "-ac", "1", "-ar", "16000", "-b:a", "64k",
                    ])
                    .arg(&path);
                tokio::task::spawn_blocking(move || check(&mut cmd)).await??;
                let request = whisper(client, &fs::read(path)?, &secret);
                let body = send(request, app.tts.backoff, |_| Ok(())).await?;
                words(&body, 0)?;
                crate::atomic(&cache, &body)?;
            }
            transcript.extend(words(&fs::read(cache)?, i * 900000)?);
        }
        app.stage(id, "Aligning", 86)?;
        align(m, &transcript, duration)?;
    } else {
        let book = app.db().book(id)?;
        let route = tts::route(app, &book, m, &dir)?;
        narrate(app, id, &route, m, &dir).await?;
    }
    app.stage(&m.book_id, "Mastering", 92)?;
    let owned = std::mem::take(m);
    *m = tokio::task::spawn_blocking(move || {
        normalize(&dir, &owned, human)?;
        Ok::<_, anyhow::Error>(owned)
    })
    .await??;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_contracts_and_timing() {
        let client = Client::new();
        let wav = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=1",
                "-f",
                "wav",
                "pipe:1",
            ])
            .output()
            .unwrap()
            .stdout;
        let tmp = tempfile::tempdir().unwrap();
        let t = Tts::parse(|_| None).unwrap();
        for (i, p) in PROVIDERS.iter().enumerate() {
            let r = speech(&client, &t, p, "", "Hello", "mock").build().unwrap();
            assert_eq!(r.timeout(), Some(&t.timeout));
            assert!(r.url().as_str().starts_with("https://"));
            let v: Value = serde_json::from_slice(r.body().unwrap().as_bytes().unwrap()).unwrap();
            let body = if i == 0 {
                assert_eq!(v["audioConfig"]["audioEncoding"], "LINEAR16");
                json!({"audioContent":STANDARD.encode(&wav)})
                    .to_string()
                    .into_bytes()
            } else {
                assert_eq!(v["input"], "Hello");
                assert!(r.headers().contains_key("authorization"));
                wav.clone()
            };
            pcm(tmp.path(), i, &decode(p, body).unwrap()).unwrap();
            assert_eq!(
                tmp.path()
                    .join(format!("{i}.pcm"))
                    .metadata()
                    .unwrap()
                    .len(),
                48000
            );
        }
        let r = whisper(&client, b"test", "mock").build().unwrap();
        assert!(
            std::str::from_utf8(r.body().unwrap().as_bytes().unwrap())
                .unwrap()
                .contains("timestamp_granularities[]")
        );
        let data = json!({"words":(["intro","Now","is","a","time","for","sleep","Good","night"]).iter().enumerate().map(|(i,w)|json!({"word":w,"start":i})).collect::<Vec<_>>()});
        let mut m = Manifest::default();
        for (i, s) in ["Now is the time for sleep.", "Good night."]
            .iter()
            .enumerate()
        {
            m.sentences.push(Sentence {
                id: i,
                text: s.to_string(),
                ..Default::default()
            })
        }
        align(
            &mut m,
            &words(&serde_json::to_vec(&data).unwrap(), 500).unwrap(),
            9000,
        )
        .unwrap();
        assert_eq!(m.sentences[0].start_ms, 1500);
        assert_eq!(m.sentences[1].start_ms, 7500);
    }
}
#[cfg(test)]
mod pipeline_tests;
