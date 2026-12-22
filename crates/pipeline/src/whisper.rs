//! Local whisper.cpp full JSON and compact, chunk-relative checkpoints.
use crate::models::ModelConfig;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedWord {
    pub word: String,
    pub start_ms: u64,
}

pub trait Transcriber {
    fn transcribe_chunk(&self, wav_path: &Path) -> Result<Vec<TimedWord>>;
}

pub struct WhisperCli {
    bin: PathBuf,
    model: PathBuf,
    preset: &'static str,
    threads: usize,
}

impl WhisperCli {
    pub fn new(config: &ModelConfig) -> Result<Self> {
        let (model, preset) = config.whisper_files()?;
        Ok(Self {
            bin: config.whisper_bin.clone(),
            model,
            preset,
            threads: config.threads,
        })
    }
}

impl Transcriber for WhisperCli {
    fn transcribe_chunk(&self, wav_path: &Path) -> Result<Vec<TimedWord>> {
        let tmp = tempfile::tempdir()?;
        let prefix = tmp.path().join("transcript");
        let status = Command::new(&self.bin)
            .arg("-m")
            .arg(&self.model)
            .arg("-f")
            .arg(wav_path)
            .args(["-l", "en", "-ojf", "-nfa", "-dtw", self.preset, "-t"])
            .arg(self.threads.to_string())
            .arg("-of")
            .arg(&prefix)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("could not start whisper-cli")?;
        ensure!(
            status.success(),
            "whisper-cli failed ({status}) using DTW preset {}",
            self.preset
        );
        parse_words(
            &fs::read(prefix.with_extension("json")).context("missing whisper-cli JSON output")?,
        )
    }
}

fn timestamp(token: &Value) -> Result<u64> {
    match token["t_dtw"].as_i64() {
        Some(t) if t >= 0 => (t as u64).checked_mul(10).context("invalid DTW timestamp"),
        _ => token["offsets"]["from"]
            .as_u64()
            .context("missing Whisper token timestamp"),
    }
}

fn push(out: &mut Vec<TimedWord>, text: &str, start_ms: u64) {
    let word = text.trim_matches(|c: char| !c.is_alphanumeric());
    if !word.is_empty() {
        out.push(TimedWord {
            word: word.into(),
            start_ms: start_ms.max(out.last().map_or(0, |w| w.start_ms)),
        });
    }
}

pub fn parse_words(bytes: &[u8]) -> Result<Vec<TimedWord>> {
    let root: Value = serde_json::from_slice(bytes)?;
    let mut out = Vec::new();
    if let Some(words) = root["words"].as_array() {
        for word in words {
            let text = word["word"].as_str().context("missing Whisper word")?;
            let ms = match word["start_ms"].as_u64() {
                Some(ms) => ms,
                None => {
                    let seconds = word["start"]
                        .as_f64()
                        .context("missing Whisper word timestamp")?;
                    ensure!(seconds >= 0., "negative Whisper word timestamp");
                    (seconds * 1000.).round() as u64
                }
            };
            push(&mut out, text, ms);
        }
        return Ok(out);
    }

    let mut current = String::new();
    let mut start = 0;
    for segment in root["transcription"]
        .as_array()
        .context("missing Whisper transcription")?
    {
        for token in segment["tokens"]
            .as_array()
            .context("missing Whisper tokens")?
        {
            let text = token["text"]
                .as_str()
                .context("missing Whisper token text")?;
            if text.trim().starts_with("[_") && text.trim().ends_with(']') {
                continue;
            }
            for c in text.chars() {
                if c.is_whitespace() {
                    push(&mut out, &current, start);
                    current.clear();
                } else if !current.is_empty() || c.is_alphanumeric() {
                    if current.is_empty() {
                        start = timestamp(token)?;
                    }
                    current.push(c);
                }
            }
        }
    }
    push(&mut out, &current, start);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn full_json_reassembles_words_and_prefers_dtw() {
        let full = json!({"transcription":[{"tokens":[
            {"text":"[_BEG_]"}, {"text":"[_SOT_]"}, {"text":"[_PREV_]"},
            {"text":"[_SOLM_]"}, {"text":"[_NOT_]"}, {"text":"[_TT_0]"},
            {"text":" Hel", "t_dtw":0, "offsets":{"from":132}},
            {"text":"lo", "t_dtw":8}, {"text":","},
            {"text":" whis", "t_dtw":15, "offsets":{"from":857}},
            {"text":"per", "t_dtw":16}, {"text":"!"},
            {"text":"[_TT_471]"},
        ]},{"tokens":[
            {"text":" “", "t_dtw":2}, {"text":"We", "t_dtw":-1, "offsets":{"from":320}},
            {"text":"'re", "t_dtw":33}, {"text":" here", "t_dtw":31},
            {"text":".“"}, {"text":" — "}, {"text":"[_EOT_]"}
        ]}]});
        let words = parse_words(full.to_string().as_bytes()).unwrap();
        let pairs: Vec<_> = words
            .iter()
            .map(|w| (w.word.as_str(), w.start_ms))
            .collect();
        assert_eq!(
            pairs,
            [
                ("Hello", 0),
                ("whisper", 150),
                ("We're", 320),
                ("here", 320)
            ]
        );
    }

    #[test]
    fn checkpoints_accept_seconds_and_milliseconds() {
        let words = parse_words(
            br#"{"words":[{"word":" one.","start":1.25},{"word":"two","start_ms":2050}]}"#,
        )
        .unwrap();
        assert_eq!(
            words[0],
            TimedWord {
                word: "one".into(),
                start_ms: 1250
            }
        );
        assert_eq!(words[1].start_ms, 2050);
        let data = json!({"words":words});
        assert_eq!(parse_words(data.to_string().as_bytes()).unwrap(), words);
        assert!(parse_words(br#"{"words":[{"word":"no time"}]}"#).is_err());
        assert!(parse_words(br#"{"transcription":[{"tokens":[{"text":" missing"}]}]}"#).is_err());
    }
}
