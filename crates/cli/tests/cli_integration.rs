use anyhow::Result;
use cadence_core::{DEFAULT_VOICE, PublishRequest, Upload};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Write,
    net::SocketAddr,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

struct MockUpload {
    upload: Upload,
    chunks: BTreeMap<u64, Vec<u8>>,
}

struct ServerState {
    uploads: HashMap<String, MockUpload>,
    books: HashMap<String, Value>,
    published_by_job: HashMap<String, String>,
    retried_server_jobs: Vec<String>,
    deleted_books: Vec<String>,
    seq: AtomicUsize,
}

impl ServerState {
    fn new() -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            uploads: HashMap::new(),
            books: HashMap::new(),
            published_by_job: HashMap::new(),
            retried_server_jobs: Vec::new(),
            deleted_books: Vec::new(),
            seq: AtomicUsize::new(1),
        }))
    }
}

struct MockHttp {
    addr: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    handle: tokio::task::JoinHandle<()>,
}

impl MockHttp {
    async fn start(state: Arc<Mutex<ServerState>>) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let (tx, mut rx) = oneshot::channel();
        let handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    acc = listener.accept() => {
                        let Ok((stream, _)) = acc else { break };
                        let st = Arc::clone(&state);
                        tokio::spawn(async move {
                            let _ = handle_conn(stream, st).await;
                        });
                    }
                }
            }
        });
        Ok(Self {
            addr,
            stop: Some(tx),
            handle,
        })
    }

    async fn shutdown(mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        let _ = self.handle.await;
    }
}

async fn read_req(stream: &mut TcpStream) -> std::io::Result<Option<(String, String, Vec<u8>)>> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end - 4]);
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_len = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = buf[head_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_len);
    Ok(Some((method, path, body)))
}

async fn write_resp(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

async fn handle_conn(mut stream: TcpStream, state: Arc<Mutex<ServerState>>) -> Result<()> {
    let Some((method, path, body)) = read_req(&mut stream).await? else {
        return Ok(());
    };
    let (status, reason, resp) = {
        let mut st = state.lock().unwrap();
        if method == "POST" && path == "/api/v1/uploads" {
            let u: Upload = serde_json::from_slice(&body)?;
            let seq = st.seq.fetch_add(1, Ordering::SeqCst);
            let uid = format!("s{:031x}", seq);
            st.uploads.insert(
                uid.clone(),
                MockUpload {
                    upload: u,
                    chunks: BTreeMap::new(),
                },
            );
            (
                200,
                "OK",
                serde_json::to_vec(&json!({"upload_id": uid, "chunk_size_bytes": 4096}))?,
            )
        } else if method == "PUT" && path.starts_with("/api/v1/uploads/") {
            let rest = path.strip_prefix("/api/v1/uploads/").unwrap();
            let (uid, chunk_s) = rest.split_once("/chunks/").unwrap();
            let idx: u64 = chunk_s.parse()?;
            if let Some(up) = st.uploads.get_mut(uid) {
                up.chunks.insert(idx, body);
                (204, "No Content", Vec::new())
            } else {
                (
                    404,
                    "Not Found",
                    serde_json::to_vec(&json!({"error": "missing upload"}))?,
                )
            }
        } else if method == "POST" && path == "/api/v1/books/publish" {
            let req: PublishRequest = serde_json::from_slice(&body)?;
            let book_id = if let Some(existing) = st.published_by_job.get(&req.client_job_id) {
                existing.clone()
            } else {
                let id = cadence_core::id();
                for uid in [
                    &req.book_upload_id,
                    &req.audio_upload_id,
                    &req.manifest_upload_id,
                    &req.timeline_upload_id,
                ] {
                    assert!(st.uploads.contains_key(uid), "missing upload {uid}");
                    let up = &st.uploads[uid];
                    assert!(up.upload.total_size_bytes > 0);
                }
                st.published_by_job
                    .insert(req.client_job_id.clone(), id.clone());
                st.books.insert(
                    id.clone(),
                    json!({
                        "id": id,
                        "format": "md",
                        "status": "READY",
                        "stage": "Ready",
                        "progress_pct": 100,
                        "duration_ms": 1200,
                        "title": req.title,
                        "audio_source": req.audio_source,
                        "provider": req.provider,
                        "voice": req.voice
                    }),
                );
                id
            };
            (200, "OK", serde_json::to_vec(&json!({"book_id": book_id}))?)
        } else if method == "POST" && path == "/api/v1/books" {
            let id = cadence_core::id();
            st.books.insert(
                id.clone(),
                json!({
                    "id": id,
                    "format": "md",
                    "status": "QUEUED",
                    "stage": "Queued",
                    "progress_pct": 0,
                    "duration_ms": 0,
                    "title": "Server Book",
                    "audio_source": "tts:kokoro",
                    "provider": "kokoro",
                    "voice": DEFAULT_VOICE
                }),
            );
            (
                202,
                "Accepted",
                serde_json::to_vec(&json!({"book_id": id, "events": "/api/v1/events"}))?,
            )
        } else if method == "GET" && path == "/api/v1/books" {
            let list: Vec<Value> = st.books.values().cloned().collect();
            (200, "OK", serde_json::to_vec(&list)?)
        } else if method == "GET" && path.starts_with("/api/v1/books/") {
            let id = path.strip_prefix("/api/v1/books/").unwrap();
            if let Some(b) = st.books.get(id) {
                (200, "OK", serde_json::to_vec(b)?)
            } else {
                (
                    404,
                    "Not Found",
                    serde_json::to_vec(&json!({"error": "not found"}))?,
                )
            }
        } else if method == "DELETE" && path.starts_with("/api/v1/books/") {
            let id = path.strip_prefix("/api/v1/books/").unwrap().to_string();
            st.books.remove(&id);
            st.deleted_books.push(id);
            (204, "No Content", Vec::new())
        } else if method == "POST" && path.starts_with("/api/v1/jobs/") && path.ends_with("/retry")
        {
            let id = path
                .strip_prefix("/api/v1/jobs/")
                .unwrap()
                .strip_suffix("/retry")
                .unwrap()
                .to_string();
            st.retried_server_jobs.push(id);
            (202, "Accepted", Vec::new())
        } else {
            (
                404,
                "Not Found",
                serde_json::to_vec(&json!({"error": "not found"}))?,
            )
        }
    };
    write_resp(&mut stream, status, reason, &resp).await?;
    Ok(())
}

fn write_cfg(home: &Path, url: &str) -> Result<()> {
    let dir = home.join(".config/cadence");
    fs::create_dir_all(&dir)?;
    let path = dir.join("config.toml");
    let mut f = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)?;
    writeln!(f, "url = \"{url}\"\nclient_id = \"\"\nclient_secret = \"\"")?;
    Ok(())
}

fn synthetic_pcm(duration_ms: usize) -> Vec<u8> {
    let samples = 24 * duration_ms;
    let mut out = Vec::with_capacity(samples * 2);
    for i in 0..samples {
        let t = i as f32 / 24_000.0;
        let sample = ((t * 440.0 * std::f32::consts::TAU).sin() * 8_000.0) as i16;
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

#[tokio::test]
async fn end_to_end_cli_binary_pc_detached_server_push_and_models() -> Result<()> {
    let bin = env!("CARGO_BIN_EXE_cadence");
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("home");
    let state_dir = tmp.path().join("state");
    let models_dir = tmp.path().join("models");
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&state_dir)?;

    let book = tmp.path().join("notes.md");
    fs::write(
        &book,
        "# Detached Run\n\nFirst sentence here. Second sentence follows.\n",
    )?;
    let fake_audio = tmp.path().join("rec.m4b");
    fs::write(&fake_audio, b"fake-m4b")?;

    // 1. CLI argument guardrails.
    let missing_where = Command::new(bin)
        .args(["push", book.to_str().unwrap()])
        .output()?;
    assert!(!missing_where.status.success());

    let legacy_provider = Command::new(bin)
        .args([
            "push",
            "--where",
            "server",
            book.to_str().unwrap(),
            "--provider",
            "deepinfra-kokoro",
        ])
        .output()?;
    assert!(!legacy_provider.status.success());

    let voice_with_audio = Command::new(bin)
        .args([
            "push",
            "--where",
            "pc",
            book.to_str().unwrap(),
            "--audio",
            fake_audio.to_str().unwrap(),
            "--voice",
            "am_michael",
        ])
        .env("HOME", &home)
        .env("CADENCE_STATE_DIR", &state_dir)
        .output()?;
    assert!(!voice_with_audio.status.success());

    let fg_on_server = Command::new(bin)
        .args([
            "push",
            "--where",
            "server",
            book.to_str().unwrap(),
            "--foreground",
        ])
        .env("HOME", &home)
        .output()?;
    assert!(!fg_on_server.status.success());

    // 2. Models status & verify offline.
    let status_json = Command::new(bin)
        .args(["models", "status", "--json"])
        .env("HOME", &home)
        .env("CADENCE_MODELS_DIR", &models_dir)
        .env("CADENCE_WHISPER_BIN", tmp.path().join("missing-whisper"))
        .output()?;
    assert!(status_json.status.success());
    let model_val: Value = serde_json::from_slice(&status_json.stdout)?;
    assert_eq!(model_val["kokoro_ready"], false);
    assert_eq!(model_val["whisper_ready"], false);
    assert_eq!(model_val["whisper_cli_ready"], false);

    let verify_out = Command::new(bin)
        .args(["models", "verify"])
        .env("HOME", &home)
        .env("CADENCE_MODELS_DIR", &models_dir)
        .env("CADENCE_WHISPER_BIN", tmp.path().join("missing-whisper"))
        .output()?;
    assert!(!verify_out.status.success());
    let verify_text = format!(
        "{}{}",
        String::from_utf8_lossy(&verify_out.stdout),
        String::from_utf8_lossy(&verify_out.stderr)
    );
    assert!(verify_text.contains("cadence models install"));

    // 3. Push --where pc with NO config.toml starts detached background worker immediately.
    //    Without models, Step A extracts cleanly and Step B fails preserving work/ checkpoints.
    let push_pc = Command::new(bin)
        .args([
            "push",
            "--where",
            "pc",
            book.to_str().unwrap(),
            "--title",
            "Detached Title",
            "--author",
            "CLI Author",
        ])
        .env("HOME", &home)
        .env("CADENCE_STATE_DIR", &state_dir)
        .env("CADENCE_MODELS_DIR", &models_dir)
        .output()?;
    assert!(
        push_pc.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&push_pc.stderr)
    );
    let job_id = String::from_utf8(push_pc.stdout)?.trim().to_string();
    assert_eq!(job_id.len(), 32);

    // Wait for detached worker to finish Step A and record failed Step B (missing Kokoro model).
    let job_file = state_dir.join("jobs").join(&job_id).join("job.json");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let raw = fs::read_to_string(&job_file)?;
        let j: Value = serde_json::from_str(&raw)?;
        if j["status"] == "failed" {
            assert_eq!(j["extracted"], true);
            assert!(
                j["error"]
                    .as_str()
                    .unwrap_or("")
                    .contains("cadence models install")
            );
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "timed out: {j}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // 4. Seed pre-computed scratch PCM for the 3 extracted sentences, start mock server,
    //    configure config.toml, and run `cadence retry <job_id> --watch` (spawns detached worker!).
    let cache = state_dir
        .join("jobs")
        .join(&job_id)
        .join("work/scratch/kokoro-v1/quantized")
        .join(DEFAULT_VOICE);
    fs::create_dir_all(&cache)?;
    let pcm = synthetic_pcm(400);
    for i in 0..3 {
        fs::write(cache.join(format!("{i}.pcm")), &pcm)?;
    }

    let server_state = ServerState::new();
    let mock = MockHttp::start(Arc::clone(&server_state)).await?;
    write_cfg(&home, &format!("http://{}", mock.addr))?;

    let bin_s = bin.to_string();
    let home_c = home.clone();
    let state_c = state_dir.clone();
    let models_c = models_dir.clone();
    let job_id_c = job_id.clone();
    let retry_out = tokio::task::spawn_blocking(move || {
        Command::new(bin_s)
            .args(["retry", &job_id_c, "--watch"])
            .env("HOME", &home_c)
            .env("CADENCE_STATE_DIR", &state_c)
            .env("CADENCE_MODELS_DIR", &models_c)
            .env("CADENCE_UPLOAD_RETRY_MS", "30")
            .output()
    })
    .await??;
    assert!(
        retry_out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&retry_out.stdout),
        String::from_utf8_lossy(&retry_out.stderr)
    );
    let retry_stdout = String::from_utf8_lossy(&retry_out.stdout);
    assert!(retry_stdout.contains(&job_id) && retry_stdout.contains("ready"));
    assert!(!state_dir.join("jobs").join(&job_id).join("work").exists());

    // 5. Server push (--where server), ls, status (server book), retry (server book), rm.
    let bin_s = bin.to_string();
    let home_c = home.clone();
    let state_c = state_dir.clone();
    let book_s = book.to_str().unwrap().to_string();
    let srv_push = tokio::task::spawn_blocking(move || {
        Command::new(bin_s)
            .args([
                "push",
                "--where",
                "server",
                &book_s,
                "--title",
                "Server Book",
            ])
            .env("HOME", &home_c)
            .env("CADENCE_STATE_DIR", &state_c)
            .output()
    })
    .await??;
    assert!(
        srv_push.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&srv_push.stderr)
    );
    let server_book_id = String::from_utf8(srv_push.stdout)?.trim().to_string();
    assert_eq!(server_book_id.len(), 32);

    let bin_s = bin.to_string();
    let home_c = home.clone();
    let state_c = state_dir.clone();
    let srv_id = server_book_id.clone();
    let (ls_out, srv_status, srv_retry, srv_rm) =
        tokio::task::spawn_blocking(move || -> Result<_> {
            let ls = Command::new(&bin_s)
                .args(["ls"])
                .env("HOME", &home_c)
                .env("CADENCE_STATE_DIR", &state_c)
                .output()?;
            let st = Command::new(&bin_s)
                .args(["status", &srv_id])
                .env("HOME", &home_c)
                .env("CADENCE_STATE_DIR", &state_c)
                .output()?;
            let rt = Command::new(&bin_s)
                .args(["retry", &srv_id])
                .env("HOME", &home_c)
                .env("CADENCE_STATE_DIR", &state_c)
                .output()?;
            let rm = Command::new(&bin_s)
                .args(["rm", &srv_id])
                .env("HOME", &home_c)
                .env("CADENCE_STATE_DIR", &state_c)
                .output()?;
            Ok((ls, st, rt, rm))
        })
        .await??;
    assert!(ls_out.status.success());
    assert!(String::from_utf8_lossy(&ls_out.stdout).contains(&server_book_id));
    assert!(srv_status.status.success());
    assert!(String::from_utf8_lossy(&srv_status.stdout).contains("Server Book"));
    assert!(srv_retry.status.success());
    assert!(srv_rm.status.success());

    mock.shutdown().await;

    {
        let st = server_state.lock().unwrap();
        assert_eq!(st.retried_server_jobs, vec![server_book_id.clone()]);
        assert_eq!(st.deleted_books, vec![server_book_id]);
        assert!(st.published_by_job.contains_key(&job_id));
    }

    // 6. Remove config.toml completely: local `status`, `jobs`, and `retry` (on already-ready
    //    local job) must still work offline and NEVER touch the server!
    fs::remove_file(home.join(".config/cadence/config.toml"))?;
    let local_status = Command::new(bin)
        .args(["status", &job_id])
        .env("HOME", &home)
        .env("CADENCE_STATE_DIR", &state_dir)
        .output()?;
    assert!(local_status.status.success());
    let local_status_s = String::from_utf8_lossy(&local_status.stdout);
    assert!(
        local_status_s.contains(&job_id)
            && local_status_s.contains("pc")
            && local_status_s.contains("ready")
            && local_status_s.contains("book_id=")
    );

    let local_jobs = Command::new(bin)
        .args(["jobs"])
        .env("HOME", &home)
        .env("CADENCE_STATE_DIR", &state_dir)
        .output()?;
    assert!(local_jobs.status.success());
    assert!(String::from_utf8_lossy(&local_jobs.stdout).contains("Detached Title"));

    let retry_ready = Command::new(bin)
        .args(["retry", &job_id])
        .env("HOME", &home)
        .env("CADENCE_STATE_DIR", &state_dir)
        .output()?;
    assert!(retry_ready.status.success());
    assert!(String::from_utf8_lossy(&retry_ready.stdout).contains("already published"));

    Ok(())
}
