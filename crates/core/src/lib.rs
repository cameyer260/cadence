//! Stable wire types used by both Rust binaries.
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CHUNK: u64 = 10_000_000;
pub const DIRECT: u64 = 50_000_000;
pub const LOCAL_KOKORO_PROVIDER: &str = "kokoro";
pub const DEFAULT_VOICE: &str = "am_michael";
pub const AUDIO_SOURCE_KOKORO: &str = "tts:kokoro";
pub const AUDIO_SOURCE_HUMAN: &str = "human";
pub const UPLOAD_ROLES: [&str; 6] = ["book", "audio", "cover", "rendered", "manifest", "timeline"];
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
    /// Omitted by default. Preserve legacy selections for explicit rejection at intake.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub provider: String,
    pub voice: String,
    pub audio_id: Option<String>,
}
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct PublishRequest {
    pub client_job_id: String,
    pub book_upload_id: String,
    pub audio_upload_id: String,
    pub manifest_upload_id: String,
    pub timeline_upload_id: String,
    pub cover_upload_id: Option<String>,
    pub rendered_upload_id: Option<String>,
    pub title: String,
    pub author: String,
    pub audio_source: String,
    pub provider: String,
    pub voice: String,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_provider_preserves_legacy_requests() {
        let omitted: Options = serde_json::from_str("{}").unwrap();
        assert!(omitted.provider.is_empty());
        assert!(
            serde_json::to_value(omitted)
                .unwrap()
                .get("provider")
                .is_none()
        );
        let old: Options = serde_json::from_str(r#"{"provider":"legacy"}"#).unwrap();
        assert_eq!(old.provider, "legacy");
    }

    #[test]
    fn publish_requires_the_complete_set_of_primary_uploads() {
        let mut json = serde_json::json!({
            "client_job_id": "job", "book_upload_id": "book", "audio_upload_id": "audio",
            "manifest_upload_id": "manifest", "timeline_upload_id": "timeline",
            "title": "Book", "author": "Writer", "audio_source": AUDIO_SOURCE_KOKORO,
            "provider": LOCAL_KOKORO_PROVIDER, "voice": DEFAULT_VOICE
        });
        let request: PublishRequest = serde_json::from_value(json.clone()).unwrap();
        assert!(request.cover_upload_id.is_none() && request.rendered_upload_id.is_none());
        json.as_object_mut().unwrap().remove("timeline_upload_id");
        assert!(serde_json::from_value::<PublishRequest>(json).is_err());
    }
}
