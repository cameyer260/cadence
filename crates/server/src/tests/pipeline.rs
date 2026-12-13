//! The same short text goes through all four readers and both real job paths.
//! Only the remote speech services are substituted. Expected times are independent
//! of the published manifest and the server's alignment algorithm.
use super::*;
use axum::extract::Multipart;
use std::process::Command;

const LINES: [&str; 4] = [
    "The lamps lit up.",
    "Dr. Bell waited 2.5 hours.",
    "The tide rose quickly!",
    "Could we sail?",
];

pub(super) async fn whisper_fixture(
    State(mock): State<Arc<Mock>>,
    headers: HeaderMap,
    mut parts: Multipart,
) -> Json<Value> {
    assert_eq!(headers["authorization"], "Bearer fixture");
    let mut fields = std::collections::BTreeMap::new();
    let mut audio = None;
    while let Some(part) = parts.next_field().await.unwrap() {
        let name = part.name().unwrap().to_owned();
        if name == "file" {
            assert!(audio.is_none());
            assert_eq!(part.file_name(), Some("part.mp3"));
            audio = Some(part.bytes().await.unwrap().to_vec());
        } else {
            assert!(fields.insert(name, part.text().await.unwrap()).is_none());
        }
    }
    // No book text, file name or other metadata should accompany the audio.
    assert_eq!(fields.len(), 3);
    assert_eq!(fields["model"], "whisper-large-v3-turbo");
    assert_eq!(fields["response_format"], "verbose_json");
    assert_eq!(fields["timestamp_granularities[]"], "word");
    mock.transcriptions.lock().unwrap().push(audio.unwrap());
    // A spoken preface and a single substitution in sentence 3.
    let mut words = vec![json!({"word":"Introduction", "start":0.05})];
    for (base, line) in [
        (0.5, "The lamps lit up"),
        (1.35, "Dr Bell waited 2.5 hours"),
        (2.5, "The tide rose slowly"),
        (4.1, "Could we sail"),
    ] {
        for (j, word) in line.split_whitespace().enumerate() {
            words.push(json!({"word":word, "start":base+j as f64*0.15}));
        }
    }
    Json(json!({"words": words}))
}

fn epub(dir: &Path) -> Vec<u8> {
    fs::create_dir(dir.join("META-INF")).unwrap();
    for (name, text) in [
        (
            "META-INF/container.xml",
            r#"<container><rootfile full-path="book.opf"/></container>"#,
        ),
        (
            "book.opf",
            r#"<package><manifest><item id="b" href="b.xhtml"/><item id="a" href="a.xhtml"/></manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#,
        ),
        (
            "a.xhtml",
            "<body><p>The <strong>lamps</strong> lit up. Dr. Bell waited 2.5 hours.</p></body>",
        ),
        (
            "b.xhtml",
            "<body><p>The tide rose quickly! Could we sail?</p></body>",
        ),
    ] {
        fs::write(dir.join(name), text).unwrap();
    }
    assert!(
        Command::new("zip")
            .current_dir(dir)
            .args([
                "-q",
                "fixture.epub",
                "META-INF/container.xml",
                "book.opf",
                "b.xhtml",
                "a.xhtml"
            ])
            .status()
            .unwrap()
            .success()
    );
    fs::read(dir.join("fixture.epub")).unwrap()
}

fn media(args: &[&str]) -> Vec<u8> {
    let result = Command::new("ffmpeg")
        .args(["-v", "error"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}

async fn check_formats(paired: bool) {
    let root = tempfile::tempdir().unwrap();
    let recording = paired.then(|| {
        media(&[
            "-f",
            "lavfi",
            "-i",
            "sine=duration=5",
            "-f",
            "mp3",
            "pipe:1",
        ])
    });
    let text = LINES.join(" ");
    let sources = [
        ("epub", epub(root.path())),
        ("pdf", pdf_fixture(&text)),
        ("md", text.replace("lamps", "**lamps**").into_bytes()),
        ("txt", text.into_bytes()),
    ];
    for (ext, source) in sources {
        let (mock, url) = mock().await;
        let dir = tempfile::tempdir().unwrap();
        let app = narrator(dir.path(), &url, |t| {
            // The third sentence misses the remaining allowance by one byte.
            t.google_limit = LINES[..3].iter().map(|s| s.len() as u64).sum::<u64>() - 1;
            t.timeout = Duration::from_secs(3);
        });
        let name = format!("story.{ext}");
        let mut files = vec![("book", name.as_str(), source.as_slice())];
        if let Some(audio) = &recording {
            files.push(("audio", "reading.mp3", audio));
        }
        let (mime, body) = form(&[], &files);
        let reply = call(&app, "POST", "books", body, &mime, 202).await;
        let id = reply["book_id"].as_str().unwrap();
        let base = format!("books/{id}");
        let worker = tokio::spawn(app.clone().worker());
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let b = app.db().book(id).unwrap();
                match b["status"].as_str() {
                    Some("READY") => break,
                    Some("FAILED") => panic!("{name}: {}", b["error"]),
                    _ => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        })
        .await
        .unwrap();
        worker.abort();
        let book = call(&app, "GET", &base, "", JSON, 200).await;
        let manifest = call(&app, "GET", &format!("{base}/manifest"), "", JSON, 200).await;
        let watch = call(&app, "GET", &format!("{base}/timeline"), "", JSON, 200).await;
        let path = app.dir(id);
        assert_eq!(
            fs::read(path.join(format!("source.{ext}"))).unwrap(),
            source
        );
        assert!(!path.join("scratch").exists() && !path.join("companion").exists());
        assert_eq!(
            manifest["sentences"].as_array().unwrap().len(),
            4,
            "{name}: {manifest}"
        );
        assert_eq!(manifest["audio_source"], book["audio_source"]);
        assert_eq!(watch["chapters"], manifest["chapters"]);
        assert_eq!(watch["duration_ms"], book["duration_ms"]);
        assert_eq!(watch["sentences"].as_array().unwrap().len(), 4);
        let times = if paired {
            assert_eq!(mock.counts(), (0, 0));
            assert_eq!(book["audio_source"], "human");
            let data = mock.transcriptions.lock().unwrap();
            assert_eq!(data.len(), 1);
            let chunk = dir.path().join("transmitted.mp3");
            fs::write(&chunk, &data[0]).unwrap();
            let pcm = media(&["-i", chunk.to_str().unwrap(), "-f", "s16le", "pipe:1"]);
            assert!((157000..165000).contains(&pcm.len()));
            [500, 1350, 2500, 4100]
        } else {
            assert_eq!(mock.counts(), (2, 2));
            assert_eq!(book["fallback_from_sentence"], 2);
            assert!(mock.transcriptions.lock().unwrap().is_empty());
            for (google, expected) in [(true, &LINES[..2]), (false, &LINES[2..])] {
                let mut got = mock.inputs(google);
                let mut expected = expected.to_vec();
                got.sort();
                expected.sort();
                assert_eq!(got, expected);
            }
            [0, 250, 500, 750]
        };
        for (i, expected) in LINES.iter().enumerate() {
            let full = &manifest["sentences"][i];
            let slim = &watch["sentences"][i];
            assert_eq!(full["text"], *expected, "{name} sentence {i}");
            assert_eq!(full["id"], i);
            assert_eq!(full["start_ms"], times[i]);
            assert_eq!(
                full["end_ms"],
                times
                    .get(i + 1)
                    .copied()
                    .map(Value::from)
                    .unwrap_or(book["duration_ms"].clone())
            );
            for field in ["id", "chapter_index", "start_ms", "end_ms"] {
                assert_eq!(full[field], slim[field]);
            }
            assert_eq!(slim["text"], "");
            assert!(slim.get("anchor").is_none());
            match ext {
                "epub" => {
                    assert_eq!(full["chapter_index"], i / 2);
                    assert_eq!(full["anchor"]["epub"]["quote"]["exact"], *expected);
                }
                "pdf" => assert_eq!(full["anchor"]["pdf"]["page_number"], 1),
                _ => assert!(
                    fs::read_to_string(path.join("rendered.html"))
                        .unwrap()
                        .contains(&format!("id=\"s{i}\""))
                ),
            }
        }
        // Optional handoff to scripts/check-timelines.sh. Only these generated
        // books and the API's JSON responses leave the per-book temp directory.
        if let Some(dir) = std::env::var_os("CADENCE_TEST_TIMELINES") {
            let mode = if paired { "paired" } else { "automatic" };
            fs::write(
                Path::new(&dir).join(format!("{mode}-{ext}.json")),
                serde_json::to_vec(
                    &json!({"book":book,"reader":manifest,"watch":watch, "expected":times}),
                )
                .unwrap(),
            )
            .unwrap();
        }
        let out = path.join("audio.m4a");
        assert_eq!(book["audio_size_bytes"], out.metadata().unwrap().len());
        let decoded = media(&["-i", out.to_str().unwrap(), "-f", "s16le", "pipe:1"]);
        // AAC framing and MP3 encoder padding can add a small trailing fraction.
        assert!((decoded.len() / 48).abs_diff(if paired { 5000 } else { 1000 }) < 100);
    }
}

#[tokio::test]
async fn automatic_across_all_formats() {
    check_formats(false).await
}
#[tokio::test]
async fn companion_across_all_formats() {
    check_formats(true).await
}
