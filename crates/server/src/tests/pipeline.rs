//! The same short text goes through all four readers and both real job paths.
//! Only synthesis and transcription are substituted. Expected times are independent
//! of the published manifest and the server's alignment algorithm.
use super::*;
use std::process::Command;

const LINES: [&str; 4] = [
    "The lamps lit up.",
    "Dr. Bell waited 2.5 hours.",
    "The tide rose quickly!",
    "Could we sail?",
];

#[derive(Clone, Default)]
pub(super) struct Speech {
    pub synthesis: Arc<Mutex<Vec<(String, String)>>>,
    pub transcriptions: Arc<Mutex<usize>>,
}

impl Speech {
    pub fn install(app: &mut App) -> Self {
        let speech = Self::default();
        Arc::get_mut(app).unwrap().engines = Some(Engines {
            synth: Box::new(speech.clone()),
            transcriber: Box::new(speech.clone()),
        });
        speech
    }
}

impl Synthesizer for Speech {
    fn synthesize_pcm(&self, text: &str, voice: &str) -> Result<Vec<u8>> {
        self.synthesis
            .lock()
            .unwrap()
            .push((text.into(), voice.into()));
        // A quarter second of signed 16-bit mono PCM at 24 kHz.
        Ok((0..6000)
            .flat_map(|t| (((t as f32 * 0.05).sin() * 3000.) as i16).to_le_bytes())
            .collect())
    }
}

impl Transcriber for Speech {
    fn transcribe_chunk(&self, wav: &Path) -> Result<Vec<TimedWord>> {
        *self.transcriptions.lock().unwrap() += 1;
        let bytes = fs::read(wav)?;
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert!((157000..165000).contains(&bytes.len()));
        // A spoken preface and a single substitution in sentence 3.
        let mut words = vec![TimedWord {
            word: "Introduction".into(),
            start_ms: 50,
        }];
        for (base, line) in [
            (500, "The lamps lit up"),
            (1350, "Dr Bell waited 2.5 hours"),
            (2500, "The tide rose slowly"),
            (4100, "Could we sail"),
        ] {
            for (j, word) in line.split_whitespace().enumerate() {
                words.push(TimedWord {
                    word: word.into(),
                    start_ms: base + j as u64 * 150,
                });
            }
        }
        Ok(words)
    }
}

pub(super) fn epub(dir: &Path) -> Vec<u8> {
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

pub(super) fn media(args: &[&str]) -> Vec<u8> {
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
        let (_dir, mut app) = service();
        let speech = Speech::install(&mut app);
        let name = format!("story.{ext}");
        let mut files = vec![("book", name.as_str(), source.as_slice())];
        if let Some(audio) = &recording {
            files.push(("audio", "reading.mp3", audio));
        }
        let (mime, body) = form(&[], &files);
        let reply = call(&app, "POST", "books", body, &mime, 202).await;
        let id = reply["book_id"].as_str().unwrap();
        let base = format!("books/{id}");
        run_worker(&app, id, "READY").await;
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
        assert_eq!(book["provider"], LOCAL_KOKORO_PROVIDER);
        assert_eq!(book["processing_location"], "server");
        assert_no_routing_fields(&book);
        let times = if paired {
            assert!(speech.synthesis.lock().unwrap().is_empty());
            assert_eq!(book["audio_source"], AUDIO_SOURCE_HUMAN);
            assert_eq!(*speech.transcriptions.lock().unwrap(), 1);
            [500, 1350, 2500, 4100]
        } else {
            assert_eq!(book["audio_source"], AUDIO_SOURCE_KOKORO);
            assert_eq!(*speech.transcriptions.lock().unwrap(), 0);
            let expected = LINES.map(|line| (line.to_owned(), DEFAULT_VOICE.to_owned()));
            assert_eq!(*speech.synthesis.lock().unwrap(), expected);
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
            let mode = if paired { "paired" } else { "kokoro" };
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
async fn kokoro_across_all_formats() {
    check_formats(false).await
}
#[tokio::test]
async fn companion_across_all_formats() {
    check_formats(true).await
}
