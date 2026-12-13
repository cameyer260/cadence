//! Real FFmpeg runs of both audio paths with synthetic, offline input.
use super::*;
use std::path::PathBuf;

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

/// Option B through `build`: a 16-minute MP3, two cached Whisper chunks, an intro,
/// changed wording, a dropped clause, a missing line, a repeated sentence, an
/// unnarrated footnote and a short missing sentence whose words recur much later.
#[tokio::test]
async fn companion_alignment_across_chunks() {
    let root = tempfile::tempdir().unwrap();
    let mut tts = Tts::parse(|_| None).unwrap();
    tts.google_url = "http://127.0.0.1:9/google".into();
    tts.deepinfra_url = "http://127.0.0.1:9/deepinfra".into();
    let app = crate::Service::new(root.path().into(), root.path().into(), true, tts).unwrap();
    let id = "companion-test";
    app.db()
        .run("INSERT INTO books(id,data) VALUES(?,'{}')", &[id])
        .unwrap();
    app.db()
        .run(
            "INSERT INTO jobs(book_id,status) VALUES(?,'PROCESSING')",
            &[id],
        )
        .unwrap();
    let dir = app.dir(id);
    fs::create_dir_all(dir.join("scratch")).unwrap();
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
    fs::write(
        dir.join("scratch/0.json"),
        whisper_json(&[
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
        ]),
    )
    .unwrap();
    fs::write(
        dir.join("scratch/1.json"),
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
    build(&app, &mut m).await.unwrap();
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
    let encoded = probe(&dir.join("audio.m4a")).unwrap();
    assert!(encoded.abs_diff(m.duration_ms) < 100, "{encoded}");
}

/// Option A: PCM of varied lengths and source rates through `pcm`, `combine` and
/// `normalize`. Each segment opens with 200 ms of silence, so every boundary is
/// visible in the decoded M4A and drift would accumulate toward the end.
#[test]
fn narration_boundaries_survive_encoding() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("scratch");
    let cache: PathBuf = dir.join("tts");
    fs::create_dir_all(&cache).unwrap();
    let rates = [24000, 22050, 44100, 16000];
    let mut m = Manifest::default();
    for i in 0..36 {
        let seconds = 0.45 + (i * 37 % 23) as f64 * 0.061;
        let rate = rates[i % rates.len()];
        let wav = run(&[
            "-f",
            "lavfi",
            "-i",
            &format!("anullsrc=r={rate}:cl=mono:d=0.2"),
            "-f",
            "lavfi",
            "-i",
            &format!(
                "sine=frequency={}:sample_rate={rate}:duration={seconds}",
                300 + 40 * (i % 7)
            ),
            "-filter_complex",
            "[0][1]concat=n=2:v=0:a=1",
            "-f",
            "wav",
            "pipe:1",
        ]);
        pcm(&cache, i, &wav).unwrap();
        m.sentences.push(sentence(i, usize::from(i >= 18), "Tone."));
    }
    m.chapters = vec![chapter(0, 0, 17), chapter(1, 18, 35)];
    combine(&dir, &vec![cache; 36], &mut m).unwrap();
    let raw = dir.join("book.raw").metadata().unwrap().len();
    assert_eq!(m.duration_ms, raw / 48);
    normalize(&dir, &m, false).unwrap();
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
    let encoded = probe(&out).unwrap();
    assert!(
        encoded.abs_diff(m.duration_ms) <= 30,
        "{encoded} vs {}",
        m.duration_ms
    );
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
