use super::*;
use axum::routing::post;
use axum::{body::to_bytes, http::Request};
use tower::ServiceExt;
/// No keys and an unusable address, so nothing can reach a real provider.
fn offline() -> tts::Tts {
    let mut t = tts::Tts::parse(|_| None).unwrap();
    t.groq_url = "http://127.0.0.1:9/groq".into();
    t.google_url = "http://127.0.0.1:9/google".into();
    t.deepinfra_url = "http://127.0.0.1:9/deepinfra".into();
    t
}
fn service() -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let a = Service::new(dir.path().into(), dir.path().into(), true, offline()).unwrap();
    (dir, a)
}
async fn call(
    a: &App,
    method: &str,
    url: &str,
    data: impl Into<Body>,
    mime: &str,
    expected: u16,
) -> Value {
    let req = Request::builder()
        .uri(format!("/api/v1/{url}"))
        .method(method)
        .header("content-type", mime)
        .header("x-device-name", "test")
        .body(data.into())
        .unwrap();
    let res = router(a.clone()).oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = to_bytes(res.into_body(), 5000000).await.unwrap();
    assert_eq!(
        status,
        expected,
        "{url} {}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).unwrap_or_default()
}
async fn book(a: &App) -> String {
    let (mime, body) = form(
        &[("title", "A 'test' book")],
        &[(
            "book",
            "file.md",
            b"# Hello\nDr. Bird flies. Then lands!\n<script>alert(1)</script>",
        )],
    );
    call(a, "POST", "books", body, &mime, 202).await["book_id"]
        .as_str()
        .unwrap()
        .into()
}
const JSON: &str = "application/json";
#[tokio::test]
async fn upload_to_playable_book_and_delete() {
    let (_dir, a) = service();
    let key = book(&a).await;
    let b = a.db().book(&key).unwrap();
    assert_eq!(
        (b["provider"].as_str(), b["requested_provider"].as_str()),
        (Some("auto"), Some("auto"))
    );
    let scratch = a.dir(&key).join("scratch");
    let cache = scratch.join("deepinfra-kokoro");
    fs::create_dir_all(&cache).unwrap();
    for i in 0..4 {
        fs::write(
            cache.join(format!("{i}.pcm")),
            (0..12000)
                .flat_map(|t| ((t as f32 * 0.1).sin().mul_add(5000., 0.) as i16).to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
    }
    a.process(&key).await.unwrap();
    let path = format!("books/{key}");
    let b = call(&a, "GET", &path, "", JSON, 200).await;
    assert_eq!(b["title"], "A 'test' book");
    assert_eq!(b["status"], "READY");
    assert_eq!(b["duration_ms"], 2000);
    let m = call(&a, "GET", &format!("{path}/manifest"), "", JSON, 200).await;
    assert_eq!(m["sentences"][2]["start_ms"], 1000);
    let html = fs::read_to_string(a.dir(&key).join("rendered.html")).unwrap();
    assert!(html.contains("data-sid=\"s3\"") && !html.contains("<script>"));
    let request = Request::builder()
        .uri(format!("/api/v1/{path}/audio"))
        .header("Range", "bytes=4-7")
        .body(Body::empty())
        .unwrap();
    let r = router(a.clone()).oneshot(request).await.unwrap();
    assert_eq!(r.status(), 206);
    assert_eq!(to_bytes(r.into_body(), 10).await.unwrap(), "ftyp");
    let edited = call(&a, "PATCH", &path, r#"{"title":"New"}"#, JSON, 200).await;
    assert_eq!(edited["title"], "New");
    call(&a, "DELETE", &path, "", JSON, 204).await;
    assert!(!a.dir(&key).exists());
    call(&a, "GET", &path, "", JSON, 404).await;
}
#[tokio::test]
async fn sessions_pair_and_retry() {
    let (_dir, a) = service();
    let mut keys = vec![];
    for (role, name) in [("audio", "audio.m4b"), ("book", "test.txt")] {
        let key = call(
            &a,
            "POST",
            "uploads",
            json!({"filename":name,"file_role":role,"total_size_bytes":3}).to_string(),
            JSON,
            200,
        )
        .await["upload_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let endpoint = format!("uploads/{key}/chunks/0");
        for (body, code) in [("hi", 400), ("abc", 204), ("abc", 204)] {
            call(&a, "PUT", &endpoint, body, JSON, code).await;
        }
        keys.push(key);
    }
    let key = call(
        &a,
        "POST",
        &format!("uploads/{}/complete", keys[1]),
        json!({"audio_id":keys[0]}).to_string(),
        JSON,
        202,
    )
    .await["book_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(a.db().book(&key).unwrap()["audio_source"], "human");
    assert!(a.process(&key).await.is_err());
    a.db().run("UPDATE jobs SET status='FAILED'", &[]).unwrap();
    call(&a, "POST", &format!("jobs/{key}/retry"), "", JSON, 202).await;
    assert_eq!(a.db().book(&key).unwrap()["status"], "QUEUED");
}
#[tokio::test]
async fn sync_is_atomic_and_idempotent() {
    let (_dir, a) = service();
    let key = book(&a).await;
    let event = |kind: &str, seq: i64| json!({"kind":kind,"book_id":key,"event_id":format!("{kind}-{seq}"),"client_seq":seq,"chapter_index":0,"sentence_id":1,"audio_offset_ms":seq*1000,"updated_at":"2026-12-11T00:00:00Z","device_name":"watch","id":"bookmark"});
    let mut tomb = event("bookmark", 3);
    tomb["deleted_at"] = json!("2026-12-11T00:00:01Z");
    let batch = json!({"since_seq":0,"events":[event("progress",4),event("progress",1),tomb,event("bookmark",2)]});
    for _ in 0..2 {
        let r = call(&a, "POST", "sync", batch.to_string(), JSON, 200).await;
        assert_eq!(r["new_seq"], 5);
        assert_eq!(r["changes"][1]["audio_offset_ms"], 4000);
        assert!(r["changes"][2]["deleted_at"].is_string());
    }
    call(
        &a,
        "POST",
        "sync",
        json!({"since_seq":5,"events":[event("progress",5),event("invalid",6)]}).to_string(),
        JSON,
        400,
    )
    .await;
    assert_eq!(a.db().book(&key).unwrap()["progress"]["client_seq"], 4);
}
#[test]
fn epub_spine_and_quotes() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    fs::create_dir(d.join("META-INF")).unwrap();
    fs::write(
        d.join("META-INF/container.xml"),
        r#"<container><rootfile full-path="book.opf"/></container>"#,
    )
    .unwrap();
    fs::write(d.join("book.opf"),r#"<package><metadata><dc:title>Novel</dc:title></metadata><manifest><item id="a" href="a.html"/><item id="b" href="b.html"/></manifest><spine><itemref idref="b"/><itemref idref="a"/></spine></package>"#).unwrap();
    fs::write(d.join("a.html"), "<p>Later.</p>").unwrap();
    fs::write(d.join("b.html"), "<p>Now. À demain!</p>").unwrap();
    assert!(
        std::process::Command::new("zip")
            .current_dir(d)
            .args([
                "-qr",
                "source.epub",
                "META-INF",
                "book.opf",
                "a.html",
                "b.html"
            ])
            .status()
            .unwrap()
            .success()
    );
    let x = extract::extract(d, "epub").unwrap();
    assert_eq!(x.title, "Novel");
    assert_eq!(
        x.manifest.sentences[1].anchor["epub"]["quote"]["prefix"],
        "Now. "
    );
    assert_eq!(x.manifest.sentences[2].text, "Later.");
}
fn pdf_fixture(text: &str) -> Vec<u8> {
    let stream = format!("BT /F1 10 Tf 20 100 Td ({text}) Tj ET");
    let mut pdf = "%PDF-1.4\n".to_owned();
    let mut offsets = vec![];
    for obj in [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 300] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
        &format!(
            "<< /Length {} >>\nstream\n{stream}\nendstream",
            stream.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ] {
        offsets.push(pdf.len());
        pdf += &format!("{} 0 obj\n{obj}\nendobj\n", offsets.len());
    }
    let x = pdf.len();
    pdf += "xref\n0 6\n0000000000 65535 f \n";
    for o in offsets {
        pdf += &format!("{o:010} 00000 n \n");
    }
    pdf += &format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n");
    pdf.into_bytes()
}
#[test]
fn pdf_boxes_and_scans() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    for text in ["A test page.", ""] {
        let pdf = pdf_fixture(text);
        fs::write(d.join("source.pdf"), pdf).unwrap();
        let r = extract::extract(d, "pdf");
        if text.is_empty() {
            assert!(r.err().unwrap().to_string().contains("NO_TEXT_LAYER"))
        } else {
            let doc = r.unwrap();
            let s = &doc.manifest.sentences[0];
            assert_eq!(s.text, text);
            assert!(s.anchor["pdf"]["bbox"][0].as_f64().unwrap() > 0.);
        }
    }
}

#[tokio::test]
async fn companion_from_checkpoint_to_watch() {
    let (_dir, a) = service();
    let audio = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=5",
            "-f",
            "mp3",
            "pipe:1",
        ])
        .output()
        .unwrap()
        .stdout;
    let (mime, body) = form(
        &[],
        &[
            ("book", "story.txt", b"A morning in June. Blue sky."),
            ("audio", "story.mp3", &audio),
        ],
    );
    let key = call(&a, "POST", "books", body, &mime, 202).await["book_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let scratch = a.dir(&key).join("scratch");
    fs::create_dir(&scratch).unwrap();
    let transcript = json!({"words":[
        {"word":"intro","start":0},{"word":"a","start":0.5},{"word":"morning","start":1},
        {"word":"in","start":1.5},{"word":"June","start":2},{"word":"Blue","start":3},{"word":"sky","start":4}
    ]});
    fs::write(scratch.join("0.json"), transcript.to_string()).unwrap();
    let handle = tokio::spawn(a.clone().worker());
    for _ in 0..200 {
        if a.db().book(&key).unwrap()["status"] == "READY" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    handle.abort();
    let b = a.db().book(&key).unwrap();
    assert_eq!(b["status"], "READY", "{b}");
    let m = call(&a, "GET", &format!("books/{key}/timeline"), "", JSON, 200).await;
    assert_eq!(m["sentences"][1]["start_ms"], 3000);
    assert_eq!(m["sentences"][0]["text"], "");
    assert!(m["sentences"][0].get("anchor").is_none());
    assert!(!a.dir(&key).join("companion").exists());
    assert!(!scratch.exists());
}

#[tokio::test]
async fn large_upload_rejects_holes_and_resumes() {
    let (_dir, a) = service();
    let start = call(
        &a,
        "POST",
        "uploads",
        json!({"filename":"large.pdf","file_role":"book","total_size_bytes":CHUNK+2}).to_string(),
        JSON,
        200,
    )
    .await;
    let id = start["upload_id"].as_str().unwrap();
    let base = format!("uploads/{id}");
    call(&a, "PUT", &format!("{base}/chunks/1"), "OK", JSON, 204).await;
    call(&a, "POST", &format!("{base}/complete"), "{}", JSON, 400).await;
    call(
        &a,
        "PUT",
        &format!("{base}/chunks/0"),
        vec![42; CHUNK as usize],
        JSON,
        204,
    )
    .await;
    let book = call(&a, "POST", &format!("{base}/complete"), "{}", JSON, 202).await;
    let src = a.dir(book["book_id"].as_str().unwrap()).join("source.pdf");
    assert_eq!(&fs::read(src).unwrap()[CHUNK as usize..], b"OK");
    call(&a, "POST", &format!("{base}/complete"), "{}", JSON, 404).await;
}
#[test]
fn ranges() {
    assert_eq!(range("bytes=-8", 100), Some((92, 100)));
    assert_eq!(range("bytes=8-", 100), Some((8, 100)));
    assert_eq!(range("bytes=11-200", 100), Some((11, 100)));
    for bad in ["bytes=100-", "bytes=-0", "bytes=3-2", "bytes=1-2,4-5"] {
        assert_eq!(range(bad, 100), None)
    }
}
#[tokio::test]
async fn csrf_and_job_recovery() {
    let (dir, a) = service();
    let r = router(a.clone())
        .oneshot(Request::post("/api/v1/books").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let key = book(&a).await;
    a.db()
        .run("UPDATE jobs SET status='PROCESSING'", &[])
        .unwrap();
    drop(a);
    let a = Service::new(dir.path().into(), dir.path().into(), true, offline()).unwrap();
    assert_eq!(a.db().book(&key).unwrap()["status"], "QUEUED");
}

// Narration routing against a loopback provider fixture. Nothing leaves the machine.
const STORY: &str =
    "One small bird sang. Two tall trees swayed. Three quiet hills slept. Four calm rivers ran.";
#[derive(Clone, Copy)]
enum Reply {
    Status(u16),
    Stall,
}
#[derive(Default)]
struct Mock {
    transcriptions: Mutex<Vec<Vec<u8>>>,
    google: std::sync::atomic::AtomicUsize,
    deepinfra: std::sync::atomic::AtomicUsize,
    replies: Mutex<std::collections::VecDeque<Reply>>,
    bodies: Mutex<Vec<Value>>,
    /// (route, word, status): every request whose text contains the word fails.
    fail: Mutex<Vec<(&'static str, &'static str, u16)>>,
    /// Client ports seen by the Google fixture: one per connection.
    peers: Mutex<std::collections::HashSet<u16>>,
}
impl Mock {
    fn counts(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering::SeqCst;
        (
            self.google.load(SeqCst) as u64,
            self.deepinfra.load(SeqCst) as u64,
        )
    }
    fn script(&self, replies: &[Reply]) {
        self.replies.lock().unwrap().extend(replies)
    }
    fn failing(&self, route: &'static str, text: &str) -> Option<StatusCode> {
        let fail = self.fail.lock().unwrap();
        let hit = fail
            .iter()
            .find(|(r, w, _)| *r == route && text.contains(w));
        hit.map(|&(_, _, code)| StatusCode::from_u16(code).unwrap())
    }
    /// Texts sent to one provider, in arrival order.
    fn inputs(&self, google: bool) -> Vec<String> {
        let bodies = self.bodies.lock().unwrap();
        let texts = bodies.iter().map(|b| {
            b["input"]["text"]
                .as_str()
                .map(|t| (true, t))
                .unwrap_or_else(|| (false, b["input"].as_str().unwrap()))
        });
        texts
            .filter(|&(g, _)| g == google)
            .map(|(_, t)| t.to_owned())
            .collect()
    }
}
/// A quarter second of 24 kHz mono 16-bit WAV.
fn wav() -> Vec<u8> {
    let pcm: Vec<u8> = (0..6000)
        .flat_map(|t| ((((t as f32) * 0.05).sin() * 3000.) as i16).to_le_bytes())
        .collect();
    let mut out = b"RIFF".to_vec();
    out.extend((36 + pcm.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    for v in [16u32, 1 | 1 << 16, 24000, 48000, 2 | 16 << 16] {
        out.extend(v.to_le_bytes());
    }
    out.extend(b"data");
    out.extend((pcm.len() as u32).to_le_bytes());
    out.extend(pcm);
    out
}
async fn google_fixture(
    State(m): State<Arc<Mock>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    h: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    m.google.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    m.peers.lock().unwrap().insert(peer.port());
    let failing = m.failing("google", body["input"]["text"].as_str().unwrap_or(""));
    m.bodies.lock().unwrap().push(body);
    let reply = m.replies.lock().unwrap().pop_front();
    match reply {
        _ if h.get("x-goog-api-key").is_none_or(|k| k != "fixture") => {
            StatusCode::UNAUTHORIZED.into_response()
        }
        _ if failing.is_some() => failing.unwrap().into_response(),
        Some(Reply::Status(code)) => StatusCode::from_u16(code).unwrap().into_response(),
        Some(Reply::Stall) => {
            tokio::time::sleep(Duration::from_secs(10)).await;
            StatusCode::OK.into_response()
        }
        None => {
            use base64::Engine;
            let audio = base64::engine::general_purpose::STANDARD.encode(wav());
            Json(json!({ "audioContent": audio })).into_response()
        }
    }
}
async fn deepinfra_fixture(State(m): State<Arc<Mock>>, Json(body): Json<Value>) -> Response {
    m.deepinfra
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let failing = m.failing("deepinfra", body["input"].as_str().unwrap_or(""));
    m.bodies.lock().unwrap().push(body);
    match failing {
        Some(code) => code.into_response(),
        None => wav().into_response(),
    }
}
async fn mock() -> (Arc<Mock>, String) {
    let m = Arc::new(Mock::default());
    let app = Router::new()
        .route("/groq", post(pipeline::whisper_fixture))
        .route("/google", post(google_fixture))
        .route("/deepinfra", post(deepinfra_fixture))
        .with_state(m.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = app.into_make_service_with_connect_info::<std::net::SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (m, url)
}
fn narrator(dir: &Path, url: &str, edit: impl FnOnce(&mut tts::Tts)) -> App {
    let mut t = offline();
    t.google_key = Some("fixture".into());
    t.deepinfra_key = Some("fixture".into());
    t.groq_key = Some("fixture".into());
    t.groq_url = format!("{url}/groq");
    t.google_url = format!("{url}/google");
    t.deepinfra_url = format!("{url}/deepinfra");
    t.timeout = Duration::from_millis(300);
    t.backoff = Duration::from_millis(1);
    edit(&mut t);
    Service::new(dir.into(), dir.into(), true, t).unwrap()
}
async fn upload(a: &App, fields: &[(&str, &str)], code: u16) -> Value {
    let (mime, body) = form(fields, &[("book", "story.txt", STORY.as_bytes())]);
    call(a, "POST", "books", body, &mime, code).await
}
async fn story(a: &App, fields: &[(&str, &str)]) -> String {
    upload(a, fields, 202).await["book_id"]
        .as_str()
        .unwrap()
        .into()
}
fn manifest(a: &App, key: &str) -> Manifest {
    extract::extract(&a.dir(key), "txt").unwrap().manifest
}
fn needed(a: &App, key: &str) -> u64 {
    let m = manifest(a, key);
    assert_eq!(m.sentences.len(), 4);
    tts::needed(&m, &a.dir(key).join("scratch/google-chirp3"))
}
/// Characters and attempts reserved for one book. Boundary rows for a second month are folded.
fn usage(a: &App, book: &str) -> (u64, u64) {
    let v = a
        .db()
        .one(
            "SELECT json_array(coalesce(sum(chars),0),count(*)) FROM (
               SELECT DISTINCT segment,attempt,reserved_at,chars FROM google_tts_usage WHERE book_id=?)",
            &[book],
        )
        .unwrap();
    (v[0].as_u64().unwrap(), v[1].as_u64().unwrap())
}
fn spend(a: &App, chars: u64) {
    let earlier = tts::Charge {
        book: "earlier",
        segment: 0,
        attempt: 0,
        chars,
    };
    tts::reserve(&a.db(), 950_000, chrono::Utc::now(), &earlier).unwrap();
}
fn reserved(a: &App) -> u64 {
    tts::reserved(&a.db(), chrono::Utc::now()).unwrap()
}
fn narrator_of(a: &App, key: &str) -> (String, String, String) {
    let b = a.db().book(key).unwrap();
    let s = |k: &str| b[k].as_str().unwrap_or("").to_owned();
    (s("provider"), s("requested_provider"), s("audio_source"))
}
/// The saved split: (fallback_provider, fallback_from_sentence, provider_reason).
fn split_of(a: &App, key: &str) -> (Value, Value, String) {
    let b = a.db().book(key).unwrap();
    (
        b["fallback_provider"].clone(),
        b["fallback_from_sentence"].clone(),
        b["provider_reason"].as_str().unwrap_or("").to_owned(),
    )
}
fn texts(a: &App, key: &str) -> Vec<String> {
    manifest(a, key)
        .sentences
        .into_iter()
        .map(|s| s.text)
        .collect()
}
/// Google characters for the first `k` sentences.
fn prefix(a: &App, key: &str, k: usize) -> u64 {
    texts(a, key)[..k].iter().map(|t| tts::cost(t)).sum()
}
async fn duration(a: &App, key: &str) -> (Value, Value) {
    let manifest = call(a, "GET", &format!("books/{key}/manifest"), "", JSON, 200).await;
    (
        manifest["audio_source"].clone(),
        manifest["duration_ms"].clone(),
    )
}

#[tokio::test]
async fn auto_prefers_google_and_reserves_every_request() {
    let (m, url) = mock().await;
    let dir = tempfile::tempdir().unwrap();
    let a = narrator(dir.path(), &url, |_| {});
    let key = story(&a, &[]).await;
    assert_eq!(narrator_of(&a, &key).2, "tts:auto");
    let need = needed(&a, &key);
    a.process(&key).await.unwrap();
    assert_eq!(
        narrator_of(&a, &key),
        (
            "google-chirp3".into(),
            "auto".into(),
            "tts:google-chirp3".into()
        )
    );
    assert!(a.db().book(&key).unwrap().get("provider_reason").is_none());
    assert_eq!(m.counts(), (4, 0));
    assert_eq!(usage(&a, &key), (need, 4));
    // No pooled connection is reused, so the client never resends a request itself.
    assert_eq!(m.peers.lock().unwrap().len(), 4);
    for body in m.bodies.lock().unwrap().iter() {
        assert_eq!(body["voice"]["name"], "en-US-Chirp3-HD-Aoede");
    }
    let manifest = call(&a, "GET", &format!("books/{key}/manifest"), "", JSON, 200).await;
    assert_eq!(manifest["audio_source"], "tts:google-chirp3");
    assert_eq!(manifest["duration_ms"], 1000);
    let health = call(&a, "GET", "health", "", JSON, 200).await;
    assert_eq!(health["tts"]["default_provider"], "auto");
    assert_eq!(health["tts"]["google_reserved_chars"], need);
    assert_eq!(health["tts"]["google_remaining_chars"], 950_000 - need);
}
#[tokio::test]
async fn auto_uses_the_fallback_when_google_is_unavailable() {
    for case in 0..3 {
        let (m, url) = mock().await;
        let dir = tempfile::tempdir().unwrap();
        let a = narrator(dir.path(), &url, |t| match case {
            0 => t.google_key = None,
            1 => {
                t.google_limit = 0;
                t.fallback = "deepinfra-orpheus".into();
            }
            _ => {}
        });
        let key = story(&a, &[]).await;
        if case == 2 {
            spend(&a, 950_000 - tts::cost(&texts(&a, &key)[0]) + 1);
        }
        let before = reserved(&a);
        a.process(&key).await.unwrap();
        let (provider, model, voice) = if case == 1 {
            ("deepinfra-orpheus", "canopylabs/orpheus-3b-0.1-ft", "tara")
        } else {
            ("deepinfra-kokoro", "hexgrad/Kokoro-82M", "am_michael")
        };
        assert_eq!(
            narrator_of(&a, &key),
            (provider.into(), "auto".into(), format!("tts:{provider}"))
        );
        let reason = a.db().book(&key).unwrap()["provider_reason"].clone();
        let expected = ["GOOGLE_CLOUD_TTS_KEY", "LIMIT=0", "do not cover sentence 1"][case];
        assert!(reason.as_str().unwrap().contains(expected), "{reason}");
        assert_eq!(m.counts(), (0, 4), "case {case}");
        assert_eq!(split_of(&a, &key).0, Value::Null);
        assert_eq!((usage(&a, &key), reserved(&a)), ((0, 0), before));
        for body in m.bodies.lock().unwrap().iter() {
            assert_eq!(
                (&body["model"], &body["voice"]),
                (&json!(model), &json!(voice))
            );
        }
    }
}
#[tokio::test]
async fn kokoro_uses_michael_unless_the_upload_specifies_a_voice() {
    for (voice, expected) in [(None, "am_michael"), (Some("af_heart"), "af_heart")] {
        let (m, url) = mock().await;
        let dir = tempfile::tempdir().unwrap();
        let a = narrator(dir.path(), &url, |_| {});
        let mut options = vec![("provider", "deepinfra-kokoro")];
        if let Some(name) = voice {
            options.push(("voice", name));
        }
        let key = story(&a, &options).await;
        a.process(&key).await.unwrap();
        assert_eq!(m.counts(), (0, 4));
        for request in m.bodies.lock().unwrap().iter() {
            assert_eq!(request["voice"], expected);
        }
    }
}
#[tokio::test]
async fn auto_spends_the_allowance_on_a_prefix_then_switches_once() {
    // (sentences the allowance covers exactly, characters short)
    for (k, short) in [(1, 0), (2, 0), (3, 0), (3, 1), (4, 1)] {
        let (m, url) = mock().await;
        let dir = tempfile::tempdir().unwrap();
        let a = narrator(dir.path(), &url, |_| {});
        let key = story(&a, &[]).await;
        let cover = prefix(&a, &key, k);
        spend(&a, 950_000 - cover + short);
        a.process(&key).await.unwrap();
        // One character short of a sentence moves the split before it.
        let split = k - short as usize;
        let all = texts(&a, &key);
        assert_eq!(m.inputs(true), all[..split], "case {k} {short}");
        assert_eq!(m.inputs(false), all[split..], "case {k} {short}");
        assert_eq!(usage(&a, &key), (prefix(&a, &key, split), split as u64));
        assert!(reserved(&a) <= 950_000);
        let source = "tts:google-chirp3+deepinfra-kokoro";
        assert_eq!(
            narrator_of(&a, &key),
            ("google-chirp3".into(), "auto".into(), source.into())
        );
        let (fallback, from, reason) = split_of(&a, &key);
        assert_eq!((fallback, from), (json!("deepinfra-kokoro"), json!(split)));
        assert!(
            reason.ends_with(&format!("do not cover sentence {}", split + 1)),
            "{reason}"
        );
        assert_eq!(duration(&a, &key).await, (json!(source), json!(1000)));
    }
}
#[tokio::test]
async fn auto_switches_once_when_google_refuses_during_narration() {
    // Admission passes exactly. The retry after a 503 no longer fits.
    let (m, url) = mock().await;
    let dir = tempfile::tempdir().unwrap();
    let a = narrator(dir.path(), &url, |_| {});
    let key = story(&a, &[]).await;
    spend(&a, 950_000 - needed(&a, &key));
    m.script(&[Reply::Status(503)]);
    a.process(&key).await.unwrap();
    let (provider, _, source) = narrator_of(&a, &key);
    let (_, from, reason) = split_of(&a, &key);
    let split = from.as_u64().unwrap_or(0) as usize;
    assert!(reason.contains("monthly limit was reached"), "{reason}");
    assert!(split < 4);
    if split == 0 {
        assert_eq!(
            (provider.as_str(), source.as_str()),
            ("deepinfra-kokoro", "tts:deepinfra-kokoro")
        );
    } else {
        assert_eq!(source, "tts:google-chirp3+deepinfra-kokoro");
    }
    let (google, deepinfra) = m.counts();
    assert_eq!((usage(&a, &key).1, google), (4, 4));
    assert_eq!(reserved(&a), 950_000);
    // The fallback voices the split sentence and everything after it, nothing before.
    assert_eq!(deepinfra, 4 - split as u64);
    assert_eq!(m.inputs(false), texts(&a, &key)[split..]);
    assert_eq!(duration(&a, &key).await.1, 1000);

    // A quota error that outlasts the backoff switches at that sentence.
    let (m, url) = mock().await;
    let dir = tempfile::tempdir().unwrap();
    let a = narrator(dir.path(), &url, |_| {});
    let key = story(&a, &[]).await;
    m.fail.lock().unwrap().push(("google", "Three", 429));
    a.process(&key).await.unwrap();
    let (fallback, from, reason) = split_of(&a, &key);
    assert_eq!((fallback, from), (json!("deepinfra-kokoro"), json!(2)));
    assert!(
        reason.contains("HTTP 429") && reason.contains("sentence 3"),
        "{reason}"
    );
    let (google, _) = m.counts();
    // Sentence 2 tried four times. Sentence 3 may already have been sent, then left unused.
    assert!((6..=7).contains(&google), "{google}");
    assert_eq!(usage(&a, &key).1, google);
    // Retries open fresh connections: the client never reuses or resends one itself.
    assert_eq!(m.peers.lock().unwrap().len() as u64, google);
    assert_eq!(m.inputs(false), texts(&a, &key)[2..]);
    assert_eq!(
        duration(&a, &key).await,
        (json!("tts:google-chirp3+deepinfra-kokoro"), json!(1000))
    );
}
#[tokio::test]
async fn auto_rejections_fail_and_retries_reuse_the_paid_prefix() {
    // HTTP 400 is not a quota problem: the job fails and nothing falls back.
    let (m, url) = mock().await;
    let dir = tempfile::tempdir().unwrap();
    let a = narrator(dir.path(), &url, |_| {});
    let key = story(&a, &[]).await;
    m.fail.lock().unwrap().push(("google", "Three", 400));
    let err = a.process(&key).await.unwrap_err().to_string();
    assert!(err.contains("HTTP 400"), "{err}");
    assert_eq!(m.counts(), (4, 0));
    assert_eq!(
        split_of(&a, &key),
        (Value::Null, Value::Null, String::new())
    );
    assert_eq!(narrator_of(&a, &key).2, "tts:google-chirp3");
    let paid = usage(&a, &key);
    assert_eq!(paid.1, 4);
    // Retried without Google: the narrated prefix is kept, never bought again.
    drop(a);
    let a = narrator(dir.path(), &url, |t| t.google_key = None);
    a.process(&key).await.unwrap();
    assert_eq!(m.counts(), (4, 2));
    assert_eq!(usage(&a, &key), paid);
    let (fallback, from, reason) = split_of(&a, &key);
    assert_eq!((fallback, from), (json!("deepinfra-kokoro"), json!(2)));
    assert!(reason.contains("GOOGLE_CLOUD_TTS_KEY"), "{reason}");

    // A saved split survives a failed fallback, a restart and a new month's allowance.
    let (m, url) = mock().await;
    let dir = tempfile::tempdir().unwrap();
    let a = narrator(dir.path(), &url, |_| {});
    let key = story(&a, &[]).await;
    m.fail.lock().unwrap().push(("google", "Three", 429));
    m.fail.lock().unwrap().push(("deepinfra", "Four", 500));
    let err = a.process(&key).await.unwrap_err().to_string();
    assert!(err.contains("HTTP 500"), "{err}");
    assert_eq!(split_of(&a, &key).1, json!(2));
    let (google, _) = m.counts();
    let paid = usage(&a, &key);
    drop(a);
    m.fail.lock().unwrap().clear();
    // Even with a different fallback configured, the book keeps its saved narrator.
    let a = narrator(dir.path(), &url, |t| {
        t.fallback = "deepinfra-orpheus".into()
    });
    a.process(&key).await.unwrap();
    assert_eq!(m.counts().0, google);
    assert_eq!(usage(&a, &key), paid);
    let kokoro = |b: &Value| b["model"].is_null() || b["model"] == "hexgrad/Kokoro-82M";
    assert!(m.bodies.lock().unwrap().iter().all(kokoro));
    assert_eq!(split_of(&a, &key).0, json!("deepinfra-kokoro"));
    assert_eq!(duration(&a, &key).await.1, 1000);
}
#[tokio::test]
async fn explicit_google_is_capped_and_never_falls_back() {
    let voice = "en-US-Chirp3-HD-Charon";
    for case in 0..5 {
        let (m, url) = mock().await;
        let dir = tempfile::tempdir().unwrap();
        let a = narrator(dir.path(), &url, |t| match case {
            0 => t.google_limit = 0,
            1 => t.google_key = None,
            _ => {}
        });
        let key = story(&a, &[("provider", "google-chirp3"), ("voice", voice)]).await;
        let need = needed(&a, &key);
        match case {
            2 => spend(&a, 950_000 - need + 1),
            3 => {
                spend(&a, 950_000 - need);
                m.script(&[Reply::Status(503)]);
            }
            4 => m.fail.lock().unwrap().push(("google", "Three", 429)),
            _ => {}
        }
        let before = reserved(&a);
        let err = a.process(&key).await.unwrap_err().to_string();
        let expected = [
            "GOOGLE_TTS_MONTHLY_LIMIT=0",
            "configure GOOGLE_CLOUD_TTS_KEY",
            "but only 949999 remain",
            "monthly limit was reached",
            "HTTP 429",
        ][case];
        let expected = expected.replace("949999", &(need - 1).to_string());
        assert!(err.contains(&expected), "case {case}: {err}");
        assert_eq!(
            narrator_of(&a, &key),
            (
                "google-chirp3".into(),
                "google-chirp3".into(),
                "tts:google-chirp3".into()
            )
        );
        let (google, deepinfra) = m.counts();
        assert_eq!((usage(&a, &key).1, deepinfra), (google, 0));
        if case < 3 {
            assert_eq!((google, reserved(&a)), (0, before));
        }
        assert!(reserved(&a) <= 950_000);
        assert_eq!(split_of(&a, &key).0, Value::Null);
        for body in m.bodies.lock().unwrap().iter() {
            assert_eq!(body["voice"]["name"], voice);
        }
    }
    // A stored voice of another Google SKU is refused before anything is reserved.
    let (m, url) = mock().await;
    let dir = tempfile::tempdir().unwrap();
    let a = narrator(dir.path(), &url, |_| {});
    let key = story(&a, &[("provider", "google-chirp3"), ("voice", voice)]).await;
    a.db()
        .run(
            "UPDATE books SET data=json_set(data,'$.voice','en-US-Studio-O') WHERE id=?",
            &[&key],
        )
        .unwrap();
    let err = a.process(&key).await.unwrap_err().to_string();
    assert!(err.contains("en-US-Chirp3-HD"), "{err}");
    assert_eq!((m.counts(), usage(&a, &key)), ((0, 0), (0, 0)));
}
#[tokio::test]
async fn timeouts_and_retries_are_reserved_and_checkpoints_survive_restart() {
    let (m, url) = mock().await;
    let dir = tempfile::tempdir().unwrap();
    let a = narrator(dir.path(), &url, |_| {});
    // A request that times out may still be billed: its retry is reserved again.
    let key = story(&a, &[]).await;
    let need = needed(&a, &key);
    m.script(&[Reply::Stall]);
    a.process(&key).await.unwrap();
    assert_eq!(m.counts(), (5, 0));
    let retried = a
        .db()
        .one(
            "SELECT DISTINCT chars FROM google_tts_usage WHERE book_id=? AND attempt=1",
            &[&key],
        )
        .unwrap()
        .as_u64()
        .unwrap();
    assert_eq!(usage(&a, &key), (need + retried, 5));
    // A rejected request fails the job but keeps Google and the finished checkpoints.
    let key = story(&a, &[]).await;
    let need = needed(&a, &key);
    m.script(&[Reply::Status(400)]);
    let err = a.process(&key).await.unwrap_err().to_string();
    assert!(err.contains("HTTP 400"), "{err}");
    assert_eq!(narrator_of(&a, &key).0, "google-chirp3");
    assert_eq!(usage(&a, &key), (need, 4));
    let rest = tts::needed(
        &manifest(&a, &key),
        &a.dir(&key).join("scratch/google-chirp3"),
    );
    assert!(rest > 0 && rest < need);
    drop(a);
    let a = narrator(dir.path(), &url, |_| {});
    a.process(&key).await.unwrap();
    assert_eq!(m.counts(), (10, 0));
    assert_eq!(usage(&a, &key), (need + rest, 5));
    assert_eq!(narrator_of(&a, &key).2, "tts:google-chirp3");
}
#[tokio::test]
async fn uploads_validate_provider_and_voice() {
    let (_dir, a) = service();
    for fields in [
        &[("voice", "af_bella")][..],
        &[("provider", "auto"), ("voice", "af_bella")],
        &[("provider", "google")],
    ] {
        let r = upload(&a, fields, 400).await;
        assert!(r["error"].is_string(), "{r}");
    }
    let r = upload(&a, &[("provider", "auto"), ("voice", "x")], 400).await;
    assert!(r["error"].as_str().unwrap().contains("custom voice"));
    for voice in [
        "en-US-Studio-O",
        "en-US-Neural2-A",
        "en-GB-Chirp3-HD-Charon",
        "en-US-Chirp-HD-F",
        "en-US-Chirp3-HD-",
        "en-US-Chirp3-HD-Charon-2",
        "en-us-chirp3-hd-charon",
    ] {
        let r = upload(&a, &[("provider", "google-chirp3"), ("voice", voice)], 400).await;
        assert!(
            r["error"].as_str().unwrap().contains("Chirp3-HD"),
            "{voice}: {r}"
        );
    }
    story(
        &a,
        &[
            ("provider", "google-chirp3"),
            ("voice", "en-US-Chirp3-HD-Zubenelgenubi"),
        ],
    )
    .await;
    let key = story(
        &a,
        &[("provider", "deepinfra-kokoro"), ("voice", " af_bella ")],
    )
    .await;
    let b = a.db().book(&key).unwrap();
    assert_eq!(
        (&b["provider"], &b["requested_provider"], &b["voice"]),
        (
            &json!("deepinfra-kokoro"),
            &json!("deepinfra-kokoro"),
            &json!("af_bella")
        )
    );
    let key = story(&a, &[("provider", "auto"), ("voice", " ")]).await;
    assert_eq!(narrator_of(&a, &key).1, "auto");
    let dir = tempfile::tempdir().unwrap();
    let mut t = offline();
    t.default_provider = "deepinfra-orpheus".into();
    let a = Service::new(dir.path().into(), dir.path().into(), true, t).unwrap();
    let key = story(&a, &[("voice", "leah")]).await;
    assert_eq!(narrator_of(&a, &key).0, "deepinfra-orpheus");
}

mod pipeline;
