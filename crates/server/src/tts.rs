//! Narration routing and the Google Text-to-Speech monthly billing guard.
//!
//! Every Google submission, including each retry, first reserves its cost in
//! SQLite inside an immediate transaction. Reservations are never released, so
//! errors, timeouts, restarts, cached retries and deleted books all stay counted.
use crate::{App, db::Db};
use anyhow::{Context, Result, ensure};
use cadence_core::*;
use chrono::{DateTime, TimeDelta, Utc};
use reqwest::Client;
use serde_json::{Value, json};
use std::{fmt, path::Path, time::Duration};

pub const GOOGLE: &str = "google-chirp3";
const GOOGLE_URL: &str = "https://texttospeech.googleapis.com/v1/text:synthesize";
const GROQ_URL: &str = "https://api.groq.com/openai/v1/audio/transcriptions";
const DEEPINFRA_URL: &str = "https://api.deepinfra.com/v1/openai/audio/speech";

/// Speech and transcription settings read once at startup. Deliberately not Debug: it holds keys.
#[derive(Clone)]
pub struct Tts {
    pub default_provider: String,
    pub fallback: String,
    pub google_limit: u64,
    pub google_key: Option<String>,
    pub deepinfra_key: Option<String>,
    pub groq_key: Option<String>,
    pub groq_url: String,
    pub google_url: String,
    pub deepinfra_url: String,
    /// Google only: no pooled connections and no retry policy, so the client
    /// never resends a request on its own and every submission is reserved.
    pub google_client: Client,
    pub timeout: Duration,
    pub backoff: Duration,
}
impl Tts {
    pub fn from_env() -> Result<Self> {
        Self::parse(|k| std::env::var(k).ok())
    }
    pub fn parse(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let var = |k: &str| {
            get(k)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let default_provider = var("TTS_DEFAULT_PROVIDER").unwrap_or_else(|| AUTO_PROVIDER.into());
        ensure!(
            default_provider == AUTO_PROVIDER || PROVIDERS.contains(&default_provider.as_str()),
            "TTS_DEFAULT_PROVIDER must be auto, google-chirp3, deepinfra-kokoro or deepinfra-orpheus"
        );
        let fallback = var("TTS_FALLBACK_PROVIDER").unwrap_or_else(|| FALLBACK_PROVIDERS[0].into());
        ensure!(
            FALLBACK_PROVIDERS.contains(&fallback.as_str()),
            "TTS_FALLBACK_PROVIDER must be deepinfra-kokoro or deepinfra-orpheus"
        );
        let google_limit = match var("GOOGLE_TTS_MONTHLY_LIMIT") {
            None => GOOGLE_TTS_MONTHLY_MAX,
            Some(v) => {
                let n = v.parse::<u64>().ok().with_context(|| {
                    format!("GOOGLE_TTS_MONTHLY_LIMIT must be a whole number from 0 to {GOOGLE_TTS_MONTHLY_MAX}")
                })?;
                if n > GOOGLE_TTS_MONTHLY_MAX {
                    eprintln!(
                        "GOOGLE_TTS_MONTHLY_LIMIT {n} is above the ceiling, using {GOOGLE_TTS_MONTHLY_MAX}"
                    );
                }
                n.min(GOOGLE_TTS_MONTHLY_MAX)
            }
        };
        Ok(Self {
            default_provider,
            fallback,
            google_limit,
            google_key: var("GOOGLE_CLOUD_TTS_KEY"),
            deepinfra_key: var("DEEPINFRA_API_KEY"),
            groq_key: var("GROQ_API_KEY"),
            groq_url: GROQ_URL.into(),
            google_url: GOOGLE_URL.into(),
            deepinfra_url: DEEPINFRA_URL.into(),
            google_client: Client::builder()
                .retry(reqwest::retry::never())
                .pool_max_idle_per_host(0)
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            timeout: Duration::from_secs(180),
            backoff: Duration::from_secs(2),
        })
    }
    pub fn summary(&self) -> String {
        format!(
            "narration default {}, fallback {}, Google key {}, Google limit {} characters per month",
            self.default_provider,
            self.fallback,
            if self.google_key.is_some() {
                "set"
            } else {
                "absent"
            },
            self.google_limit
        )
    }
}

/// A Google submission the monthly budget does not cover. No request was sent.
#[derive(Debug)]
pub struct Refused(String);
impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Refused {}
pub fn refused(msg: String) -> anyhow::Error {
    Refused(msg).into()
}

/// Conservative billable size: UTF-8 bytes, never fewer than Google's characters.
pub fn cost(text: &str) -> u64 {
    (text.len() as u64).max(1)
}

/// Calendar months a request made at `at` could be billed in. Cover a
/// Pacific-time month (UTC−8 or UTC−7) and UTC as well, plus an hour
/// either side for clock skew and requests still in flight. Near a boundary a
/// reservation counts against both months.
pub fn months(at: DateTime<Utc>) -> Vec<String> {
    let first = (at - TimeDelta::hours(9)).format("%Y-%m").to_string();
    let last = (at + TimeDelta::hours(1)).format("%Y-%m").to_string();
    if first == last {
        vec![first]
    } else {
        vec![first, last]
    }
}
fn used(db: &Db, month: &str) -> Result<u64> {
    db.one(
        "SELECT coalesce(sum(chars),0) FROM google_tts_usage WHERE month=?",
        &[month],
    )?
    .as_u64()
    .context("invalid Google TTS usage")
}
/// Highest reserved total among the months a request now could be billed in.
pub fn reserved(db: &Db, at: DateTime<Utc>) -> Result<u64> {
    months(at)
        .iter()
        .try_fold(0, |most, m| Ok(most.max(used(db, m)?)))
}
pub fn remaining(db: &Db, limit: u64, at: DateTime<Utc>) -> Result<u64> {
    Ok(limit
        .min(GOOGLE_TTS_MONTHLY_MAX)
        .saturating_sub(reserved(db, at)?))
}

pub struct Charge<'a> {
    pub book: &'a str,
    pub segment: usize,
    pub attempt: u32,
    pub chars: u64,
}
/// Durably record a Google submission before it is sent, or refuse it.
pub fn reserve(db: &Db, limit: u64, at: DateTime<Utc>, c: &Charge) -> Result<()> {
    let limit = limit.min(GOOGLE_TTS_MONTHLY_MAX);
    if limit == 0 {
        return Err(refused(
            "Google TTS is disabled by GOOGLE_TTS_MONTHLY_LIMIT=0".into(),
        ));
    }
    let months = months(at);
    let when = at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    db.tx(|| {
        for m in &months {
            let used = used(db, m)?;
            if used.saturating_add(c.chars) > limit {
                return Err(refused(format!(
                    "the Google TTS monthly limit was reached ({used} of {limit} characters reserved for {m})"
                )));
            }
        }
        for m in &months {
            db.run(
                "INSERT INTO google_tts_usage(month,chars,reserved_at,book_id,segment,attempt)
                 VALUES(?,cast(? as integer),?,?,cast(? as integer),cast(? as integer))",
                &[
                    m,
                    &c.chars.to_string(),
                    &when,
                    c.book,
                    &c.segment.to_string(),
                    &c.attempt.to_string(),
                ],
            )?;
        }
        Ok(())
    })
}

/// Characters still to synthesize: sentences without a checkpoint in `cache`.
pub fn needed(m: &Manifest, cache: &Path) -> u64 {
    m.sentences
        .iter()
        .filter(|s| !cache.join(format!("{}.pcm", s.id)).exists())
        .map(|s| cost(&s.text))
        .sum()
}

pub const DEFAULT_GOOGLE_VOICE: &str = "en-US-Chirp3-HD-Aoede";
/// Only US English Chirp 3 HD voices, so a custom name can never select another SKU.
pub fn google_voice(voice: &str) -> Result<&str> {
    if voice.is_empty() {
        return Ok(DEFAULT_GOOGLE_VOICE);
    }
    let name = voice.strip_prefix("en-US-Chirp3-HD-").unwrap_or("");
    let mut chars = name.chars();
    ensure!(
        (2..=24).contains(&name.len())
            && chars.next().is_some_and(|c| c.is_ascii_uppercase())
            && chars.all(|c| c.is_ascii_lowercase()),
        "Google voices must be an en-US-Chirp3-HD voice such as en-US-Chirp3-HD-Charon"
    );
    Ok(voice)
}

/// How a book is narrated. Sentences with an id below `google_until` use Google,
/// the rest use `other`. Explicit Google never ends; explicit DeepInfra starts at 0.
pub struct Route {
    pub google_until: usize,
    pub other: String,
    pub voice: String,
    pub automatic: bool,
}
/// Book metadata for a narration split: (provider, audio_source, fallback_provider,
/// fallback_from_sentence). `provider` is the narrator of the first sentence.
pub fn describe(m: &Manifest, split: usize, other: &str) -> (String, String, Value, Value) {
    let google = m.sentences.iter().any(|s| s.id < split);
    let rest = m.sentences.iter().any(|s| s.id >= split);
    match (google, rest) {
        (true, true) => (
            GOOGLE.into(),
            format!("tts:{GOOGLE}+{other}"),
            json!(other),
            json!(split),
        ),
        (false, true) => (
            other.into(),
            format!("tts:{other}"),
            Value::Null,
            Value::Null,
        ),
        _ => (
            GOOGLE.into(),
            format!("tts:{GOOGLE}"),
            Value::Null,
            Value::Null,
        ),
    }
}
/// Choose the narrators for a book. Explicit providers never change and explicit
/// Google never falls back. Automatic books spend the remaining Google allowance
/// on a prefix, then switch once to the fallback at the first sentence that does
/// not fit. The split is saved on the book, only ever moves earlier, and already
/// narrated Google sentences before it are reused, never bought again.
pub fn route(app: &App, book: &Value, m: &Manifest, scratch: &Path) -> Result<Route> {
    let id = book["id"].as_str().context("book id")?;
    let provider = book["provider"].as_str().context("book provider")?;
    let requested = book["requested_provider"].as_str().unwrap_or(provider);
    let voice = book["voice"].as_str().unwrap_or("").to_owned();
    let t = &app.tts;
    if requested != AUTO_PROVIDER {
        ensure!(PROVIDERS.contains(&provider), "unknown provider {provider}");
        if provider == GOOGLE {
            google_voice(&voice)?;
            ensure!(
                t.google_key.is_some(),
                "configure GOOGLE_CLOUD_TTS_KEY and retry"
            );
            ensure!(
                t.google_limit > 0,
                "Google TTS is disabled by GOOGLE_TTS_MONTHLY_LIMIT=0"
            );
            let need = needed(m, &scratch.join(GOOGLE));
            let left = remaining(&app.db(), t.google_limit, Utc::now())?;
            ensure!(
                need <= left,
                "Google TTS needs {need} characters for this book but only {left} remain this month. Retry after the monthly reset or upload with another provider."
            );
        }
        return Ok(Route {
            google_until: if provider == GOOGLE { usize::MAX } else { 0 },
            other: provider.into(),
            voice,
            automatic: false,
        });
    }
    // A custom voice belongs to one provider, so automatic routing never carries it across.
    ensure!(
        voice.is_empty(),
        "automatic narration uses default voices; choose a provider for a custom voice"
    );
    let whole_fallback = FALLBACK_PROVIDERS.contains(&provider);
    let cap = match book["fallback_from_sentence"].as_u64() {
        Some(k) => k as usize,
        None if whole_fallback => 0,
        None => usize::MAX,
    };
    // A saved fallback keeps its voice even if TTS_FALLBACK_PROVIDER changes.
    let other = book["fallback_provider"]
        .as_str()
        .or(whole_fallback.then_some(provider))
        .filter(|p| FALLBACK_PROVIDERS.contains(p))
        .unwrap_or(&t.fallback)
        .to_owned();
    let google_ok = t.google_key.is_some() && t.google_limit > 0;
    let left = if google_ok {
        remaining(&app.db(), t.google_limit, Utc::now())?
    } else {
        0
    };
    let cache = scratch.join(GOOGLE);
    let (mut split, mut why, mut spend) = (cap, None, 0u64);
    for s in m.sentences.iter().filter(|s| s.id < cap) {
        if cache.join(format!("{}.pcm", s.id)).exists() {
            continue;
        }
        spend += cost(&s.text);
        why = if t.google_key.is_none() {
            Some("GOOGLE_CLOUD_TTS_KEY is not configured".to_owned())
        } else if t.google_limit == 0 {
            Some("Google TTS is disabled by GOOGLE_TTS_MONTHLY_LIMIT=0".into())
        } else if spend > left {
            Some(format!(
                "the remaining {left} Google TTS characters do not cover sentence {}",
                s.id + 1
            ))
        } else {
            continue;
        };
        split = s.id;
        break;
    }
    let reason = why.or_else(|| book["provider_reason"].as_str().map(Into::into));
    let (p, source, fallback, from) = describe(m, split, &other);
    let reason = if fallback.is_null() && p == GOOGLE {
        None
    } else {
        reason
    };
    let unchanged = provider == p
        && book["audio_source"].as_str() == Some(&source)
        && book["fallback_from_sentence"] == from
        && book["fallback_provider"] == fallback
        && book["provider_reason"].as_str() == reason.as_deref();
    if !unchanged {
        record(app, id, m, split, &other, reason.as_deref())?;
    }
    Ok(Route {
        google_until: split,
        other,
        voice,
        automatic: true,
    })
}
/// Save the narrators actually used, the split point and why Google stopped.
/// This is written before any fallback request for the sentences it covers.
pub fn record(
    app: &App,
    id: &str,
    m: &Manifest,
    split: usize,
    other: &str,
    reason: Option<&str>,
) -> Result<()> {
    let (provider, source, fallback, from) = describe(m, split, other);
    let patch = json!({"provider":provider,"audio_source":source,"fallback_provider":fallback,
                       "fallback_from_sentence":from,"provider_reason":reason,"updated_at":now()});
    app.db().one(
        "UPDATE books SET data=json_patch(data,?) WHERE id=? AND deleted_at IS NULL RETURNING 1",
        &[&patch.to_string(), id],
    )?;
    if let Some(r) = reason {
        eprintln!("Book {id}: {source} because {r}");
    }
    app.notify();
    Ok(())
}
pub fn status(app: &App) -> Result<Value> {
    let t = &app.tts;
    let used = reserved(&app.db(), Utc::now())?;
    Ok(json!({
        "default_provider": t.default_provider,
        "fallback_provider": t.fallback,
        "google_enabled": t.google_key.is_some() && t.google_limit > 0,
        "google_limit_chars": t.google_limit,
        "google_reserved_chars": used,
        "google_remaining_chars": t.google_limit.saturating_sub(used),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }
    fn parse(pairs: &[(&str, &str)]) -> Result<Tts> {
        let map: HashMap<_, _> = pairs.iter().map(|&(k, v)| (k, v.to_owned())).collect();
        Tts::parse(|k| map.get(k).cloned())
    }
    #[test]
    fn settings() {
        let t = parse(&[]).unwrap();
        assert_eq!(
            (t.default_provider.as_str(), t.fallback.as_str()),
            ("auto", "deepinfra-kokoro")
        );
        assert_eq!(t.google_limit, 950_000);
        assert!(t.google_key.is_none() && t.deepinfra_key.is_none());
        let t = parse(&[
            ("TTS_DEFAULT_PROVIDER", "deepinfra-orpheus"),
            ("TTS_FALLBACK_PROVIDER", " deepinfra-orpheus "),
            ("GOOGLE_TTS_MONTHLY_LIMIT", "2000000"),
            ("GOOGLE_CLOUD_TTS_KEY", "fixture"),
        ])
        .unwrap();
        assert_eq!(t.fallback, "deepinfra-orpheus");
        assert_eq!(t.google_limit, 950_000);
        assert!(t.summary().contains("Google key set") && !t.summary().contains("fixture"));
        assert_eq!(
            parse(&[("GOOGLE_TTS_MONTHLY_LIMIT", "0")])
                .unwrap()
                .google_limit,
            0
        );
        assert_eq!(
            parse(&[("GOOGLE_TTS_MONTHLY_LIMIT", "")])
                .unwrap()
                .google_limit,
            950_000
        );
        for bad in [
            ("GOOGLE_TTS_MONTHLY_LIMIT", "-1"),
            ("GOOGLE_TTS_MONTHLY_LIMIT", "950,000"),
            ("GOOGLE_TTS_MONTHLY_LIMIT", "1e6"),
            ("TTS_FALLBACK_PROVIDER", "google-chirp3"),
            ("TTS_FALLBACK_PROVIDER", "auto"),
            ("TTS_DEFAULT_PROVIDER", "google"),
        ] {
            assert!(parse(&[bad]).is_err(), "{bad:?}");
        }
    }
    #[test]
    fn billing_months_cover_pacific_and_utc_boundaries() {
        assert_eq!(months(at("2026-12-15T12:00:00Z")), ["2026-12"]);
        assert_eq!(months(at("2026-12-31T22:59:59Z")), ["2026-12"]);
        assert_eq!(months(at("2026-12-31T23:00:00Z")), ["2026-12", "2027-01"]);
        // Midnight on 1 January in Los Angeles is 08:00 UTC. Add an hour of margin.
        assert_eq!(months(at("2027-01-01T08:59:59Z")), ["2026-12", "2027-01"]);
        assert_eq!(months(at("2027-01-01T09:00:00Z")), ["2027-01"]);
        assert_eq!(months(at("2027-02-28T23:30:00Z")), ["2027-02", "2027-03"]);
        assert_eq!(cost("naïve"), 6);
        assert_eq!(cost(""), 1);
    }
    #[test]
    fn google_voices_and_split_metadata() {
        assert_eq!(google_voice("").unwrap(), "en-US-Chirp3-HD-Aoede");
        assert_eq!(
            google_voice("en-US-Chirp3-HD-Charon").unwrap(),
            "en-US-Chirp3-HD-Charon"
        );
        for bad in [
            "en-US-Studio-O",
            "en-US-Chirp3-HD-",
            "en-US-Chirp3-HD-charon",
            "en-US-Chirp3-HD-Charon2",
            "en-AU-Chirp3-HD-Charon",
            " en-US-Chirp3-HD-Charon",
        ] {
            assert!(google_voice(bad).is_err(), "{bad}");
        }
        let mut m = Manifest::default();
        for id in 0..3 {
            m.sentences.push(Sentence {
                id,
                ..Default::default()
            });
        }
        let k = "deepinfra-kokoro";
        let d = |split| describe(&m, split, k);
        assert_eq!(
            d(usize::MAX),
            (
                GOOGLE.into(),
                "tts:google-chirp3".into(),
                Value::Null,
                Value::Null
            )
        );
        assert_eq!(d(3).1, "tts:google-chirp3");
        assert_eq!(
            d(1),
            (
                GOOGLE.into(),
                "tts:google-chirp3+deepinfra-kokoro".into(),
                json!(k),
                json!(1)
            )
        );
        assert_eq!(
            d(0),
            (
                k.into(),
                "tts:deepinfra-kokoro".into(),
                Value::Null,
                Value::Null
            )
        );
    }
    fn open(dir: &Path) -> Db {
        Db::open(&dir.join("cadence.db")).unwrap()
    }
    fn charge(chars: u64) -> Charge<'static> {
        Charge {
            book: "fixture",
            segment: 0,
            attempt: 0,
            chars,
        }
    }
    fn is_refused(r: Result<()>) -> bool {
        r.is_err_and(|e| e.is::<Refused>())
    }
    #[test]
    fn reservations_enforce_limits_and_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(dir.path());
        let mid = at("2026-12-15T12:00:00Z");
        assert!(is_refused(reserve(&db, 0, mid, &charge(1))));
        reserve(&db, 1000, mid, &charge(600)).unwrap();
        assert!(is_refused(reserve(&db, 1000, mid, &charge(401))));
        reserve(&db, 1000, mid, &charge(400)).unwrap();
        assert!(is_refused(reserve(&db, 1000, mid, &charge(1))));
        // A configured limit above the ceiling is still capped.
        reserve(&db, 5_000_000, mid, &charge(949_000)).unwrap();
        assert!(is_refused(reserve(&db, 5_000_000, mid, &charge(1))));
        assert_eq!(remaining(&db, 5_000_000, mid).unwrap(), 0);
        drop(db);
        let db = open(dir.path());
        assert_eq!(reserved(&db, mid).unwrap(), 950_000);
        assert!(is_refused(reserve(&db, 950_000, mid, &charge(1))));
        // The next billing month starts empty.
        reserve(&db, 1000, at("2027-01-15T00:00:00Z"), &charge(1000)).unwrap();
    }
    #[test]
    fn boundary_reservations_count_in_both_months() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(dir.path());
        reserve(&db, 1500, at("2026-12-31T23:30:00Z"), &charge(1000)).unwrap();
        assert!(is_refused(reserve(
            &db,
            1500,
            at("2026-12-10T00:00:00Z"),
            &charge(600)
        )));
        assert!(is_refused(reserve(
            &db,
            1500,
            at("2027-01-20T00:00:00Z"),
            &charge(600)
        )));
        reserve(&db, 1500, at("2027-01-20T00:00:00Z"), &charge(500)).unwrap();
        // Early on the 1st the old Pacific month may still be open, so both must have room.
        let early = at("2027-02-01T03:00:00Z");
        assert_eq!(months(early), ["2027-01", "2027-02"]);
        assert!(is_refused(reserve(&db, 1500, early, &charge(1))));
        reserve(&db, 1500, at("2027-02-01T09:00:00Z"), &charge(1500)).unwrap();
    }
    #[test]
    fn concurrent_reservations_across_connections_never_exceed_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let dbs: Vec<_> = (0..2)
            .map(|_| std::sync::Mutex::new(open(dir.path())))
            .collect();
        let mid = at("2026-12-15T12:00:00Z");
        let granted = std::sync::atomic::AtomicU64::new(0);
        std::thread::scope(|s| {
            for t in 0..8 {
                let (dbs, granted) = (&dbs, &granted);
                s.spawn(move || {
                    for _ in 0..20 {
                        let db = dbs[t % 2].lock().unwrap();
                        if reserve(&db, 50_000, mid, &charge(1000)).is_ok() {
                            granted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                });
            }
        });
        assert_eq!(granted.into_inner(), 50);
        assert_eq!(reserved(&dbs[0].lock().unwrap(), mid).unwrap(), 50_000);
    }
}
