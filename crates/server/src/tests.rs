use super::*;
use axum::{body::to_bytes, http::Request};
use cadence_pipeline::{Synthesizer, TimedWord, Transcriber};
use tower::ServiceExt;

pub(super) struct Engines {
    pub synth: Box<dyn Synthesizer + Send + std::marker::Sync>,
    pub transcriber: Box<dyn Transcriber + Send + std::marker::Sync>,
}

fn open(dir: &Path) -> App {
    let models = ModelConfig {
        models_dir: dir.join("models"),
        kokoro_model: "quantized".into(),
        whisper_model: "small.en".into(),
        whisper_bin: dir.join("whisper-cli"),
        threads: 1,
    };
    Service::new(dir.into(), dir.into(), true, models).unwrap()
}
fn service() -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let a = open(dir.path());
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
    assert_eq!(b["provider"], LOCAL_KOKORO_PROVIDER);
    assert_eq!(b["voice"], DEFAULT_VOICE);
    assert_eq!(b["audio_source"], AUDIO_SOURCE_KOKORO);
    assert_eq!(b["processing_location"], "server");
    assert_no_routing_fields(&b);
    let cache = a.dir(&key).join("scratch/kokoro-v1/quantized/am_michael");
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
    let x = cadence_pipeline::extract(d, "epub").unwrap();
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
        let r = cadence_pipeline::extract(d, "pdf");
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
    let cache = scratch.join("whisper/small.en");
    fs::create_dir_all(&cache).unwrap();
    let transcript = json!({"words":[
        {"word":"intro","start":0},{"word":"a","start":0.5},{"word":"morning","start":1},
        {"word":"in","start":1.5},{"word":"June","start":2},{"word":"Blue","start":3},{"word":"sky","start":4}
    ]});
    fs::write(cache.join("0.json"), transcript.to_string()).unwrap();
    run_worker(&a, &key, "READY").await;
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
    let a = open(dir.path());
    assert_eq!(a.db().book(&key).unwrap()["status"], "QUEUED");
}

fn assert_no_routing_fields(book: &Value) {
    for field in [
        "requested_provider",
        "fallback_provider",
        "fallback_from_sentence",
        "provider_reason",
    ] {
        assert!(book.get(field).is_none(), "{field} in {book}");
    }
}

async fn run_worker(a: &App, key: &str, expected: &str) {
    let worker = tokio::spawn(a.clone().worker());
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let b = a.db().book(key).unwrap();
            if matches!(b["status"].as_str(), Some("READY" | "FAILED")) {
                assert_eq!(b["status"], expected, "{b}");
                if expected != "READY"
                    || !a.dir(key).join("scratch").exists()
                        && !a.dir(key).join("companion").exists()
                {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    worker.abort();
    let _ = worker.await;
}

mod pipeline;
mod publish;

async fn post_json(a: &App, path: &str, body: Value, code: u16) -> Value {
    call(a, "POST", path, body.to_string(), JSON, code).await
}

async fn upload_file(a: &App, role: &str, name: &str, bytes: &[u8]) -> String {
    let session = post_json(
        a,
        "uploads",
        json!({
            "file_role": role, "filename": name, "total_size_bytes": bytes.len()
        }),
        200,
    )
    .await;
    assert_eq!(session["chunk_size_bytes"], CHUNK);
    let id = session["upload_id"].as_str().unwrap();
    for (n, chunk) in bytes.chunks(CHUNK as usize).enumerate() {
        call(
            a,
            "PUT",
            &format!("uploads/{id}/chunks/{n}"),
            chunk.to_vec(),
            JSON,
            204,
        )
        .await;
    }
    id.into()
}

async fn asset_bytes(a: &App, key: &str, name: &str) -> Vec<u8> {
    let request = Request::get(format!("/api/v1/books/{key}/{name}"))
        .body(Body::empty())
        .unwrap();
    let response = router(a.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    to_bytes(response.into_body(), 5_000_000)
        .await
        .unwrap()
        .to_vec()
}

#[tokio::test]
async fn health_reports_only_local_processing() {
    use cadence_pipeline::models::{MICHAEL, QUANTIZED, SMALL_EN, TOKENIZER};
    let (_dir, a) = service();
    book(&a).await;
    let h = call(&a, "GET", "health", "", JSON, 200).await;
    assert_eq!(h.as_object().unwrap().len(), 5);
    assert_eq!(h["database"], "ok");
    assert_eq!(h["active_jobs"], 1);
    assert!(h["free_bytes"].as_u64().unwrap() <= h["total_bytes"].as_u64().unwrap());
    let missing = &h["processing"]["missing"];
    assert_eq!(missing.as_array().unwrap().len(), 5);
    assert_eq!(missing[0], TOKENIZER.path);
    assert_eq!(missing[1], MICHAEL.path);
    assert_eq!(missing[2], QUANTIZED.path);
    assert_eq!(missing[3], SMALL_EN.path);
    assert!(missing[4].as_str().unwrap().contains("whisper-cli"));
    assert_eq!(
        h["processing"],
        json!({
            "location": "server", "narration_engine": "kokoro-82m", "narration_voice": "am_michael",
            "kokoro_model":"quantized", "kokoro_ready":false, "whisper_model":"small.en",
            "whisper_ready":false, "whisper_cli_ready":false, "models_dir":a.models.models_dir,
            "missing":missing, "corrupt":[]
        })
    );
    fs::create_dir_all(a.models.models_dir.join("whisper")).unwrap();
    fs::write(a.models.models_dir.join(SMALL_EN.path), "incomplete").unwrap();
    fs::copy("/bin/true", &a.models.whisper_bin).unwrap();
    let h = call(&a, "GET", "health", "", JSON, 200).await;
    assert_eq!(h["processing"]["corrupt"], json!([SMALL_EN.path]));
    assert_eq!(h["processing"]["whisper_cli_ready"], true);
    assert_eq!(h["processing"]["whisper_ready"], false);
}

#[tokio::test]
#[ignore = "requires installed Kokoro, Whisper weights and whisper-cli"]
async fn installed_models_are_ready_and_process_both_routes() {
    let (_dir, mut a) = service();
    Arc::get_mut(&mut a).unwrap().models = ModelConfig::from_env().unwrap();
    let h = call(&a, "GET", "health", "", JSON, 200).await;
    let processing = &h["processing"];
    for flag in ["kokoro_ready", "whisper_ready", "whisper_cli_ready"] {
        assert_eq!(processing[flag], true, "{h}");
    }
    assert_eq!(processing["missing"], json!([]));
    assert_eq!(processing["corrupt"], json!([]));
    let story =
        b"The lighthouse stood on a hill above the ocean. The sun was warm and the sky was blue.";
    let mut files = vec![("book", "story.txt", story.as_slice())];
    let (mime, body) = form(&[], &files);
    let result = call(&a, "POST", "books", body, &mime, 202).await;
    let key = result["book_id"].as_str().unwrap();
    run_worker(&a, key, "READY").await;
    let audio = asset_bytes(&a, key, "audio").await;
    files.push(("audio", "story.m4a", &audio));
    let (mime, body) = form(&[], &files);
    let result = call(&a, "POST", "books", body, &mime, 202).await;
    let paired = result["book_id"].as_str().unwrap();
    run_worker(&a, paired, "READY").await;
    for (id, source) in [(key, AUDIO_SOURCE_KOKORO), (paired, AUDIO_SOURCE_HUMAN)] {
        let bundle = cadence_pipeline::validate_bundle(&a.dir(id), "txt").unwrap();
        assert_eq!(bundle.manifest.audio_source, source);
        assert_eq!(bundle.manifest.sentences.len(), 2);
        assert!(bundle.manifest.sentences[1].start_ms > 0);
    }
}

#[tokio::test]
async fn both_upload_paths_validate_provider_voice_and_companions() {
    let (_dir, a) = service();
    let book = upload_file(&a, "book", "test.markdown", b"A book.").await;
    let audio = upload_file(&a, "audio", "test.mp3", b"companion").await;
    let complete = format!("uploads/{book}/complete");
    let files = [
        ("book", "test.txt", b"A book.".as_slice()),
        ("audio", "test.mp3", b"companion"),
    ];
    for provider in [
        "auto",
        "google-chirp3",
        "deepinfra-kokoro",
        "deepinfra-orpheus",
        "other",
    ] {
        let (mime, body) = form(&[("provider", provider)], &files[..1]);
        for result in [
            call(&a, "POST", "books", body, &mime, 400).await,
            post_json(&a, &complete, json!({"provider":provider}), 400).await,
        ] {
            let err = result["error"].as_str().unwrap();
            assert!(err.contains("cloud providers were removed") && err.contains("local Kokoro"));
        }
    }
    for voice in ["../escape", "Upper", "a b", " ", "é", &"a".repeat(65)] {
        let (mime, body) = form(&[("voice", voice)], &files[..1]);
        call(&a, "POST", "books", body, &mime, 400).await;
        post_json(&a, &complete, json!({"voice":voice}), 400).await;
    }
    let (mime, body) = form(&[("voice", DEFAULT_VOICE)], &files);
    call(&a, "POST", "books", body, &mime, 400).await;
    post_json(
        &a,
        &complete,
        json!({"voice":DEFAULT_VOICE,"audio_id":audio}),
        400,
    )
    .await;
    assert!(a.db().books("").unwrap().is_empty());
    let voice = "a-1_".repeat(16);
    let result = post_json(
        &a,
        &complete,
        json!({"provider":"kokoro","voice":voice}),
        202,
    )
    .await;
    let b = a.db().book(result["book_id"].as_str().unwrap()).unwrap();
    assert_eq!(b["format"], "md");
    assert_eq!(b["voice"], voice);
    assert_no_routing_fields(&b);
    let (mime, body) = form(&[("voice", "af_heart")], &files[..1]);
    let result = call(&a, "POST", "books", body, &mime, 202).await;
    assert_eq!(
        a.db().book(result["book_id"].as_str().unwrap()).unwrap()["voice"],
        "af_heart"
    );
}

#[tokio::test]
async fn session_role_limits() {
    let (_dir, a) = service();
    for (role, name, limit) in [
        ("cover", "art.jpeg", 20_000_000),
        ("rendered", "book.html", 50_000_000),
        ("manifest", "reader.json", 100_000_000),
        ("timeline", "watch.json", 100_000_000),
    ] {
        for (size, code) in [(limit, 200), (limit + 1, 400), (0, 400)] {
            post_json(
                &a,
                "uploads",
                json!({"filename":name, "file_role":role, "total_size_bytes":size}),
                code,
            )
            .await;
        }
    }
    for role in UPLOAD_ROLES {
        post_json(
            &a,
            "uploads",
            json!({"filename":"bad.bin", "file_role":role, "total_size_bytes":1}),
            400,
        )
        .await;
    }
}

#[tokio::test]
async fn expiration_removes_only_expired_sessions() {
    let (_dir, a) = service();
    let stale = upload_file(&a, "book", "old.txt", b"one").await;
    let live = upload_file(&a, "book", "new.txt", b"two").await;
    a.db()
        .run(
            "UPDATE upload_sessions SET expires_at=unixepoch()-1 WHERE id=?",
            &[&stale],
        )
        .unwrap();
    post_json(&a, &format!("uploads/{stale}/complete"), json!({}), 404).await;
    call(
        &a,
        "PUT",
        &format!("uploads/{stale}/chunks/0"),
        "new",
        JSON,
        404,
    )
    .await;
    upload::expire(&a).await;
    assert!(!a.root.join("uploads").join(&stale).exists());
    assert_eq!(
        a.db()
            .one("SELECT count(*) FROM upload_sessions", &[])
            .unwrap(),
        1
    );
    post_json(&a, &format!("uploads/{live}/complete"), json!({}), 202).await;
}

fn legacy(a: &App, key: &str, provider: &str, voice: &str, source: &str) {
    let patch = json!({
        "provider":provider, "requested_provider":"auto", "voice":voice, "audio_source":source,
        "provider_reason":"legacy", "fallback_provider":"deepinfra-orpheus", "fallback_from_sentence":1,
        "processing_location":null
    });
    a.db()
        .run(
            "UPDATE books SET data=json_patch(data,?) WHERE id=?",
            &[&patch.to_string(), key],
        )
        .unwrap();
}

#[tokio::test]
async fn legacy_ready_book_survives_reopen_with_original_audio_and_metadata() {
    let (dir, mut a) = service();
    pipeline::Speech::install(&mut a);
    let key = book(&a).await;
    run_worker(&a, &key, "READY").await;
    let source = "tts:deepinfra-kokoro+deepinfra-orpheus";
    legacy(&a, &key, "deepinfra-kokoro", "af_heart", source);
    let manifest = a.dir(&key).join("manifest.json");
    let mut m: Manifest = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    m.audio_source = source.into();
    fs::write(manifest, serde_json::to_vec(&m).unwrap()).unwrap();
    let audio = asset_bytes(&a, &key, "audio").await;
    let html = asset_bytes(&a, &key, "rendered").await;
    let original = a.db().book(&key).unwrap();
    a.db().run("DROP TABLE published_imports", &[]).unwrap();
    a.db()
        .run(
            "CREATE TABLE google_tts_usage(id INTEGER PRIMARY KEY, month TEXT)",
            &[],
        )
        .unwrap();
    drop(a);

    let a = open(dir.path());
    let b = a.db().book(&key).unwrap();
    assert_eq!(b, original);
    assert_eq!(b["status"], "READY");
    assert_eq!(b["readable"], true);
    assert_eq!(b["fallback_provider"], "deepinfra-orpheus");
    assert_eq!(asset_bytes(&a, &key, "audio").await, audio);
    assert_eq!(asset_bytes(&a, &key, "rendered").await, html);
    assert_eq!(
        asset_bytes(&a, &key, "manifest").await,
        serde_json::to_vec(&m).unwrap()
    );
    assert!(a.db().published_book(&id()).unwrap().is_none());
}

#[tokio::test]
async fn legacy_failed_jobs_discard_hosted_checkpoints_and_keep_only_valid_kokoro_voices() {
    for (provider, old_voice, expected) in [
        ("google-chirp3", "legacy", DEFAULT_VOICE),
        ("auto", "af_bella", DEFAULT_VOICE),
        ("deepinfra-kokoro", "af_heart", "af_heart"),
        ("deepinfra-kokoro", "bad/name", DEFAULT_VOICE),
        ("deepinfra-orpheus", "tara", DEFAULT_VOICE),
    ] {
        let (dir, a) = service();
        let key = book(&a).await;
        legacy(&a, &key, provider, old_voice, &format!("tts:{provider}"));
        a.db().run("UPDATE jobs SET status='FAILED'", &[]).unwrap();
        let cache = a.dir(&key).join("scratch").join(provider);
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("0.pcm"), vec![0; 48000]).unwrap();
        drop(a);

        let mut a = open(dir.path());
        let speech = pipeline::Speech::install(&mut a);
        call(&a, "POST", &format!("jobs/{key}/retry"), "", JSON, 202).await;
        run_worker(&a, &key, "READY").await;
        let b = a.db().book(&key).unwrap();
        assert_eq!(b["provider"], LOCAL_KOKORO_PROVIDER);
        assert_eq!(b["voice"], expected);
        assert_eq!(b["audio_source"], AUDIO_SOURCE_KOKORO);
        assert_eq!(b["processing_location"], "server");
        assert_eq!(b["duration_ms"], 1000);
        assert_no_routing_fields(&b);
        assert!(!cache.exists());
        let calls = speech.synthesis.lock().unwrap();
        assert_eq!(calls.len(), 4);
        assert!(calls.iter().all(|(_, voice)| voice == expected));
    }
}

#[tokio::test]
async fn legacy_companion_discards_unscoped_transcript_even_when_local_model_is_missing() {
    let (dir, a) = service();
    let audio = pipeline::media(&[
        "-f",
        "lavfi",
        "-i",
        "sine=duration=5",
        "-f",
        "mp3",
        "pipe:1",
    ]);
    let (mime, body) = form(
        &[],
        &[
            ("book", "book.txt", b"The lamps lit up."),
            ("audio", "recording.mp3", &audio),
        ],
    );
    let result = call(&a, "POST", "books", body, &mime, 202).await;
    let key = result["book_id"].as_str().unwrap();
    legacy(&a, key, "auto", "", AUDIO_SOURCE_HUMAN);
    let scratch = a.dir(key).join("scratch");
    fs::create_dir(&scratch).unwrap();
    fs::write(scratch.join("0.json"), "stale transcript").unwrap();
    run_worker(&a, key, "FAILED").await;
    let b = a.db().book(key).unwrap();
    assert_eq!(b["readable"], true);
    assert_eq!(b["audio_source"], AUDIO_SOURCE_HUMAN);
    assert!(
        b["error"]
            .as_str()
            .unwrap()
            .contains("cadence models install")
    );
    assert!(!scratch.join("0.json").exists());
    assert!(scratch.join("whisper/small.en").is_dir());
    assert!(a.dir(key).join("companion").exists());
    drop(a);
    let mut a = open(dir.path());
    let speech = pipeline::Speech::install(&mut a);
    call(&a, "POST", &format!("jobs/{key}/retry"), "", JSON, 202).await;
    run_worker(&a, key, "READY").await;
    assert_eq!(*speech.transcriptions.lock().unwrap(), 1);
    assert!(speech.synthesis.lock().unwrap().is_empty());
    assert_eq!(a.db().book(key).unwrap()["attempts"], 2);
}

#[tokio::test]
async fn missing_kokoro_keeps_early_reading_and_reuses_only_matching_checkpoints_on_retry() {
    let (dir, a) = service();
    let key = book(&a).await;
    let scratch = a.dir(&key).join("scratch/kokoro-v1");
    for (path, sentence) in [
        ("quantized/am_michael", 0),
        ("fp32/am_michael", 1),
        ("quantized/af_heart", 1),
    ] {
        let cache = scratch.join(path);
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join(format!("{sentence}.pcm")), vec![0; 24_000]).unwrap();
    }
    run_worker(&a, &key, "FAILED").await;
    let failed = a.db().book(&key).unwrap();
    assert!(
        failed["error"]
            .as_str()
            .unwrap()
            .contains("cadence models install")
    );
    assert_eq!(failed["readable"], true);
    assert_eq!(failed["progress_pct"], 28);
    assert!(scratch.join("quantized/am_michael/0.pcm").is_file());
    let manifest = call(&a, "GET", &format!("books/{key}/manifest"), "", JSON, 200).await;
    assert_eq!(manifest["sentences"][0]["text"], "Hello");
    assert_eq!(manifest["duration_ms"], 0);
    for asset in ["audio", "timeline"] {
        call(&a, "GET", &format!("books/{key}/{asset}"), "", JSON, 404).await;
    }
    drop(a);

    let mut a = open(dir.path());
    let speech = pipeline::Speech::install(&mut a);
    call(&a, "POST", &format!("jobs/{key}/retry"), "", JSON, 202).await;
    run_worker(&a, &key, "READY").await;
    let ready = a.db().book(&key).unwrap();
    assert_eq!(ready["duration_ms"], 1250);
    assert_eq!(ready["attempts"], 2);
    assert!(ready.get("error").is_none());
    assert_eq!(speech.synthesis.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn deleting_during_synthesis_stops_the_worker_and_preserves_the_tombstone() {
    struct Paused {
        started: Arc<tokio::sync::Notify>,
        resume: Mutex<std::sync::mpsc::Receiver<()>>,
    }
    impl Synthesizer for Paused {
        fn synthesize_pcm(&self, _: &str, _: &str) -> Result<Vec<u8>> {
            self.started.notify_one();
            self.resume
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))?;
            Ok(vec![0; 12000])
        }
    }
    let (_dir, mut a) = service();
    let (send, receive) = std::sync::mpsc::channel();
    let started = Arc::new(tokio::sync::Notify::new());
    Arc::get_mut(&mut a).unwrap().engines = Some(Engines {
        synth: Box::new(Paused {
            started: started.clone(),
            resume: Mutex::new(receive),
        }),
        transcriber: Box::new(pipeline::Speech::default()),
    });
    let key = book(&a).await;
    let worker = tokio::spawn(a.clone().worker());
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .unwrap();
    let before = a.db().book(&key).unwrap();
    assert_eq!(before["stage"], "Narrating");
    assert_eq!(before["progress_pct"], 10);
    call(&a, "DELETE", &format!("books/{key}"), "", JSON, 204).await;
    let mut changes = a.changes.subscribe();
    send.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), changes.changed())
        .await
        .unwrap()
        .unwrap();
    worker.abort();
    let _ = worker.await;
    assert!(!a.dir(&key).exists());
    assert!(a.stage(&key, "Mastering", 92).is_err());
    let job = a
        .db()
        .one(
            "SELECT json_array(status,last_error,progress_pct) FROM jobs WHERE book_id=?",
            &[&key],
        )
        .unwrap();
    assert_eq!(job, json!(["DELETED", null, 10]));
    let pull = post_json(&a, "sync", json!({"since_seq":0,"events":[]}), 200).await;
    assert_eq!(pull["new_seq"], 2);
    assert_eq!(pull["changes"][0]["id"], key);
    assert!(pull["changes"][0]["deleted_at"].is_string());
}
