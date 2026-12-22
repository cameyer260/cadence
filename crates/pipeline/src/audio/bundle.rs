use super::probe;
use anyhow::{Context, Result, ensure};
use cadence_core::Manifest;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufReader, Read},
    path::Path,
};

#[derive(Debug)]
pub struct ValidatedBundle {
    pub manifest: Manifest,
    pub source_size_bytes: u64,
    pub audio_size_bytes: u64,
}

/// Watch downloads retain chapter names and positions but no passages or anchors.
pub fn make_timeline(m: &Manifest) -> Value {
    let sentences = m
        .sentences
        .iter()
        .map(|s| {
            json!({
                "id":s.id, "chapter_index":s.chapter_index, "paragraph_index":s.paragraph_index,
                "start_ms":s.start_ms, "end_ms":s.end_ms, "text":""
            })
        })
        .collect::<Vec<_>>();
    let mut timeline =
        json!({"book_id":m.book_id,"chapters":m.chapters,"duration_ms":m.duration_ms});
    timeline["sentences"] = Value::Array(sentences);
    timeline
}

pub(super) fn check_structure(m: &Manifest) -> Result<()> {
    ensure!(
        !m.chapters.is_empty() && !m.sentences.is_empty(),
        "empty manifest"
    );
    let mut next = 0;
    for (index, c) in m.chapters.iter().enumerate() {
        ensure!(
            c.index == index
                && c.sentence_start == next
                && next <= c.sentence_end
                && c.sentence_end < m.sentences.len(),
            "invalid chapter {index} bounds"
        );
        for (offset, s) in m.sentences[next..=c.sentence_end].iter().enumerate() {
            let id = next + offset;
            ensure!(
                s.id == id && s.chapter_index == index,
                "invalid sentence {id} or chapter index"
            );
        }
        next = c.sentence_end + 1;
    }
    ensure!(next == m.sentences.len(), "incomplete chapter coverage");
    Ok(())
}

fn safe_href(href: &str) -> bool {
    let Ok(decoded) = percent_encoding::percent_decode_str(href).decode_utf8() else {
        return false;
    };
    let path = decoded.split(['#', '?']).next().unwrap_or_default().trim();
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && !decoded.chars().any(char::is_control)
        && !path.split('/').any(|part| part == "..")
}

fn validate_manifest(m: &Manifest, format: &str) -> Result<()> {
    ensure!(m.format == format, "manifest format mismatch");
    ensure!(m.duration_ms > 0, "missing manifest duration");
    check_structure(m)?;
    let mut last = 0;
    for s in &m.sentences {
        ensure!(
            last <= s.start_ms && s.start_ms <= s.end_ms && s.end_ms <= m.duration_ms,
            "invalid timing for sentence {}",
            s.id
        );
        last = s.end_ms;
        if format == "epub" || s.anchor.get("epub").is_some() {
            ensure!(
                s.anchor["epub"]["href"].as_str().is_some_and(safe_href),
                "unsafe or missing EPUB href for sentence {}",
                s.id
            );
        }
    }
    for c in &m.chapters {
        ensure!(
            c.start_ms == m.sentences[c.sentence_start].start_ms
                && c.end_ms == m.sentences[c.sentence_end].end_ms,
            "invalid chapter {} timing",
            c.index
        );
    }
    Ok(())
}

fn size(path: &Path) -> Result<u64> {
    let meta = fs::symlink_metadata(path).with_context(|| format!("missing {}", path.display()))?;
    ensure!(
        meta.is_file() && meta.len() > 0,
        "empty or invalid file {}",
        path.display()
    );
    Ok(meta.len())
}

/// Check an assembled local upload before making the book visible.
pub fn validate_bundle(dir: &Path, format: &str) -> Result<ValidatedBundle> {
    ensure!(
        matches!(format, "md" | "txt" | "epub" | "pdf"),
        "unsupported format"
    );
    let source_size_bytes = size(&dir.join(format!("source.{format}")))?;
    let json_file = |name: &str| -> Result<_> {
        let file = dir.join(name);
        size(&file)?;
        Ok(BufReader::new(fs::File::open(file)?))
    };
    let manifest: Manifest = serde_json::from_reader(json_file("manifest.json")?)?;
    validate_manifest(&manifest, format)?;
    let timeline: Value = serde_json::from_reader(json_file("timeline.json")?)?;
    ensure!(
        timeline == make_timeline(&manifest),
        "timeline does not match the text-free manifest projection"
    );
    if matches!(format, "md" | "txt") {
        let path = dir.join("rendered.html");
        size(&path)?;
        ensure!(
            !fs::read_to_string(path)?.trim().is_empty(),
            "empty rendered HTML"
        );
    }
    let cover = dir.join("cover.jpg");
    if cover.is_symlink() || cover.try_exists()? {
        size(&cover)?;
        let mut header = [0; 3];
        fs::File::open(cover)?.read_exact(&mut header)?;
        ensure!(header == [0xff, 0xd8, 0xff], "invalid JPEG cover");
    }

    let audio = dir.join("audio.m4a");
    let audio_size_bytes = size(&audio)?;
    let duration = probe(&audio, true)?;
    ensure!(
        duration.abs_diff(manifest.duration_ms) <= 500,
        "audio duration does not match manifest"
    );
    Ok(ValidatedBundle {
        manifest,
        source_size_bytes,
        audio_size_bytes,
    })
}
