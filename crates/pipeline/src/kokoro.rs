//! Local English grapheme-to-phoneme conversion and Kokoro-82M CPU inference.
use crate::models::{ModelConfig, voice_name};
use anyhow::{Context, Result, ensure};
use loqui_g2p::{Dialect, G2p, OovFallback};
use once_cell::sync::OnceCell;
use ort::{environment::Environment, ep, session::Session, value::Tensor};
use serde::Deserialize;
use std::{collections::HashMap, fs, sync::Mutex};

const MAX_PHONEMES: usize = 510;
const STYLE_WIDTH: usize = 256;
pub const SAMPLE_RATE: usize = 24_000;

pub trait Synthesizer {
    /// Signed 16-bit little-endian, 24 kHz mono.
    fn synthesize_pcm(&self, text: &str, voice: &str) -> Result<Vec<u8>>;
}

#[derive(Deserialize)]
struct Tokenizer {
    model: Vocabulary,
}
#[derive(Deserialize)]
struct Vocabulary {
    vocab: HashMap<char, i64>,
}

struct Inference {
    session: Session,
    voice: String,
    styles: Vec<f32>,
}

pub struct KokoroEngine {
    config: ModelConfig,
    g2p: G2p,
    vocab: HashMap<char, i64>,
    inference: Mutex<Inference>,
}

impl KokoroEngine {
    pub fn new(config: &ModelConfig) -> Result<Self> {
        let (model, tokenizer) = config.kokoro_files()?;
        let tokenizer: Tokenizer = serde_json::from_reader(fs::File::open(tokenizer)?)?;
        // ONNX Runtime permits only one environment for the life of the process.
        // Each job can still choose its own model and session thread count.
        static ENV: OnceCell<Environment> = OnceCell::new();
        let env = ENV.get_or_try_init(|| ort::init().with_telemetry(false).build())?;
        let session = Session::builder(env)?
            .with_execution_providers([ep::CPU::default().build()])
            .map_err(ort::Error::<()>::from)?
            .with_intra_threads(config.threads)
            .map_err(ort::Error::<()>::from)?
            .commit_from_file(model)?;
        Ok(Self {
            config: config.clone(),
            g2p: G2p::new(Dialect::American, OovFallback::Neural)?,
            vocab: tokenizer.model.vocab,
            inference: Mutex::new(Inference {
                session,
                voice: String::new(),
                styles: vec![],
            }),
        })
    }
}

// Split the phoneme stream after G2P so number expansion and pronunciation context
// are preserved. Only a word longer than a whole context needs a hard cut.
fn chunk_len(phonemes: &[char]) -> usize {
    if phonemes.len() <= MAX_PHONEMES {
        return phonemes.len();
    }
    let window = &phonemes[..MAX_PHONEMES];
    window
        .iter()
        .rposition(|c| ".,;:!?—…".contains(*c))
        .or_else(|| window.iter().rposition(|c| c.is_whitespace()))
        .map_or(MAX_PHONEMES, |i| i + 1)
}

fn load_styles(bytes: &[u8]) -> Result<Vec<f32>> {
    ensure!(
        !bytes.is_empty() && bytes.len().is_multiple_of(STYLE_WIDTH * 4),
        "invalid Kokoro style matrix"
    );
    let data: Vec<_> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&v| f32::from_le_bytes(v))
        .collect();
    ensure!(
        data.iter().all(|x| x.is_finite()),
        "non-finite Kokoro style"
    );
    Ok(data)
}

impl Inference {
    fn append(&mut self, ids: &[i64], pcm: &mut Vec<u8>) -> Result<()> {
        let rows = self.styles.len() / STYLE_WIDTH;
        let offset = ids.len().min(rows - 1) * STYLE_WIDTH;
        let style = self.styles[offset..offset + STYLE_WIDTH].to_vec();
        let mut input = Vec::with_capacity(ids.len() + 2);
        input.push(0);
        input.extend_from_slice(ids);
        input.push(0);
        let outputs = self.session.run(ort::inputs! {
            "input_ids" => Tensor::from_array(([1, input.len()], input))?,
            "style" => Tensor::from_array(([1, STYLE_WIDTH], style))?,
            "speed" => Tensor::from_array(([1], vec![1.0_f32]))?,
        })?;
        let (_, samples) = outputs[0].try_extract_tensor::<f32>()?;
        pcm.reserve(samples.len() * 2);
        for sample in samples {
            let value = (sample.clamp(-1., 1.) * 32767.) as i16;
            pcm.extend_from_slice(&value.to_le_bytes());
        }
        Ok(())
    }
}

impl Synthesizer for KokoroEngine {
    fn synthesize_pcm(&self, text: &str, voice: &str) -> Result<Vec<u8>> {
        let voice = voice_name(voice)?;
        let silence = || vec![0; SAMPLE_RATE / 10 * 2];
        if !text.chars().any(char::is_alphanumeric) {
            return Ok(silence());
        }
        let phonemes: Vec<_> = self
            .g2p
            .phonemize(text)
            .chars()
            .filter(|c| self.vocab.contains_key(c))
            .collect();
        let mut state = self
            .inference
            .lock()
            .ok()
            .context("Kokoro session interrupted")?;
        if state.voice != voice {
            state.styles = load_styles(&fs::read(self.config.voice_file(voice)?)?)?;
            state.voice = voice.into();
        }
        let mut pcm = vec![];
        let mut rest = phonemes.as_slice();
        while !rest.is_empty() {
            let (part, tail) = rest.split_at(chunk_len(rest));
            rest = tail;
            if !part.iter().any(|c| c.is_alphabetic()) {
                continue;
            }
            let ids: Vec<_> = part.iter().map(|c| self.vocab[c]).collect();
            state.append(&ids, &mut pcm)?;
        }
        Ok(if pcm.is_empty() { silence() } else { pcm })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Transcriber, WhisperCli};
    use cadence_core::DEFAULT_VOICE;
    use std::process::Command;

    #[test]
    fn chunks_use_clause_then_word_then_hard_limit() {
        for (input, expected) in [
            (format!("{}, {}", "a".repeat(300), "x ".repeat(200)), 301),
            (format!("{} {}", "ɑ".repeat(450), "b".repeat(100)), 451),
            ("æ".repeat(520), 510),
            ("a".repeat(510), 510),
        ] {
            assert_eq!(chunk_len(&input.chars().collect::<Vec<_>>()), expected);
        }
        assert!(load_styles(&[]).is_err());
        assert!(load_styles(&[0; 1025]).is_err());
        assert_eq!(load_styles(&[0; 2048]).unwrap().len(), 512);
    }

    #[test]
    #[ignore = "requires local Kokoro, Whisper and whisper-cli"]
    fn offline_round_trip() -> Result<()> {
        let config = ModelConfig::from_env()?;
        let synth = KokoroEngine::new(&config)?;
        let whisper = WhisperCli::new(&config)?;
        let mut pcm = vec![];
        for text in [
            "The sun rose over the quiet river.",
            "A little boat sailed under the bridge.",
        ] {
            let clip = synth.synthesize_pcm(text, DEFAULT_VOICE)?;
            ensure!(
                clip.len() > SAMPLE_RATE && clip.len() % 2 == 0 && clip.iter().any(|&b| b != 0),
                "invalid PCM"
            );
            eprintln!("{text} {} bytes at {SAMPLE_RATE} Hz", clip.len());
            pcm.extend(clip);
        }
        assert_eq!(synth.synthesize_pcm("…?!", "")?, vec![0; 4800]);
        let tmp = tempfile::tempdir()?;
        let raw = tmp.path().join("speech.pcm");
        let wav = tmp.path().join("speech.wav");
        fs::write(&raw, pcm)?;
        ensure!(
            Command::new("ffmpeg")
                .args([
                    "-v", "error", "-f", "s16le", "-ar", "24000", "-ac", "1", "-i"
                ])
                .arg(raw)
                .args(["-ar", "16000"])
                .arg(&wav)
                .status()?
                .success(),
            "WAV conversion failed"
        );
        let words = whisper.transcribe_chunk(&wav)?;
        eprintln!("{words:?}");
        let text = words
            .iter()
            .map(|w| w.word.to_lowercase())
            .collect::<Vec<_>>()
            .join(" ");
        for keyword in ["sun", "river", "boat", "bridge"] {
            assert!(text.contains(keyword), "{text}");
        }
        assert!(words.windows(2).all(|w| w[0].start_ms <= w[1].start_ms));
        assert!(words.last().unwrap().start_ms > 1000);
        Ok(())
    }
}
