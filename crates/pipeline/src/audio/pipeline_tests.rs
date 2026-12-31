//! Real FFmpeg runs of both audio paths with synthetic, offline input.
use super::*;
use crate::TimedWord;
use std::cell::Cell;

struct Unused;
impl Synthesizer for Unused {
    fn synthesize_pcm(&self, _: &str, _: &str) -> Result<Vec<u8>> {
        panic!("unexpected synthesis")
    }
}
impl Transcriber for Unused {
    fn transcribe_chunk(&self, _: &Path) -> Result<Vec<TimedWord>> {
        panic!("unexpected transcription")
    }
}

struct ChunkFixture(String);
impl Transcriber for ChunkFixture {
    fn transcribe_chunk(&self, wav: &Path) -> Result<Vec<TimedWord>> {
        let data = Command::new("ffprobe")
            .args(["-v", "error", "-show_streams", "-of", "json"])
            .arg(wav)
            .output()?;
        let info: Value = serde_json::from_slice(&data.stdout)?;
        let stream = &info["streams"][0];
        assert_eq!(stream["codec_name"], "pcm_s16le");
        assert_eq!(stream["sample_rate"], "16000");
        assert_eq!(stream["channels"], 1);
        assert_eq!(probe(wav, false)?, CHUNK_MS);
        parse_words(self.0.as_bytes())
    }
}

fn run(args: &[&str]) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-y"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
fn sentence(id: usize, chapter: usize, text: &str) -> Sentence {
    Sentence {
        id,
        chapter_index: chapter,
        text: text.into(),
        ..Default::default()
    }
}
fn chapter(index: usize, start: usize, end: usize) -> Chapter {
    Chapter {
        index,
        title: format!("Part {index}"),
        sentence_start: start,
        sentence_end: end,
        ..Default::default()
    }
}
/// Whisper verbose JSON: each phrase is (seconds into the chunk, words 0.3 s apart).
fn whisper_json(phrases: &[(f64, &str)]) -> String {
    let mut words = vec![];
    for (start, text) in phrases {
        for (k, w) in text.split_whitespace().enumerate() {
            words.push(json!({"word": format!(" {w}"), "start": start + 0.3 * k as f64}));
        }
    }
    json!({ "text": "", "words": words }).to_string()
}
fn starts(m: &Manifest) -> Vec<u64> {
    m.sentences.iter().map(|s| s.start_ms).collect()
}
fn silence_ends(file: &Path) -> Vec<f64> {
    let out = Command::new("ffmpeg")
        .args(["-v", "info", "-nostdin", "-i"])
        .arg(file)
        .args(["-af", "silencedetect=n=-45dB:d=0.08", "-f", "null", "-"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter_map(|l| l.split("silence_end: ").nth(1))
        .map(|v| v.split_whitespace().next().unwrap().parse().unwrap())
        .collect()
}

/// A 16-minute MP3, a fresh transcript and a legacy checkpoint, an intro,
/// changed wording, omissions, repeated phrases and an unnarrated footnote.
#[test]
fn companion_alignment_across_chunks() {
    let root = tempfile::tempdir().unwrap();
    let id = "companion-test";
    let dir = root.path();
    let cache = dir.join("scratch/whisper/small.en");
    fs::create_dir_all(&cache).unwrap();
    fs::write(dir.join("scratch/0.json"), "stale").unwrap();

    let companion = dir.join("companion");
    run(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=330:sample_rate=16000:duration=960",
        "-ac",
        "1",
        "-b:a",
        "16k",
        "-f",
        "mp3",
        companion.to_str().unwrap(),
    ]);
    let text = [
        "Chapter One.",
        "The old lighthouse stood on the northern cliff, above the harbor where the fishing boats once gathered every single evening before the storms.",
        "Nobody came.",
        "Nobody had lit its lamp in years.",
        "Every night the keeper said goodnight to the sea.",
        "Every night the keeper said goodnight to the sea.",
        "He waited.",
        "Then the wind answered with a long low whistle through the broken glass.",
        "Footnote one: this printed note is never narrated.",
        "Chapter Two.",
        "Morning came slowly over the grey water.",
        "The keeper climbed the stairs, and he waited by the lamp.",
        "The end.",
    ];
    let mut m = Manifest {
        book_id: id.into(),
        ..Default::default()
    };
    for (i, s) in text.iter().enumerate() {
        m.sentences.push(sentence(i, usize::from(i > 8), s));
    }
    m.chapters = vec![chapter(0, 0, 8), chapter(1, 9, 12)];
    let intro = "This is a production of Harbor Light Audio recorded in the studio for listeners everywhere and \
                 read with care by a narrator who loves old coastal stories about storms and keepers";
    let transcriber = ChunkFixture(whisper_json(&[
        (0., intro),
        (10., "Chapter one"),
        (
            13.,
            "The old lighthouse stood upon the north cliff before the storms",
        ),
        (17., "Nobody came"),
        (20., "Every night the keeper said goodnight to the sea"),
        (30., "Every night the keeper said goodnight to the sea"),
        (
            40.,
            "Then the wind answered with a long low whistle through the broken glass",
        ),
    ]));
    fs::write(
        cache.join("1.json"),
        whisper_json(&[
            (2., "Chapter two"),
            (5., "Morning came slowly over the gray water"),
            (
                15.,
                "The keeper climbed the stairs and he waited by the lamp",
            ),
            (50., "The end"),
            (55., "Thank you for listening"),
        ]),
    )
    .unwrap();
    build_audio(
        dir,
        &mut m,
        "",
        "",
        "small.en",
        &Unused,
        &transcriber,
        &mut |_, _| Ok(()),
    )
    .unwrap();
    assert_eq!(m.audio_source, AUDIO_SOURCE_HUMAN);
    let cached: Value = serde_json::from_slice(&fs::read(cache.join("0.json")).unwrap()).unwrap();
    assert_eq!(cached["words"][1]["start_ms"], 300);
    assert_eq!(
        fs::read_to_string(dir.join("scratch/0.json")).unwrap(),
        "stale"
    );
    assert_eq!(
        starts(&m),
        [
            10000, 13000, 17000, 18500, 20000, 30000, 35000, 40000, 471000, 902000, 905000, 915000,
            950000
        ]
    );
    assert!(m.duration_ms.abs_diff(960000) < 100, "{}", m.duration_ms);
    assert_eq!(m.sentences[12].end_ms, m.duration_ms);
    assert_eq!(
        (m.chapters[1].start_ms, m.chapters[0].end_ms),
        (902000, 902000)
    );
    let encoded = probe(&dir.join("audio.m4a"), true).unwrap();
    assert!(encoded.abs_diff(m.duration_ms) < 100, "{encoded}");
}

#[derive(Default)]
struct Tone(Cell<usize>);

impl Synthesizer for Tone {
    fn synthesize_pcm(&self, _: &str, _: &str) -> Result<Vec<u8>> {
        let i = self.0.get();
        self.0.set(i + 1);
        let frames = 10800 + (i * 37 % 23) * 1465;
        let frequency = (300 + 40 * (i % 7)) as f64;
        let mut clip = vec![0; 4800 * 2];
        for j in 0..frames {
            let phase = j as f64 * std::f64::consts::TAU * frequency / 24000.;
            clip.extend_from_slice(&((phase.sin() * 4096.) as i16).to_le_bytes());
        }
        Ok(clip)
    }
}

/// Every segment opens with 200 ms of silence. Measure the decoded boundaries
/// to catch accumulated rounding errors or padding in the loudness filter.
#[test]
fn narration_boundaries_survive_encoding() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("scratch");
    let mut m = Manifest::default();
    for i in 0..36 {
        m.sentences.push(sentence(i, usize::from(i >= 18), "Tone."));
    }
    m.chapters = vec![chapter(0, 0, 17), chapter(1, 18, 35)];
    build_audio(
        tmp.path(),
        &mut m,
        "",
        "quantized",
        "",
        &Tone::default(),
        &Unused,
        &mut |_, _| Ok(()),
    )
    .unwrap();
    let raw = dir.join("book.raw").metadata().unwrap().len();
    assert_eq!(m.duration_ms, raw / 48);
    assert_eq!(m.audio_source, AUDIO_SOURCE_KOKORO);
    let out = tmp.path().join("audio.m4a");
    let ends = silence_ends(&out);
    // The first segment begins the file, so its silence has no detectable start edge.
    let expected: Vec<f64> = m.sentences[1..]
        .iter()
        .map(|s| (s.start_ms + 200) as f64 / 1000.)
        .collect();
    assert!(ends.len() >= expected.len(), "{ends:?}");
    let ends = &ends[ends.len() - expected.len()..];
    let worst = ends
        .iter()
        .zip(&expected)
        .map(|(a, b)| (a - b).abs())
        .fold(0., f64::max);
    eprintln!(
        "Largest decoded timing error across {} boundaries = {:.3} ms",
        expected.len(),
        worst * 1000.
    );
    assert!(
        worst < 0.03,
        "worst boundary error {worst}s: {ends:?} vs {expected:?}"
    );
    let encoded = probe(&out, true).unwrap();
    assert!(
        encoded.abs_diff(m.duration_ms) <= 30,
        "{encoded} vs {}",
        m.duration_ms
    );
    let codec = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name,sample_rate,channels",
            "-of",
            "json",
        ])
        .arg(&out)
        .output()
        .unwrap();
    let info: Value = serde_json::from_slice(&codec.stdout).unwrap();
    let stream = &info["streams"][0];
    assert_eq!(stream["codec_name"], "aac");
    assert_eq!(stream["channels"], 1);
    assert_eq!(stream["sample_rate"], "24000");
    let chapters = Command::new("ffprobe")
        .args(["-v", "error", "-show_chapters", "-of", "csv=p=0"])
        .arg(&out)
        .output()
        .unwrap();
    let chapters = String::from_utf8_lossy(&chapters.stdout);
    let second = chapters.lines().nth(1).unwrap();
    let start: f64 = second.split(',').nth(3).unwrap().parse().unwrap();
    assert_eq!((start * 1000.).round() as u64, m.chapters[1].start_ms);
}

#[test]
fn cancellation_keeps_only_finished_local_checkpoints() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    fs::write(dir.join("source.txt"), "One. Two. Three.")?;
    let mut m = crate::extract(dir, "txt")?.manifest;
    for old in [
        "deepinfra-kokoro",
        "kokoro-v1/fp32/am_michael",
        "kokoro-v1/quantized/other",
    ] {
        let path = dir.join("scratch").join(old);
        fs::create_dir_all(&path)?;
        fs::write(path.join("0.pcm"), [1, 2])?;
    }
    let synth = Tone::default();
    let result = build_audio(
        dir,
        &mut m,
        "",
        "quantized",
        "",
        &synth,
        &Unused,
        &mut |_, pct| {
            ensure!(pct == 10, "deleted");
            Ok(())
        },
    );
    assert_eq!(result.unwrap_err().to_string(), "deleted");
    let cache = dir.join("scratch/kokoro-v1/quantized/am_michael");
    assert_eq!(synth.0.get(), 1);
    assert!(cache.join("0.pcm").metadata()?.len() > 2);
    assert!(!cache.join("1.pcm").exists());
    assert!(!dir.join("audio.m4a").exists());
    fs::write(cache.join("2.pcm"), [1])?;
    build_audio(
        dir,
        &mut m,
        DEFAULT_VOICE,
        "quantized",
        "",
        &synth,
        &Unused,
        &mut |_, _| Ok(()),
    )?;
    assert_eq!(synth.0.get(), 3);
    assert_eq!(m.sentences[1].start_ms, 650);
    for (voice, key) in [("../bad", "quantized"), ("ok", "../old"), ("ok", "..")] {
        assert!(
            build_audio(
                dir,
                &mut m,
                voice,
                key,
                "",
                &Unused,
                &Unused,
                &mut |_, _| Ok(())
            )
            .is_err()
        );
    }
    Ok(())
}

fn publish_files(dir: &Path, m: &Manifest) -> Result<()> {
    fs::write(dir.join("manifest.json"), serde_json::to_vec(m)?)?;
    fs::write(
        dir.join("timeline.json"),
        serde_json::to_vec(&make_timeline(m))?,
    )?;
    Ok(())
}

#[test]
fn validates_completed_audio_and_rejects_inconsistent_or_private_timeline_data() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    fs::write(
        dir.join("source.md"),
        "# One\n\nHello.\n\n# Two\n\nGoodbye.",
    )?;
    let mut m = crate::extract(dir, "md")?.manifest;
    m.book_id = "fixture".into();
    build_audio(
        dir,
        &mut m,
        "",
        "quantized",
        "",
        &Tone::default(),
        &Unused,
        &mut |_, _| Ok(()),
    )?;
    publish_files(dir, &m)?;
    let validated = validate_bundle(dir, "md")?;
    assert_eq!(validated.manifest.duration_ms, m.duration_ms);
    assert_eq!(
        validated.audio_size_bytes,
        dir.join("audio.m4a").metadata()?.len()
    );
    let timeline = make_timeline(&m);
    let timings = timeline["sentences"].as_array().unwrap();
    assert!(
        timings
            .iter()
            .all(|s| s["text"] == "" && s.get("anchor").is_none())
    );
    for (path, bad) in [
        ("/duration_ms", json!(0)),
        ("/sentences/1/text", json!("private")),
        ("/sentences/1/end_ms", json!(42)),
        ("/sentences/1/id", json!(2)),
        ("/chapters/0/title", json!("wrong")),
        ("/book_id", json!("other")),
    ] {
        let mut changed = timeline.clone();
        *changed.pointer_mut(path).unwrap() = bad;
        fs::write(dir.join("timeline.json"), changed.to_string())?;
        assert!(validate_bundle(dir, "md").is_err(), "{path}");
    }
    let mut leaked = timeline;
    leaked["sentences"][0]["anchor"] = Value::Null;
    fs::write(dir.join("timeline.json"), leaked.to_string())?;
    assert!(validate_bundle(dir, "md").is_err());

    let original = m.duration_ms;
    m.finish(original + 400);
    publish_files(dir, &m)?;
    validate_bundle(dir, "md")?;
    m.finish(original + 600);
    publish_files(dir, &m)?;
    assert!(
        validate_bundle(dir, "md")
            .unwrap_err()
            .to_string()
            .contains("duration")
    );
    m.finish(original);
    publish_files(dir, &m)?;
    fs::write(dir.join("cover.jpg"), b"no jpeg")?;
    assert!(validate_bundle(dir, "md").is_err());
    fs::write(dir.join("cover.jpg"), [255, 216, 255, 224])?;
    validate_bundle(dir, "md")?;
    for bytes in [b"".as_slice(), &[0xff]] {
        fs::write(dir.join("rendered.html"), bytes)?;
        assert!(validate_bundle(dir, "md").is_err());
    }
    fs::write(dir.join("rendered.html"), "<p>Body.</p>")?;
    fs::write(dir.join("audio.m4a"), "broken")?;
    assert!(validate_bundle(dir, "md").is_err());
    Ok(())
}

#[test]
fn inconsistent_manifest_is_rejected_even_with_matching_timeline() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    fs::write(dir.join("source.epub"), "synthetic")?;
    let mut m = Manifest {
        book_id: "fixture".into(),
        format: "epub".into(),
        chapters: vec![chapter(0, 0, 0), chapter(1, 1, 1)],
        sentences: vec![sentence(0, 0, "A."), sentence(1, 1, "B.")],
        ..Default::default()
    };
    for s in &mut m.sentences {
        s.anchor = json!({"epub":{"href":"OPS/book.xhtml"}});
    }
    build_audio(
        dir,
        &mut m,
        "",
        "quantized",
        "",
        &Tone::default(),
        &Unused,
        &mut |_, _| Ok(()),
    )?;
    publish_files(dir, &m)?;
    validate_bundle(dir, "epub")?;
    for (path, bad) in [
        ("/format", json!("pdf")),
        ("/sentences/0/id", json!(1)),
        ("/chapters/0/index", json!(1)),
        ("/chapters/0/sentence_end", json!(usize::MAX)),
        ("/chapters/1/sentence_start", json!(0)),
        ("/sentences/0/chapter_index", json!(1)),
        ("/sentences/1/start_ms", json!(0)),
        ("/sentences/1/end_ms", json!(0)),
        ("/sentences/1/end_ms", json!(m.duration_ms + 1)),
        ("/chapters/0/start_ms", json!(10)),
        ("/chapters", json!([])),
        ("/sentences", json!([])),
    ] {
        let mut changed = serde_json::to_value(&m)?;
        *changed.pointer_mut(path).unwrap() = bad;
        publish_files(dir, &serde_json::from_value(changed)?)?;
        assert!(validate_bundle(dir, "epub").is_err(), "{path}");
    }
    for href in [
        "",
        "../bad",
        "OPS/../bad",
        "/bad",
        "C:\\bad",
        "https://site",
        "%2fetc",
        "%2e%2e/bad",
        "OPS/..#anchor",
        "a\\..\\b",
    ] {
        m.sentences[0].anchor["epub"]["href"] = json!(href);
        publish_files(dir, &m)?;
        assert!(validate_bundle(dir, "epub").is_err(), "{href}");
    }
    m.sentences[0].anchor["epub"]["href"] = json!("safe");
    publish_files(dir, &m)?;
    fs::write(dir.join("source.epub"), b"")?;
    assert!(validate_bundle(dir, "epub").is_err());
    fs::remove_file(dir.join("source.epub"))?;
    assert!(validate_bundle(dir, "epub").is_err());
    Ok(())
}

#[test]
fn local_retry_with_complete_cache_needs_no_models() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let cfg = ModelConfig {
        models_dir: dir.join("unavailable"),
        kokoro_model: "quantized".into(),
        whisper_model: "small.en".into(),
        whisper_bin: dir.join("no-whisper-cli"),
        threads: 1,
    };
    fs::write(dir.join("source.txt"), "A single sentence.")?;
    let mut m = crate::extract(dir, "txt")?.manifest;
    let cache = dir.join("scratch/kokoro-v1/quantized/am_michael");
    fs::create_dir_all(&cache)?;
    fs::write(cache.join("0.pcm"), Tone::default().synthesize_pcm("", "")?)?;
    cfg.build_audio(dir, &mut m, "", &mut |_, _| Ok(()))?;
    publish_files(dir, &m)?;
    validate_bundle(dir, "txt")?;
    Ok(())
}

#[test]
#[ignore = "requires local Kokoro, Whisper and whisper-cli"]
fn offline_book_with_both_audio_routes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let mut cfg = ModelConfig::from_env()?;
    let executable = std::mem::take(&mut cfg.whisper_bin);
    fs::write(
        dir.join("source.txt"),
        "The sky was bright and clear. We walked along the river together.",
    )?;
    let mut m = crate::extract(dir, "txt")?.manifest;
    m.book_id = "book".into();
    cfg.build_audio(dir, &mut m, DEFAULT_VOICE, &mut |_, _| Ok(()))?;
    publish_files(dir, &m)?;
    validate_bundle(dir, "txt")?;
    let duration = m.duration_ms;
    let second = m.sentences[1].start_ms;
    fs::rename(dir.join("audio.m4a"), dir.join("companion"))?;
    cfg.whisper_bin = executable;
    let mut aligned = crate::extract(dir, "txt")?.manifest;
    aligned.book_id = "paired".into();
    cfg.build_audio(dir, &mut aligned, "", &mut |_, _| Ok(()))?;
    publish_files(dir, &aligned)?;
    let checked = validate_bundle(dir, "txt")?;
    assert_eq!(checked.manifest.audio_source, AUDIO_SOURCE_HUMAN);
    assert!(aligned.duration_ms.abs_diff(duration) < 100);
    assert!(aligned.sentences[1].start_ms.abs_diff(second) < 1000);
    eprintln!(
        "Synthesized starts {:?}, aligned starts {:?}",
        starts(&m),
        starts(&aligned)
    );
    Ok(())
}
