use super::*;
use crate::{
    api::{ConfigError, config_path, load_config, save_config, valid_id, validate_voice},
    local::{
        RetryOutcome, StageInput, WorkerOptions, job_dir, list_local_jobs, load_job,
        prepare_local_retry, run_worker, stage_pc_job, state_dir_from,
    },
};
use cadence_core::{
    AUDIO_SOURCE_KOKORO, DEFAULT_VOICE, LOCAL_KOKORO_PROVIDER, PublishRequest, Upload,
};
use cadence_pipeline::ModelConfig;
use clap::Parser;
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    fs,
    net::SocketAddr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

fn make_config(url: &str) -> Config {
    Config {
        url: url.to_owned(),
        client_id: "mock".into(),
        client_secret: "test".into(),
    }
}

#[test]
fn cli_requires_where_and_rejects_cloud_provider_and_voice_with_audio() {
    // Missing --where must fail.
    let err = Args::try_parse_from(["cadence", "push", "book.epub"]).unwrap_err();
    let rendered = err.to_string();
    assert!(rendered.contains("--where"), "unexpected error: {rendered}");

    // Legacy --provider flag must be rejected.
    let err = Args::try_parse_from([
        "cadence",
        "push",
        "--where",
        "server",
        "book.epub",
        "--provider",
        "deepinfra-kokoro",
    ])
    .unwrap_err();
    assert!(
        err.to_string().contains("--provider"),
        "unexpected error: {err}"
    );

    // Valid --where pc and --where server parse cleanly.
    let pc = Args::try_parse_from([
        "cadence",
        "push",
        "--where",
        "pc",
        "book.epub",
        "--foreground",
        "--watch",
    ])
    .unwrap();
    assert!(matches!(
        pc.command,
        Action::Push {
            where_: Where::Pc,
            foreground: true,
            watch: true,
            ..
        }
    ));

    let srv = Args::try_parse_from([
        "cadence",
        "push",
        "--where",
        "server",
        "book.epub",
        "--audio",
        "book.m4b",
    ])
    .unwrap();
    assert!(matches!(
        srv.command,
        Action::Push {
            where_: Where::Server,
            audio: Some(_),
            ..
        }
    ));

    // Models subcommands parse cleanly.
    let st = Args::try_parse_from(["cadence", "models", "status", "--json"]).unwrap();
    assert!(matches!(
        st.command,
        Action::Models {
            action: ModelsAction::Status { json: true }
        }
    ));
    let inst = Args::try_parse_from([
        "cadence",
        "models",
        "install",
        "--kokoro",
        "fp32",
        "--whisper",
        "turbo",
    ])
    .unwrap();
    assert!(matches!(
        inst.command,
        Action::Models {
            action: ModelsAction::Install {
                kokoro: Some(models::KokoroVariant::Fp32),
                whisper: Some(models::WhisperVariant::Turbo),
            }
        }
    ));
    assert!(Args::try_parse_from(["cadence", "models", "verify"]).is_ok());

    // Voice validation rules.
    assert!(validate_voice("am_michael", true).is_err());
    assert_eq!(validate_voice("", true).unwrap(), "");
    assert_eq!(validate_voice("", false).unwrap(), "");
    assert_eq!(validate_voice("am_michael", false).unwrap(), "am_michael");
    assert_eq!(validate_voice("bf_emma-2", false).unwrap(), "bf_emma-2");
    for bad in ["../escape", "UPPER", "has space", "a/b", &"a".repeat(65)] {
        assert!(
            validate_voice(bad, false).is_err(),
            "expected err for {bad}"
        );
    }
}

#[test]
fn token_only_sent_over_https_and_config_permissions_enforced() {
    for bad in [
        "http://example.org",
        "https://example.org/extra",
        "https://example.org/?parameter=yes",
        "https://user:pass@example.org",
    ] {
        assert!(make_config(bad).client().is_err(), "expected err for {bad}");
    }
    assert!(
        Config {
            url: "https://example.org".into(),
            client_id: String::new(),
            client_secret: "secret".into(),
        }
        .client()
        .is_err()
    );

    let local = make_config("http://127.0.0.1:3100");
    let production = make_config("https://example.org");
    for (cfg, secret) in [(local, false), (production, true)] {
        let (_, headers) = cfg.settings().unwrap();
        let client = cfg.client().unwrap();
        let r = client.client.get(client.url("books")).build().unwrap();
        assert_eq!(headers.contains_key("cf-access-client-secret"), secret);
        assert_eq!(headers.contains_key("cf-access-client-id"), secret);
        assert_eq!(r.url().path(), "/api/v1/books");
        assert_eq!(headers["x-device-name"], "cli");
    }

    let tmp = tempfile::tempdir().unwrap();
    let cfg_path = tmp.path().join("config.toml");
    assert!(matches!(load_config(&cfg_path), Err(ConfigError::Missing)));
    save_config(&cfg_path, &make_config("http://127.0.0.1:3100")).unwrap();
    assert_eq!(
        fs::metadata(&cfg_path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(load_config(&cfg_path).is_ok());

    fs::set_permissions(&cfg_path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        load_config(&cfg_path),
        Err(ConfigError::Permissions)
    ));
}

#[test]
fn id_validation_and_state_dir_precedence() {
    assert!(valid_id(&cadence_core::id()).is_ok());
    for bad in ["../books", "", "short", &"g".repeat(32), &"a".repeat(31)] {
        assert!(valid_id(bad).is_err(), "expected err for {bad}");
    }

    let lookup = |pairs: &[(&str, &str)]| {
        state_dir_from(|k| {
            pairs
                .iter()
                .find(|(key, _)| *key == k)
                .map(|(_, val)| OsString::from(val))
        })
    };
    assert_eq!(
        lookup(&[
            ("CADENCE_STATE_DIR", "/custom/state"),
            ("XDG_STATE_HOME", "/xdg"),
            ("HOME", "/home/u"),
        ])
        .unwrap(),
        PathBuf::from("/custom/state")
    );
    assert_eq!(
        lookup(&[
            ("CADENCE_STATE_DIR", ""),
            ("XDG_STATE_HOME", "/xdg"),
            ("HOME", "/home/u"),
        ])
        .unwrap(),
        PathBuf::from("/xdg/cadence")
    );
    assert_eq!(
        lookup(&[("XDG_STATE_HOME", ""), ("HOME", "/home/u")]).unwrap(),
        PathBuf::from("/home/u/.local/state/cadence")
    );
    assert!(lookup(&[]).is_err());
    let _ = config_path();
}

// --- In-process mock HTTP/1.1 Cadence server for resilient publication tests ---

#[derive(Debug)]
struct MockUploadSession {
    upload: Upload,
    chunks: BTreeMap<u64, Vec<u8>>,
}

#[derive(Debug, Clone)]
struct PublishedBook {
    book_id: String,
    request: PublishRequest,
    files: BTreeMap<String, Vec<u8>>,
}

struct MockState {
    chunk_size_bytes: u64,
    sessions: HashMap<String, MockUploadSession>,
    published_by_job: HashMap<String, PublishedBook>,
    chunk_puts: Vec<(String, u64)>,
    publish_attempts: usize,
    reject_auth_401: AtomicBool,
    fail_audio_chunk1_500_once: AtomicBool,
    fail_audio_chunk1_404_once: AtomicBool,
    fail_publish_404_once: AtomicBool,
    drop_publish_reply_once: AtomicBool,
    next_session_seq: AtomicUsize,
}

impl MockState {
    fn new(chunk_size_bytes: u64) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            chunk_size_bytes,
            sessions: HashMap::new(),
            published_by_job: HashMap::new(),
            chunk_puts: Vec::new(),
            publish_attempts: 0,
            reject_auth_401: AtomicBool::new(false),
            fail_audio_chunk1_500_once: AtomicBool::new(false),
            fail_audio_chunk1_404_once: AtomicBool::new(false),
            fail_publish_404_once: AtomicBool::new(false),
            drop_publish_reply_once: AtomicBool::new(false),
            next_session_seq: AtomicUsize::new(1),
        }))
    }
}

struct MockServer {
    addr: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
    handle: tokio::task::JoinHandle<()>,
}

impl MockServer {
    async fn start(bind_addr: SocketAddr, state: Arc<Mutex<MockState>>) -> Result<Self> {
        let listener = TcpListener::bind(bind_addr).await?;
        let addr = listener.local_addr()?;
        let (tx, mut rx) = oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break };
                        let st = Arc::clone(&state);
                        tokio::spawn(async move {
                            let _ = handle_connection(stream, st).await;
                        });
                    }
                }
            }
        });
        Ok(Self {
            addr,
            shutdown: Some(tx),
            handle,
        })
    }

    async fn stop(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        let _ = self.handle.await;
    }
}

async fn read_http_request(
    stream: &mut TcpStream,
) -> io::Result<Option<(String, String, HashMap<String, String>, Vec<u8>)>> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..header_end - 4]);
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_len);
    Ok(Some((method, path, headers, body)))
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    body: &[u8],
) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

async fn handle_connection(mut stream: TcpStream, state: Arc<Mutex<MockState>>) -> Result<()> {
    let Some((method, path, headers, body)) = read_http_request(&mut stream).await? else {
        return Ok(());
    };
    assert_eq!(
        headers.get("x-device-name").map(String::as_str),
        Some("cli"),
        "expected X-Device-Name: cli on {method} {path}"
    );
    assert!(
        !headers.contains_key("cf-access-client-secret"),
        "must not send Access secret over loopback HTTP"
    );

    enum ActionReply {
        Respond(u16, &'static str, Vec<u8>),
        DropConnection,
    }

    let reply = {
        let mut st = state.lock().unwrap();
        if st.reject_auth_401.load(Ordering::SeqCst) {
            ActionReply::Respond(
                401,
                "Unauthorized",
                serde_json::to_vec(&json!({"error": "expired Access token"}))?,
            )
        } else if method == "POST" && path == "/api/v1/uploads" {
            let u: Upload = serde_json::from_slice(&body)?;
            let seq = st.next_session_seq.fetch_add(1, Ordering::SeqCst);
            let upload_id = format!("u{:031x}", seq);
            let chunk_size = st.chunk_size_bytes;
            st.sessions.insert(
                upload_id.clone(),
                MockUploadSession {
                    upload: u,
                    chunks: BTreeMap::new(),
                },
            );
            ActionReply::Respond(
                200,
                "OK",
                serde_json::to_vec(&json!({
                    "upload_id": upload_id,
                    "chunk_size_bytes": chunk_size
                }))?,
            )
        } else if method == "PUT" && path.starts_with("/api/v1/uploads/") {
            let rest = path.strip_prefix("/api/v1/uploads/").unwrap();
            let (upload_id, chunk_str) = rest.split_once("/chunks/").unwrap();
            let chunk_idx: u64 = chunk_str.parse()?;
            let role_for_session = st
                .sessions
                .get(upload_id)
                .map(|s| s.upload.file_role.clone());
            if let Some(role) = role_for_session {
                if role == "audio"
                    && chunk_idx == 1
                    && st.fail_audio_chunk1_500_once.swap(false, Ordering::SeqCst)
                {
                    ActionReply::Respond(
                        500,
                        "Internal Server Error",
                        serde_json::to_vec(&json!({"error": "temporary storage glitch"}))?,
                    )
                } else if role == "audio"
                    && chunk_idx == 1
                    && st.fail_audio_chunk1_404_once.swap(false, Ordering::SeqCst)
                {
                    st.sessions.clear();
                    ActionReply::Respond(
                        404,
                        "Not Found",
                        serde_json::to_vec(&json!({"error": "upload session expired mid-chunk"}))?,
                    )
                } else {
                    st.chunk_puts.push((role, chunk_idx));
                    st.sessions
                        .get_mut(upload_id)
                        .unwrap()
                        .chunks
                        .insert(chunk_idx, body);
                    ActionReply::Respond(204, "No Content", Vec::new())
                }
            } else {
                ActionReply::Respond(
                    404,
                    "Not Found",
                    serde_json::to_vec(&json!({"error": "upload session expired"}))?,
                )
            }
        } else if method == "POST" && path == "/api/v1/books/publish" {
            st.publish_attempts += 1;
            let req: PublishRequest = serde_json::from_slice(&body)?;
            if st.fail_publish_404_once.swap(false, Ordering::SeqCst) {
                st.sessions.clear();
                ActionReply::Respond(
                    404,
                    "Not Found",
                    serde_json::to_vec(&json!({"error": "upload session expired"}))?,
                )
            } else if let Some(existing) = st.published_by_job.get(&req.client_job_id) {
                let id = existing.book_id.clone();
                ActionReply::Respond(200, "OK", serde_json::to_vec(&json!({"book_id": id}))?)
            } else {
                let mut role_ids: Vec<(&str, String)> = vec![
                    ("book", req.book_upload_id.clone()),
                    ("audio", req.audio_upload_id.clone()),
                    ("manifest", req.manifest_upload_id.clone()),
                    ("timeline", req.timeline_upload_id.clone()),
                ];
                if let Some(c) = &req.cover_upload_id {
                    role_ids.push(("cover", c.clone()));
                }
                if let Some(r) = &req.rendered_upload_id {
                    role_ids.push(("rendered", r.clone()));
                }
                let mut missing = false;
                let mut files = BTreeMap::new();
                for (role, uid) in &role_ids {
                    let Some(sess) = st.sessions.get(uid) else {
                        missing = true;
                        break;
                    };
                    let total = sess.upload.total_size_bytes.div_ceil(st.chunk_size_bytes);
                    let mut combined = Vec::new();
                    for idx in 0..total {
                        let Some(part) = sess.chunks.get(&idx) else {
                            missing = true;
                            break;
                        };
                        combined.extend_from_slice(part);
                    }
                    if missing || combined.len() as u64 != sess.upload.total_size_bytes {
                        missing = true;
                        break;
                    }
                    files.insert((*role).to_string(), combined);
                }
                if missing {
                    ActionReply::Respond(
                        404,
                        "Not Found",
                        serde_json::to_vec(&json!({"error": "missing upload session or chunk"}))?,
                    )
                } else {
                    for (_, uid) in &role_ids {
                        st.sessions.remove(uid);
                    }
                    let book_id = cadence_core::id();
                    st.published_by_job.insert(
                        req.client_job_id.clone(),
                        PublishedBook {
                            book_id: book_id.clone(),
                            request: req,
                            files,
                        },
                    );
                    if st.drop_publish_reply_once.swap(false, Ordering::SeqCst) {
                        ActionReply::DropConnection
                    } else {
                        ActionReply::Respond(
                            200,
                            "OK",
                            serde_json::to_vec(&json!({"book_id": book_id}))?,
                        )
                    }
                }
            }
        } else if method == "GET" && path == "/api/v1/health" {
            ActionReply::Respond(200, "OK", serde_json::to_vec(&json!({"database": "ok"}))?)
        } else {
            ActionReply::Respond(
                404,
                "Not Found",
                serde_json::to_vec(&json!({"error": "not found"}))?,
            )
        }
    };

    match reply {
        ActionReply::Respond(status, reason, body) => {
            write_http_response(&mut stream, status, reason, &body).await?;
        }
        ActionReply::DropConnection => {
            drop(stream);
        }
    }
    Ok(())
}

fn synthetic_pcm(duration_ms: usize) -> Vec<u8> {
    // 24 kHz mono 16-bit signed PCM sine wave.
    let samples = 24 * duration_ms;
    let mut out = Vec::with_capacity(samples * 2);
    for i in 0..samples {
        let t = i as f32 / 24_000.0;
        let sample = ((t * 440.0 * std::f32::consts::TAU).sin() * 8_000.0) as i16;
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

fn seed_markdown_and_pcm(
    tmp: &Path,
    state_dir: &Path,
    config_path: Option<&Path>,
) -> Result<String> {
    let book = tmp.join("sample.md");
    fs::write(
        &book,
        "# Opening Chapter\n\nFirst sentence here. Second sentence follows cleanly.\n",
    )?;
    let job = stage_pc_job(
        state_dir,
        config_path,
        &StageInput {
            book: &book,
            audio: None,
            title: "Sample Book",
            author: "Test Author",
            voice: "",
        },
    )?;
    let dir = job_dir(state_dir, &job.job_id);
    let cache = dir
        .join("work/scratch/kokoro-v1/quantized")
        .join(DEFAULT_VOICE);
    fs::create_dir_all(&cache)?;
    let pcm = synthetic_pcm(400);
    // 3 sentences: "Opening Chapter", "First sentence here.", "Second sentence follows cleanly."
    for i in 0..3 {
        fs::write(cache.join(format!("{i}.pcm")), &pcm)?;
    }
    Ok(job.job_id)
}

fn dummy_model_config(dir: &Path) -> ModelConfig {
    ModelConfig {
        models_dir: dir.join("empty-models"),
        kokoro_model: "quantized".to_string(),
        whisper_model: "small.en".to_string(),
        whisper_bin: dir.join("missing-whisper-cli"),
        threads: 1,
    }
}

async fn reserve_offline_addr() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap()
}

#[tokio::test]
async fn pc_job_processes_offline_then_auto_publishes_when_server_starts() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let state_dir = tmp.path().join("state");
    let cfg_path = tmp.path().join("config.toml");
    let offline_addr = reserve_offline_addr().await;
    save_config(
        &cfg_path,
        &Config {
            url: format!("http://{offline_addr}"),
            client_id: String::new(),
            client_secret: String::new(),
        },
    )?;

    // Start job while server is offline!
    let job_id = seed_markdown_and_pcm(tmp.path(), &state_dir, None)?;
    let dir = job_dir(&state_dir, &job_id);
    let opts = WorkerOptions {
        state_dir: state_dir.clone(),
        config_path: Some(cfg_path.clone()),
        model_config: Some(dummy_model_config(tmp.path())),
        retry_base: Duration::from_millis(40),
    };

    let worker_job_id = job_id.clone();
    let worker = tokio::spawn(async move { run_worker(opts, &worker_job_id).await });

    // Wait until local processing completes and parks in waiting_to_upload.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let j = load_job(&dir)?;
        if j.status == "waiting_to_upload" {
            assert!(j.extracted);
            assert!(j.audio_built);
            assert!(dir.join("work/audio.m4a").is_file());
            assert!(dir.join("work/manifest.json").is_file());
            assert!(dir.join("work/timeline.json").is_file());
            assert!(dir.join("work/rendered.html").is_file());
            assert!(!dir.join("work/scratch").exists());
            break;
        }
        assert_ne!(j.status, "failed", "unexpected failure: {:?}", j.error);
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for waiting_to_upload; last state: {:?}",
            j
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    // Now start the mock server on that address; worker must publish automatically!
    let mock_state = MockState::new(1024);
    let server = MockServer::start(offline_addr, Arc::clone(&mock_state)).await?;
    tokio::time::timeout(Duration::from_secs(20), worker).await???;
    server.stop().await;

    let final_job = load_job(&dir)?;
    assert_eq!(final_job.status, "ready");
    assert_eq!(final_job.stage, "Ready");
    assert_eq!(final_job.progress_pct, 100);
    assert!(final_job.upload_sessions.is_empty());
    assert!(final_job.error.is_none());
    assert!(final_job.worker_pid.is_none());
    assert!(
        !dir.join("work").exists(),
        "work/ must be cleaned after READY"
    );

    let st = mock_state.lock().unwrap();
    assert_eq!(st.published_by_job.len(), 1);
    let published = &st.published_by_job[&job_id];
    assert_eq!(
        final_job.server_book_id.as_deref(),
        Some(published.book_id.as_str())
    );
    assert_eq!(published.request.title, "Sample Book");
    assert_eq!(published.request.author, "Test Author");
    assert_eq!(published.request.audio_source, AUDIO_SOURCE_KOKORO);
    assert_eq!(published.request.provider, LOCAL_KOKORO_PROVIDER);
    assert_eq!(published.request.voice, DEFAULT_VOICE);
    for role in ["book", "audio", "manifest", "timeline", "rendered"] {
        assert!(
            published.files.get(role).is_some_and(|b| !b.is_empty()),
            "missing uploaded role {role}"
        );
    }

    // Already-ready local retry must report AlreadyReady and never reset state.
    assert!(matches!(
        prepare_local_retry(&state_dir, &job_id)?,
        RetryOutcome::AlreadyReady(_)
    ));
    Ok(())
}

#[tokio::test]
async fn interrupted_chunk_resumes_and_expired_session_resets_without_resynthesis() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let state_dir = tmp.path().join("state");
    let cfg_path = tmp.path().join("config.toml");

    // Small chunk size (512 bytes) ensures audio.m4a spans multiple chunks.
    let mock_state = MockState::new(512);
    {
        let st = mock_state.lock().unwrap();
        st.fail_audio_chunk1_500_once.store(true, Ordering::SeqCst);
        st.fail_publish_404_once.store(true, Ordering::SeqCst);
    }
    let server = MockServer::start("127.0.0.1:0".parse()?, Arc::clone(&mock_state)).await?;
    save_config(
        &cfg_path,
        &Config {
            url: format!("http://{}", server.addr),
            client_id: String::new(),
            client_secret: String::new(),
        },
    )?;

    let job_id = seed_markdown_and_pcm(tmp.path(), &state_dir, Some(&cfg_path))?;
    let dir = job_dir(&state_dir, &job_id);
    let opts = WorkerOptions {
        state_dir: state_dir.clone(),
        config_path: Some(cfg_path),
        model_config: Some(dummy_model_config(tmp.path())),
        retry_base: Duration::from_millis(30),
    };

    tokio::time::timeout(Duration::from_secs(20), run_worker(opts, &job_id)).await??;
    server.stop().await;

    let final_job = load_job(&dir)?;
    assert_eq!(final_job.status, "ready");
    assert!(!dir.join("work").exists());

    let st = mock_state.lock().unwrap();
    assert_eq!(st.published_by_job.len(), 1);
    assert_eq!(st.publish_attempts, 2);
    // Audio chunk 0 should have been uploaded twice total: once in first attempt (NOT repeated
    // after chunk 1's 500!), and once after the 404 expired-session reset.
    let audio_chunk0_puts = st
        .chunk_puts
        .iter()
        .filter(|(role, idx)| role == "audio" && *idx == 0)
        .count();
    assert_eq!(audio_chunk0_puts, 2, "chunk puts: {:?}", st.chunk_puts);
    Ok(())
}

#[tokio::test]
async fn lost_publish_reply_recovers_idempotently_with_zero_duplicates() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let state_dir = tmp.path().join("state");
    let cfg_path = tmp.path().join("config.toml");

    let mock_state = MockState::new(2048);
    mock_state
        .lock()
        .unwrap()
        .drop_publish_reply_once
        .store(true, Ordering::SeqCst);
    let server = MockServer::start("127.0.0.1:0".parse()?, Arc::clone(&mock_state)).await?;
    save_config(
        &cfg_path,
        &Config {
            url: format!("http://{}", server.addr),
            client_id: String::new(),
            client_secret: String::new(),
        },
    )?;

    let job_id = seed_markdown_and_pcm(tmp.path(), &state_dir, Some(&cfg_path))?;
    let dir = job_dir(&state_dir, &job_id);
    let opts = WorkerOptions {
        state_dir: state_dir.clone(),
        config_path: Some(cfg_path),
        model_config: Some(dummy_model_config(tmp.path())),
        retry_base: Duration::from_millis(30),
    };

    tokio::time::timeout(Duration::from_secs(20), run_worker(opts, &job_id)).await??;
    server.stop().await;

    let final_job = load_job(&dir)?;
    assert_eq!(final_job.status, "ready");
    assert!(!dir.join("work").exists());

    let st = mock_state.lock().unwrap();
    assert_eq!(st.published_by_job.len(), 1, "must not create duplicates");
    assert_eq!(st.publish_attempts, 2);
    assert_eq!(
        final_job.server_book_id.as_deref(),
        Some(st.published_by_job[&job_id].book_id.as_str())
    );
    Ok(())
}

#[tokio::test]
async fn expired_auth_parks_retaining_bundle_then_retry_publishes_without_resynthesis() -> Result<()>
{
    let tmp = tempfile::tempdir()?;
    let state_dir = tmp.path().join("state");
    let cfg_path = tmp.path().join("config.toml");

    let mock_state = MockState::new(2048);
    mock_state
        .lock()
        .unwrap()
        .reject_auth_401
        .store(true, Ordering::SeqCst);
    let server = MockServer::start("127.0.0.1:0".parse()?, Arc::clone(&mock_state)).await?;
    save_config(
        &cfg_path,
        &Config {
            url: format!("http://{}", server.addr),
            client_id: String::new(),
            client_secret: String::new(),
        },
    )?;

    let job_id = seed_markdown_and_pcm(tmp.path(), &state_dir, Some(&cfg_path))?;
    let dir = job_dir(&state_dir, &job_id);
    let opts = WorkerOptions {
        state_dir: state_dir.clone(),
        config_path: Some(cfg_path.clone()),
        model_config: Some(dummy_model_config(tmp.path())),
        retry_base: Duration::from_millis(30),
    };

    // First run exits cleanly in waiting_to_upload on HTTP 401.
    tokio::time::timeout(Duration::from_secs(20), run_worker(opts.clone(), &job_id)).await??;

    let parked = load_job(&dir)?;
    assert_eq!(parked.status, "waiting_to_upload");
    assert!(parked.audio_built);
    assert!(parked.worker_pid.is_none());
    let err_text = parked.error.as_deref().unwrap_or("");
    assert!(
        err_text.contains("401")
            && err_text.contains("cadence login")
            && err_text.contains("cadence retry"),
        "unexpected auth error: {err_text}"
    );
    assert!(dir.join("work/audio.m4a").is_file());
    assert!(dir.join("work/manifest.json").is_file());
    assert!(dir.join("work/timeline.json").is_file());
    assert!(!dir.join("work/scratch").exists());

    // Fix credentials on mock server and retry locally.
    mock_state
        .lock()
        .unwrap()
        .reject_auth_401
        .store(false, Ordering::SeqCst);
    assert!(matches!(
        prepare_local_retry(&state_dir, &job_id)?,
        RetryOutcome::Restarted(_)
    ));

    // Second run must skip Step A & Step B (empty models_dir would fail if synthesis ran!).
    tokio::time::timeout(Duration::from_secs(20), run_worker(opts, &job_id)).await??;
    server.stop().await;

    let done = load_job(&dir)?;
    assert_eq!(done.status, "ready");
    assert!(done.server_book_id.is_some());
    assert!(!dir.join("work").exists());
    Ok(())
}

#[test]
fn list_local_jobs_sorts_newest_first_offline() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let state_dir = tmp.path().join("state");
    let first = seed_markdown_and_pcm(tmp.path(), &state_dir, None)?;
    std::thread::sleep(Duration::from_millis(5));
    let second = seed_markdown_and_pcm(tmp.path(), &state_dir, None)?;
    let listed = list_local_jobs(&state_dir)?;
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].job_id, second);
    assert_eq!(listed[1].job_id, first);
    Ok(())
}

#[test]
fn companion_staging_sets_human_source_and_empty_voice() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let state_dir = tmp.path().join("state");
    let book = tmp.path().join("story.markdown");
    let audio = tmp.path().join("reading.m4b");
    fs::write(&book, "# Story\n\nOnce upon a time.\n")?;
    fs::write(&audio, b"m4b-placeholder")?;

    let job = stage_pc_job(
        &state_dir,
        None,
        &StageInput {
            book: &book,
            audio: Some(&audio),
            title: "",
            author: "",
            voice: "",
        },
    )?;
    assert_eq!(job.format, "md");
    assert_eq!(job.audio_source, cadence_core::AUDIO_SOURCE_HUMAN);
    assert_eq!(job.voice, "");
    assert_eq!(job.title, "story");
    assert!(job.auto_title);
    let work = job_dir(&state_dir, &job.job_id).join("work");
    assert!(work.join("source.md").is_file());
    assert!(work.join("companion").is_file());
    Ok(())
}

#[tokio::test]
async fn chunk_put_404_resets_session_and_missing_config_auto_recovers() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let state_dir = tmp.path().join("state");
    let cfg_path = tmp.path().join("config.toml");

    // Start with NO config.toml at all!
    let job_id = seed_markdown_and_pcm(tmp.path(), &state_dir, None)?;
    let dir = job_dir(&state_dir, &job_id);
    let opts = WorkerOptions {
        state_dir: state_dir.clone(),
        config_path: Some(cfg_path.clone()),
        model_config: Some(dummy_model_config(tmp.path())),
        retry_base: Duration::from_millis(30),
    };

    let worker_job_id = job_id.clone();
    let worker = tokio::spawn(async move { run_worker(opts, &worker_job_id).await });

    // Wait until worker finishes local processing and parks waiting for config.toml.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let j = load_job(&dir)?;
        if j.status == "waiting_to_upload" {
            assert!(j.audio_built);
            assert!(j.error.as_deref().unwrap_or("").contains("cadence login"));
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "state: {j:?}");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    // Start mock server that returns 404 on chunk PUT once, then write config.toml.
    let mock_state = MockState::new(512);
    mock_state
        .lock()
        .unwrap()
        .fail_audio_chunk1_404_once
        .store(true, Ordering::SeqCst);
    let server = MockServer::start("127.0.0.1:0".parse()?, Arc::clone(&mock_state)).await?;
    save_config(
        &cfg_path,
        &Config {
            url: format!("http://{}", server.addr),
            client_id: String::new(),
            client_secret: String::new(),
        },
    )?;

    tokio::time::timeout(Duration::from_secs(20), worker).await???;
    server.stop().await;

    let done = load_job(&dir)?;
    assert_eq!(done.status, "ready");
    assert!(done.server_book_id.is_some());
    assert!(!dir.join("work").exists());
    let st = mock_state.lock().unwrap();
    assert_eq!(st.published_by_job.len(), 1);
    let audio_chunk0_puts = st
        .chunk_puts
        .iter()
        .filter(|(role, idx)| role == "audio" && *idx == 0)
        .count();
    assert_eq!(
        audio_chunk0_puts, 2,
        "expected reset & re-upload after chunk 404"
    );
    Ok(())
}
