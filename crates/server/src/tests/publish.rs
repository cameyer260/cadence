//! Finished PC jobs arrive over the same chunk API used by server jobs.
use super::*;
use sha2::{Digest, Sha256};

async fn publish(a: &App, request: &PublishRequest, code: u16) -> Value {
    post_json(a, "books/publish", json!(request), code).await
}

async fn upload_json(a: &App, role: &str, data: &Value) -> String {
    upload_file(
        a,
        role,
        &format!("{role}.json"),
        &serde_json::to_vec(data).unwrap(),
    )
    .await
}

fn chunk(a: &App, id: &str) -> PathBuf {
    a.root.join("uploads").join(id).join("0")
}

fn read_json(a: &App, id: &str) -> Value {
    serde_json::from_slice(&fs::read(chunk(a, id)).unwrap()).unwrap()
}

async fn prepare(a: &App, format: &str, human: bool) -> PublishRequest {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let source = match format {
        "epub" => pipeline::epub(dir),
        "pdf" => pdf_fixture("The lamps lit up. The tide rose quickly!"),
        "md" => b"# Lights\nThe lamps lit up.".to_vec(),
        "txt" => b"The lamps lit up. The tide rose quickly!".to_vec(),
        _ => unreachable!(),
    };
    fs::write(dir.join(format!("source.{format}")), &source).unwrap();
    let mut m = cadence_pipeline::extract(dir, format).unwrap().manifest;
    m.book_id = id();
    m.audio_source = if human {
        AUDIO_SOURCE_HUMAN
    } else {
        AUDIO_SOURCE_KOKORO
    }
    .into();
    let count = m.sentences.len() as u64;
    for s in &mut m.sentences {
        s.start_ms = s.id as u64 * 1000 / count;
    }
    m.finish(1000);
    let audio = dir.join("finished.m4a");
    pipeline::media(&[
        "-f",
        "lavfi",
        "-i",
        "sine=duration=1",
        "-c:a",
        "aac",
        audio.to_str().unwrap(),
    ]);
    let rendered_upload_id = if matches!(format, "md" | "txt") {
        Some(
            upload_file(
                a,
                "rendered",
                "rendered.html",
                &fs::read(dir.join("rendered.html")).unwrap(),
            )
            .await,
        )
    } else {
        None
    };
    PublishRequest {
        client_job_id: m.book_id.clone(),
        book_upload_id: upload_file(a, "book", &format!("Lights.{format}"), &source).await,
        audio_upload_id: upload_file(a, "audio", "finished.m4a", &fs::read(audio).unwrap()).await,
        manifest_upload_id: upload_json(a, "manifest", &json!(m)).await,
        timeline_upload_id: upload_json(a, "timeline", &make_timeline(&m)).await,
        rendered_upload_id,
        cover_upload_id: None,
        title: String::new(),
        author: "Pat Writer".into(),
        audio_source: m.audio_source,
        provider: if human { "" } else { LOCAL_KOKORO_PROVIDER }.into(),
        voice: if human { "" } else { DEFAULT_VOICE }.into(),
    }
}

fn assert_counts(a: &App, n: usize) {
    for table in ["books", "jobs", "published_imports", "sync_log"] {
        assert_eq!(
            a.db()
                .one(&format!("SELECT count(*) FROM {table}"), &[])
                .unwrap(),
            n,
            "{table}"
        );
    }
    assert_eq!(fs::read_dir(a.root.join("books")).unwrap().count(), n);
}

fn assert_sessions(a: &App, n: usize) {
    assert_eq!(
        a.db()
            .one("SELECT count(*) FROM upload_sessions", &[])
            .unwrap(),
        n
    );
    assert_eq!(fs::read_dir(a.root.join("uploads")).unwrap().count(), n);
}

#[tokio::test]
async fn ready_on_publish_with_new_ids_verified_assets_and_normalized_cover() {
    for format in ["md", "epub", "pdf", "txt"] {
        let (_dir, a) = service();
        let mut req = prepare(&a, format, format == "pdf").await;
        if format == "md" {
            req.title = "Override".into();
            let png = pipeline::media(&[
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=32x48",
                "-frames:v",
                "1",
                "-c:v",
                "png",
                "-f",
                "image2pipe",
                "pipe:1",
            ]);
            req.cover_upload_id = Some(upload_file(&a, "cover", "art.png", &png).await);
        }
        let source = fs::read(chunk(&a, &req.book_upload_id)).unwrap();
        let audio = fs::read(chunk(&a, &req.audio_upload_id)).unwrap();
        let mut manifest = read_json(&a, &req.manifest_upload_id);
        let mut timeline = read_json(&a, &req.timeline_upload_id);
        let result = publish(&a, &req, 201).await;
        let key = result["book_id"].as_str().unwrap();
        assert_ne!(key, req.client_job_id);
        assert_eq!(key.len(), 32);
        assert!(
            key.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_eq!(
            result,
            json!({"book_id":key, "already_published":false, "events":"/api/v1/events"})
        );
        let b = call(&a, "GET", &format!("books/{key}"), "", JSON, 200).await;
        assert_eq!(
            b["title"],
            if format == "md" { "Override" } else { "Lights" }
        );
        assert_eq!(b["author"], req.author);
        assert_eq!(b["format"], format);
        assert_eq!(b["client_job_id"], req.client_job_id);
        assert_eq!(b["processing_location"], "pc");
        assert_eq!(b["status"], "READY");
        assert_eq!(b["stage"], "Ready");
        assert_eq!(b["readable"], true);
        assert_eq!(b["progress_pct"], 100);
        assert_eq!(b["attempts"], 0);
        assert_eq!(b["duration_ms"], 1000);
        assert_eq!(b["audio_source"], req.audio_source);
        assert_eq!(b["voice"], req.voice);
        assert_eq!(b["provider"], req.provider);
        assert_no_routing_fields(&b);
        assert_eq!(
            b["sentence_count"],
            manifest["sentences"].as_array().unwrap().len()
        );
        assert_eq!(
            b["chapter_count"],
            manifest["chapters"].as_array().unwrap().len()
        );
        assert_eq!(b["chapters"], manifest["chapters"]);
        assert_eq!(b["audio_size_bytes"], audio.len());
        assert_eq!(b["source_size_bytes"], source.len());
        assert_eq!(b["source_sha256"], format!("{:x}", Sha256::digest(&source)));
        assert_eq!(asset_bytes(&a, key, "source").await, source);
        assert_eq!(asset_bytes(&a, key, "audio").await, audio);
        if format == "md" {
            assert!(
                asset_bytes(&a, key, "cover")
                    .await
                    .starts_with(&[0xff, 0xd8, 0xff])
            );
        }
        manifest["book_id"] = json!(key);
        timeline["book_id"] = json!(key);
        for (name, expected) in [("manifest", manifest), ("timeline", timeline)] {
            assert_eq!(
                call(&a, "GET", &format!("books/{key}/{name}"), "", JSON, 200).await,
                expected
            );
        }
        cadence_pipeline::validate_bundle(&a.dir(key), format).unwrap();
        assert_counts(&a, 1);
        assert_sessions(&a, 0);
        let sync = post_json(&a, "sync", json!({"since_seq":0,"events":[]}), 200).await;
        assert_eq!(sync["changes"], json!([{"id":key,"deleted_at":null}]));
    }
}

#[tokio::test]
async fn replay_after_concurrent_submit_restart_and_deletion() {
    let (dir, a) = service();
    let req = prepare(&a, "md", false).await;
    let body = serde_json::to_vec(&req).unwrap();
    let submit = || {
        router(a.clone()).oneshot(
            Request::post("/api/v1/books/publish")
                .header("content-type", JSON)
                .header("x-device-name", "pc")
                .body(Body::from(body.clone()))
                .unwrap(),
        )
    };
    let (first, second) = tokio::join!(submit(), submit());
    let mut responses = [first.unwrap(), second.unwrap()];
    responses.sort_by_key(|r| r.status());
    let [replay, created] = responses;
    assert_eq!(replay.status(), 200);
    assert_eq!(created.status(), 201);
    let created: Value =
        serde_json::from_slice(&to_bytes(created.into_body(), 1024).await.unwrap()).unwrap();
    let key = created["book_id"].as_str().unwrap();
    let expected = json!({"book_id":key, "already_published":true, "events":"/api/v1/events"});
    let replay: Value =
        serde_json::from_slice(&to_bytes(replay.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(replay, expected);
    assert_counts(&a, 1);
    assert_sessions(&a, 0);
    drop(a);

    let a = open(dir.path());
    assert_eq!(publish(&a, &req, 200).await, expected);
    let mut retry = prepare(&a, "md", false).await;
    retry.client_job_id.clone_from(&req.client_job_id);
    fs::remove_file(chunk(&a, &retry.audio_upload_id)).unwrap();
    assert_eq!(publish(&a, &retry, 200).await, expected);
    assert_sessions(&a, 0);
    assert_counts(&a, 1);

    // No untrusted path may reach recursive removal on replay.
    retry.book_upload_id = format!("../books/{key}");
    assert_eq!(publish(&a, &retry, 200).await, expected);
    assert!(a.dir(key).join("audio.m4a").is_file());
    call(&a, "DELETE", &format!("books/{key}"), "", JSON, 204).await;
    let rejected = publish(&a, &req, 400).await;
    assert!(rejected["error"].as_str().unwrap().contains("deleted"));
    assert!(a.db().books("").unwrap().is_empty());
    assert!(!a.dir(key).exists());
    assert_eq!(a.db().one("SELECT count(*) FROM sync_log", &[]).unwrap(), 2);
}

#[tokio::test]
async fn database_failure_rolls_back_the_book_keeps_sessions_and_allows_retry() {
    let (_dir, a) = service();
    let req = prepare(&a, "txt", false).await;
    a.db().run("CREATE TRIGGER fail_publish BEFORE INSERT ON sync_log BEGIN SELECT RAISE(ABORT, 'test rollback'); END", &[]).unwrap();
    let result = publish(&a, &req, 400).await;
    assert!(result["error"].as_str().unwrap().contains("test rollback"));
    assert_counts(&a, 0);
    assert_sessions(&a, 5);
    a.db().run("DROP TRIGGER fail_publish", &[]).unwrap();
    publish(&a, &req, 201).await;
    assert_counts(&a, 1);
    assert_sessions(&a, 0);
}

async fn rejects(a: &App, req: &PublishRequest, reason: &str) {
    let sessions = fs::read_dir(a.root.join("uploads")).unwrap().count();
    let result = publish(a, req, 400).await;
    assert!(
        result["error"].as_str().unwrap().contains(reason),
        "expected {reason}, got {result}"
    );
    assert_counts(a, 0);
    assert_sessions(a, sessions);
}

#[tokio::test]
async fn invalid_metadata_roles_and_missing_or_expired_parts_never_consume_the_job() {
    let (dir, a) = service();
    let req = prepare(&a, "md", false).await;
    for (field, bad, reason) in [
        ("client_job_id", "a".repeat(31), "client_job_id"),
        ("client_job_id", "0".repeat(33), "client_job_id"),
        ("client_job_id", "A".repeat(32), "client_job_id"),
        ("client_job_id", "g".repeat(32), "client_job_id"),
        ("title", "é".repeat(257), "title"),
        ("author", "a".repeat(513), "author"),
        ("provider", "auto".into(), "local Kokoro"),
        ("provider", "".into(), "expected kokoro"),
        ("voice", "".into(), "voice"),
        ("voice", "../outside".into(), "voice"),
        ("audio_source", "unknown".into(), "audio source"),
        ("audio_source", "human".into(), "voice"),
        (
            "manifest_upload_id",
            req.timeline_upload_id.clone(),
            "manifest session",
        ),
        (
            "audio_upload_id",
            req.book_upload_id.clone(),
            "audio session",
        ),
        (
            "book_upload_id",
            req.audio_upload_id.clone(),
            "book session",
        ),
        (
            "cover_upload_id",
            req.manifest_upload_id.clone(),
            "cover session",
        ),
        (
            "rendered_upload_id",
            req.timeline_upload_id.clone(),
            "rendered session",
        ),
        (
            "timeline_upload_id",
            req.manifest_upload_id.clone(),
            "timeline session",
        ),
    ] {
        let mut bad_req = json!(req);
        bad_req[field] = json!(bad);
        rejects(&a, &serde_json::from_value(bad_req).unwrap(), reason).await;
    }
    let mut bad = req.clone();
    bad.rendered_upload_id = None;
    rejects(&a, &bad, "rendered HTML").await;
    let mut bad = req.clone();
    bad.audio_upload_id = upload_file(&a, "audio", "wrong.m4b", b"bytes").await;
    rejects(&a, &bad, "M4A").await;
    bad.audio_upload_id = id();
    publish(&a, &bad, 404).await;
    let part = chunk(&a, &req.audio_upload_id);
    let bytes = fs::read(&part).unwrap();
    fs::write(&part, &bytes[..1]).unwrap();
    rejects(&a, &req, "invalid audio chunk").await;
    fs::remove_file(part).unwrap();
    rejects(&a, &req, "missing audio chunk").await;
    drop(a);

    let a = open(dir.path());
    call(
        &a,
        "PUT",
        &format!("uploads/{}/chunks/0", req.audio_upload_id),
        bytes,
        JSON,
        204,
    )
    .await;
    a.db()
        .run(
            "UPDATE upload_sessions SET expires_at=0 WHERE id=?",
            &[&req.timeline_upload_id],
        )
        .unwrap();
    publish(&a, &req, 404).await;
    assert_counts(&a, 0);
    let mut resumed = req.clone();
    resumed.timeline_upload_id =
        upload_json(&a, "timeline", &read_json(&a, &req.timeline_upload_id)).await;
    resumed.title = "é".repeat(256);
    resumed.author = "a".repeat(512);
    publish(&a, &resumed, 201).await;
    assert_counts(&a, 1);
}

#[tokio::test]
async fn malformed_or_inconsistent_bundles_are_rejected_before_publication() {
    let (_dir, a) = service();
    let req = prepare(&a, "epub", false).await;
    let manifest = read_json(&a, &req.manifest_upload_id);
    let timeline = read_json(&a, &req.timeline_upload_id);

    let mut bad = req.clone();
    bad.manifest_upload_id = upload_file(&a, "manifest", "bad.json", b"{").await;
    rejects(&a, &bad, "EOF").await;
    for (pointer, value, reason) in [
        ("/sentences/0/id", json!(4), "invalid sentence"),
        ("/chapters/0/sentence_end", json!(9999), "bounds"),
        ("/sentences/1/start_ms", json!(1), "invalid timing"),
        ("/format", json!("txt"), "format mismatch"),
        (
            "/sentences/0/anchor/epub/href",
            json!("sub/../escape.xhtml"),
            "unsafe",
        ),
        (
            "/sentences/0/anchor/epub/href",
            json!("%2e%2e%2fprivate"),
            "unsafe",
        ),
    ] {
        let mut changed = manifest.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        bad.manifest_upload_id = upload_json(&a, "manifest", &changed).await;
        rejects(&a, &bad, reason).await;
    }
    let mut bad = req.clone();
    for (pointer, value) in [
        ("/book_id", json!(id())),
        ("/sentences/0/end_ms", json!(999)),
        ("/sentences/0/text", json!("private text")),
    ] {
        let mut changed = timeline.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        bad.timeline_upload_id = upload_json(&a, "timeline", &changed).await;
        rejects(&a, &bad, "timeline does not match").await;
    }
    let mut m: Manifest = serde_json::from_value(manifest).unwrap();
    m.finish(5000);
    bad.manifest_upload_id = upload_json(&a, "manifest", &json!(m)).await;
    bad.timeline_upload_id = upload_json(&a, "timeline", &make_timeline(&m)).await;
    rejects(&a, &bad, "audio duration").await;

    let mut bad = req.clone();
    bad.audio_source = AUDIO_SOURCE_HUMAN.into();
    bad.voice.clear();
    rejects(&a, &bad, "audio source mismatch").await;
    let mut bad = req.clone();
    bad.cover_upload_id = Some(upload_file(&a, "cover", "cover.jpg", b"invalid image").await);
    rejects(&a, &bad, "JPEG or PNG").await;
    let mut bad = req.clone();
    bad.rendered_upload_id =
        Some(upload_file(&a, "rendered", "file.html", b"<p>unexpected</p>").await);
    rejects(&a, &bad, "rendered HTML").await;
    let mut bad = req.clone();
    bad.audio_upload_id = upload_file(&a, "audio", "audio.m4a", b"invalid audio").await;
    rejects(&a, &bad, "invalid audio").await;

    // Valid parts are still available after every rejection.
    publish(&a, &req, 201).await;
    assert_counts(&a, 1);
}
