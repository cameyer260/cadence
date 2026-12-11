use crate::App;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use cadence_core::*;
use futures::{StreamExt, TryStreamExt, stream};
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path, process::Command, time::Duration};

fn key(name: &str) -> Result<String> {
    std::env::var(name)
        .ok()
        .filter(|s| !s.is_empty())
        .with_context(|| format!("configure {name} and retry"))
}
fn speech(
    client: &Client,
    provider: &str,
    voice: &str,
    input: &str,
    secret: &str,
) -> RequestBuilder {
    if provider == "google-chirp3" {
        let voice = if voice.is_empty() {
            "en-US-Chirp3-HD-Aoede"
        } else {
            voice
        };
        client.post("https://texttospeech.googleapis.com/v1/text:synthesize").header("X-Goog-Api-Key",secret)
 .json(&json!({"input":{"text":input},"voice":{"languageCode":"en-US","name":voice},"audioConfig":{"audioEncoding":"LINEAR16","sampleRateHertz":24000}}))
    } else {
        let (model, default) = if provider == "deepinfra-kokoro" {
            ("hexgrad/Kokoro-82M", "af_heart")
        } else {
            ("canopylabs/orpheus-3b-0.1-ft", "tara")
        };
        let voice = if voice.is_empty() { default } else { voice };
        client
            .post("https://api.deepinfra.com/v1/openai/audio/speech")
            .bearer_auth(secret)
            .json(&json!({"model":model,"input":input,"voice":voice,"response_format":"wav"}))
    }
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
async fn send(request: RequestBuilder) -> Result<Vec<u8>> {
    for n in 0..4 {
        let result = request.try_clone().context("request body")?.send().await;
        match result {
            Ok(r) if r.status().is_success() => return Ok(r.bytes().await?.to_vec()),
            Ok(r) if n == 3 || !(r.status().is_server_error() || r.status().as_u16() == 429) => {
                bail!("provider returned HTTP {}", r.status())
            }
            Err(_) if n == 3 => bail!("provider unreachable"),
            _ => tokio::time::sleep(Duration::from_secs(2 << n)).await,
        }
    }
    unreachable!()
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
    if provider == "google-chirp3" {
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
fn combine(dir: &Path, m: &mut Manifest) -> Result<()> {
    let mut out = fs::File::create(dir.join("book.raw"))?;
    let mut size = 0;
    for s in &mut m.sentences {
        s.start_ms = size / 48;
        size += std::io::copy(
            &mut fs::File::open(dir.join(format!("{}.pcm", s.id)))?,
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
        "loudnorm=I=-16:TP=-1.5:LRA=11",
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
fn align(m: &mut Manifest, t: &[(String, u64)], duration: u64) -> Result<()> {
    let mut cursor = 0usize;
    let mut hits = vec![];
    for s in &m.sentences {
        let tokens = s
            .text
            .split_whitespace()
            .map(word)
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>();
        let n = tokens.len().min(10);
        if n == 0 {
            continue;
        }
        let mut best = None;
        for j in cursor.saturating_sub(8)..(cursor + 600).min(t.len().saturating_sub(n) + 1) {
            if j + n > t.len() || hits.last().is_some_and(|&(_, p)| p >= j) {
                continue;
            }
            if !tokens[..n.min(3)].contains(&t[j].0) && (n < 3 || tokens[1] != t[j + 1].0) {
                continue;
            }
            let errors = distance(&tokens[..n], &t[j..j + n]);
            if errors * 2 >= n {
                continue;
            }
            let score = errors * 15 + cursor.abs_diff(j).min(100) / 3;
            if best.is_none_or(|(old, _)| score < old) {
                best = Some((score, j))
            }
            if score == 0 {
                break;
            }
        }
        if let Some((_, pos)) = best {
            hits.push((s.id, pos));
            cursor = pos + tokens.len();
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

pub async fn build(app: &App, book: &Value, m: &mut Manifest) -> Result<()> {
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
                let body = send(whisper(client, &fs::read(path)?, &secret)).await?;
                words(&body, 0)?;
                crate::atomic(&cache, &body)?;
            }
            transcript.extend(words(&fs::read(cache)?, i * 900000)?);
        }
        app.stage(id, "Aligning", 86)?;
        align(m, &transcript, duration)?;
    } else {
        let provider = book["provider"].as_str().unwrap();
        let voice = book["voice"].as_str().unwrap_or("");
        let total = m.sentences.len();
        let mut count = 0;
        let jobs = stream::iter(
            m.sentences
                .iter()
                .map(|s| (s.id, s.text.clone()))
                .collect::<Vec<_>>(),
        )
        .map(|(i, text)| {
            let cache = dir.clone();
            async move {
                if !cache.join(format!("{i}.pcm")).exists() {
                    app.active(id)?;
                    let secret = key(if provider == "google-chirp3" {
                        "GOOGLE_CLOUD_TTS_KEY"
                    } else {
                        "DEEPINFRA_API_KEY"
                    })?;
                    let bytes = decode(
                        provider,
                        send(speech(client, provider, voice, &text, &secret)).await?,
                    )?;
                    tokio::task::spawn_blocking(move || pcm(&cache, i, &bytes)).await??;
                }
                Ok::<_, anyhow::Error>(())
            }
        })
        .buffer_unordered(4);
        tokio::pin!(jobs);
        while jobs.try_next().await?.is_some() {
            count += 1;
            if count % total.div_ceil(80) == 0 {
                app.stage(id, "Narrating", (10 + 75 * count / total) as i64)?;
            }
        }
        combine(&dir, m)?;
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
        for (i, p) in PROVIDERS.iter().enumerate() {
            let r = speech(&client, p, "", "Hello", "mock").build().unwrap();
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
