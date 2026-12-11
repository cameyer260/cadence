//! Stable wire types used by both Rust binaries.
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CHUNK: u64 = 10_000_000;
pub const DIRECT: u64 = 50_000_000;
/// Concrete narration providers. Uploads may also request [`AUTO_PROVIDER`].
pub const PROVIDERS: [&str; 3] = ["google-chirp3", "deepinfra-kokoro", "deepinfra-orpheus"];
/// Server-side routing: Google Chirp 3 HD within its monthly budget, otherwise the fallback.
pub const AUTO_PROVIDER: &str = "auto";
/// Providers allowed as the automatic fallback.
pub const FALLBACK_PROVIDERS: [&str; 2] = ["deepinfra-kokoro", "deepinfra-orpheus"];
/// Hard ceiling for GOOGLE_TTS_MONTHLY_LIMIT, in characters per calendar month.
pub const GOOGLE_TTS_MONTHLY_MAX: u64 = 950_000;
pub fn id() -> String {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).expect("system random");
    format!("{:032x}", u128::from_be_bytes(bytes))
}
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
pub fn epoch() -> i64 {
    chrono::Utc::now().timestamp()
}
pub fn canonical(date: &str) -> anyhow::Result<String> {
    Ok(chrono::DateTime::parse_from_rfc3339(date)?
        .to_utc()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub title: String,
    pub author: String,
    pub provider: String,
    pub voice: String,
    pub audio_id: Option<String>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Upload {
    pub filename: String,
    pub file_role: String,
    pub total_size_bytes: u64,
}
#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub book_id: String,
    pub format: String,
    pub audio_source: String,
    pub duration_ms: u64,
    pub chapters: Vec<Chapter>,
    pub sentences: Vec<Sentence>,
}
#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Chapter {
    pub index: usize,
    pub title: String,
    pub sentence_start: usize,
    pub sentence_end: usize,
    pub start_ms: u64,
    pub end_ms: u64,
}
#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Sentence {
    pub id: usize,
    pub chapter_index: usize,
    pub paragraph_index: usize,
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub anchor: Value,
}
impl Manifest {
    pub fn finish(&mut self, duration: u64) {
        self.duration_ms = duration;
        let mut end = duration;
        for s in self.sentences.iter_mut().rev() {
            s.end_ms = end;
            s.start_ms = s.start_ms.min(end);
            end = s.start_ms;
        }
        for c in &mut self.chapters {
            c.start_ms = self.sentences[c.sentence_start].start_ms;
            c.end_ms = self.sentences[c.sentence_end].end_ms;
        }
    }
}
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Event {
    pub event_id: String,
    pub book_id: String,
    pub kind: String,
    pub updated_at: String,
    pub client_seq: i64,
    pub device_name: String,
    pub chapter_index: usize,
    pub sentence_id: usize,
    pub audio_offset_ms: u64,
    #[serde(default)]
    pub last_mode: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub deleted_at: Option<String>,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Sync {
    pub since_seq: i64,
    pub events: Vec<Event>,
}

pub fn form(fields: &[(&str, &str)], files: &[(&str, &str, &[u8])]) -> (String, Vec<u8>) {
    let boundary = id();
    let mut body = Vec::new();
    for (k, v) in fields {
        body.extend(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                .bytes(),
        );
    }
    for (k, n, bytes) in files {
        let name = n.replace(['\r', '\n', '"', '\\'], "_");
        body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").bytes());
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend(format!("--{boundary}--\r\n").bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}
