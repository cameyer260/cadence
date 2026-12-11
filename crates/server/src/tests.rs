use super::*;
use axum::{body::to_bytes, http::Request};
use tower::ServiceExt;
fn service() -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let a = Service::new(dir.path().into(), dir.path().into(), true).unwrap();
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
    let scratch = a.dir(&key).join("scratch");
    fs::create_dir(&scratch).unwrap();
    for i in 0..4 {
        fs::write(
            scratch.join(format!("{i}.pcm")),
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
#[test]
fn pdf_boxes_and_scans() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    for text in ["A test page.", ""] {
        let stream = format!("BT /F1 16 Tf 20 100 Td ({text}) Tj ET");
        let mut pdf = "%PDF-1.4\n".to_owned();
        let mut offsets = vec![];
        for obj in [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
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
