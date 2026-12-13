use anyhow::{Context, Result, bail, ensure};
use cadence_core::*;
use html_escape::encode_text;
use regex::Regex;
use scraper::{ElementRef, Html, Selector};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::LazyLock,
};

fn sel(s: &str) -> Selector {
    Selector::parse(s).unwrap()
}
fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn text(e: ElementRef) -> String {
    clean(&e.text().collect::<String>())
}
fn run(cmd: &mut Command, limit: u64) -> Result<Vec<u8>> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("cannot run {:?}", cmd.get_program()))?;
    let mut out = vec![];
    let result = child
        .stdout
        .take()
        .unwrap()
        .take(limit + 1)
        .read_to_end(&mut out);
    let status = child.wait()?;
    result?;
    ensure!(out.len() as u64 <= limit, "document section too large");
    ensure!(
        status.success(),
        "failed to decode document with {:?}",
        cmd.get_program()
    );
    Ok(out)
}
fn unzip(path: &Path, entry: &str) -> Result<Vec<u8>> {
    ensure!(
        !entry.contains(['*', '?', '[', '\\']) && !entry.starts_with('-'),
        "unsupported archive path"
    );
    run(
        Command::new("unzip").arg("-p").arg(path).arg(entry),
        24_000_000,
    )
}
pub fn cover(dir: &Path, bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.starts_with(&[255, 216, 255]) || bytes.starts_with(b"\x89PNG"),
        "expected JPEG or PNG"
    );
    let f = tempfile::NamedTempFile::new_in(dir)?;
    std::fs::write(f.path(), bytes)?;
    let out = f.path().with_extension("jpg");
    let ok = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-nostdin",
            "-y",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(f.path())
        .args(["-frames:v", "1", "-vf", "scale=600:-2"])
        .arg(&out)
        .status()?;
    ensure!(ok.success(), "unsupported cover");
    std::fs::rename(out, dir.join("cover.jpg"))?;
    Ok(())
}

const CLOSERS: &[char] = &['”', '"', '’', '\'', '」', '』', '»', ')', ']', '}'];
const ABBREVIATIONS: &[&str] = &[
    "Mr.", "Mrs.", "Dr.", "Ms.", "e.g.", "i.e.", "Prof.", "St.", "vs.", "Jr.", "Sr.", "Mt.",
    "Rev.", "Gen.", "Capt.", "Lt.", "Col.", "Sgt.",
];
// Keep segments short enough for the speech endpoints, including unpunctuated text.
fn split(s: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut start = 0;
    let mut space = 0;
    for (i, c) in s.char_indices() {
        let end = i + c.len_utf8();
        if c.is_whitespace() {
            space = i
        }
        // Ignore opening quotes and brackets so “Mr. and (J. stay abbreviations.
        let token = s[start..end]
            .split_whitespace()
            .next_back()
            .unwrap_or("")
            .trim_start_matches(|c: char| !c.is_alphanumeric());
        let punct = matches!(c, '!' | '?' | '。' | '！' | '？' | '.')
            && !ABBREVIATIONS.contains(&token)
            && !(token.chars().count() == 2 && token.starts_with(char::is_uppercase));
        // A closing quote ends the sentence, including nested quotes such as .’”
        let quote = CLOSERS.contains(&c)
            && s[start..i]
                .trim_end_matches(CLOSERS)
                .ends_with(['.', '!', '?', '。', '！', '？']);
        let next = s[end..].chars().next();
        let stop = (punct || quote)
            && (next.is_none_or(char::is_whitespace)
                || (matches!(c, '。' | '！' | '？')
                    && !next.is_some_and(|n| CLOSERS.contains(&n))));
        // Cut before the next Unicode scalar could push a request over the cap.
        // Keep whole words whenever possible, even when the last word is long.
        let at_limit = next.is_some_and(|n| end - start + n.len_utf8() > 450);
        if stop || at_limit {
            let cut = if !stop && !next.is_some_and(char::is_whitespace) && space > start {
                space
            } else {
                end
            };
            let line = s[start..cut].trim();
            if !line.is_empty() {
                out.push(line)
            }
            start = cut;
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        out.push(tail)
    }
    out
}
// Running headers and footers often differ only in their page numbers.
fn edge_key(line: &str) -> String {
    line.chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .collect()
}
const BLOCKS: &[&str] = &[
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "li",
    "blockquote",
    "div",
    "pre",
    "td",
    "th",
    "dt",
    "dd",
    "figcaption",
    "caption",
];
// Text of each block in document order, including text beside nested blocks.
// Line breaks separate words, and markup that is not read aloud is skipped.
fn block_lines(root: ElementRef) -> Vec<String> {
    let mut out = vec![];
    let mut buf = String::new();
    let mut flush = |buf: &mut String| {
        let line = clean(buf);
        if !line.is_empty() {
            out.push(line)
        }
        buf.clear()
    };
    let mut stack = vec![(*root, false)];
    while let Some((node, closing)) = stack.pop() {
        if let Some(t) = node.value().as_text() {
            buf.push_str(t);
            continue;
        }
        let Some(e) = node.value().as_element() else {
            continue;
        };
        let block = BLOCKS.contains(&e.name());
        if closing || block {
            flush(&mut buf)
        }
        if closing
            || matches!(
                e.name(),
                "script" | "style" | "rt" | "rp" | "svg" | "template"
            )
            || e.attr("epub:type")
                .is_some_and(|t| t.split_whitespace().any(|t| t == "noteref"))
        {
            continue;
        }
        if e.name() == "br" {
            buf.push(' ');
            continue;
        }
        if block {
            stack.push((node, true))
        }
        stack.extend(node.children().rev().map(|c| (c, false)));
    }
    flush(&mut buf);
    out
}
fn thematic_break(line: &str) -> bool {
    let marks = line.replace([' ', '\t'], "");
    marks.len() >= 3
        && ['-', '*', '_']
            .iter()
            .any(|&m| marks.chars().all(|c| c == m))
}
fn quote_depth(line: &str) -> usize {
    line.chars()
        .take_while(|c| matches!(c, '>' | ' '))
        .filter(|&c| c == '>')
        .count()
}
// Join hard-wrapped lines into paragraphs so sentences are not cut at line ends.
// Markdown follows CommonMark soft breaks; plain text joins a line to the next
// unless it ends like a sentence, which keeps one-paragraph-per-line files apart.
fn logical_lines(input: &str, plain: bool) -> Vec<String> {
    #[derive(PartialEq)]
    enum Open {
        No,
        Paragraph,
        Item,
        Quote(usize),
    }
    let mut out: Vec<String> = vec![];
    let mut open = Open::No;
    let mut fence = false;
    for raw in input.lines() {
        let line = raw.trim();
        if plain {
            match out.last_mut() {
                Some(last) if open != Open::No && !line.is_empty() => {
                    last.push(' ');
                    last.push_str(line)
                }
                _ => out.push(line.into()),
            }
            open = if line.is_empty()
                || line.ends_with([
                    '.', '!', '?', ':', '"', '”', '’', '\'', '…', '。', '！', '？',
                ]) {
                Open::No
            } else {
                Open::Paragraph
            };
            continue;
        }
        if line.starts_with("```") {
            fence = !fence;
        }
        if fence || line.starts_with("```") {
            open = Open::No;
            out.push(raw.into());
            continue;
        }
        let hashes = line.len() - line.trim_start_matches('#').len();
        let item = line.split_once(' ').is_some_and(|(p, _)| {
            ["*", "-", "+"].contains(&p)
                || p.strip_suffix('.')
                    .is_some_and(|n| n.parse::<u32>().is_ok())
        });
        let underline = !line.is_empty()
            && (line.chars().all(|c| c == '=')
                || (line.len() >= 2 && line.chars().all(|c| c == '-')));
        if underline
            && open == Open::Paragraph
            && let Some(last) = out.last_mut()
        {
            // A setext underline turns the paragraph above into a heading.
            let level = if line.starts_with('=') { "# " } else { "## " };
            last.insert_str(0, level);
            open = Open::No;
        } else if line.is_empty() || thematic_break(line) {
            open = Open::No;
            out.push(String::new());
        } else if line.starts_with('>') {
            let depth = quote_depth(line);
            match out.last_mut() {
                Some(last) if open == Open::Quote(depth) => {
                    last.push(' ');
                    last.push_str(line.trim_start_matches(['>', ' ']))
                }
                _ => out.push(line.into()),
            }
            open = Open::Quote(depth);
        } else if (1..=6).contains(&hashes)
            && (line.len() == hashes || line[hashes..].starts_with(' '))
            || (line.starts_with('|') && line.ends_with('|'))
        {
            open = Open::No;
            out.push(line.into());
        } else if item {
            open = Open::Item;
            out.push(line.into());
        } else {
            match out.last_mut() {
                Some(last) if open != Open::No => {
                    last.push(' ');
                    last.push_str(line)
                }
                _ => {
                    open = Open::Paragraph;
                    out.push(line.into())
                }
            }
        }
    }
    out
}
#[derive(Default)]
pub struct Extracted {
    pub manifest: Manifest,
    pub title: String,
    pub author: String,
    paragraph: usize,
}
impl Extracted {
    fn chapter(&mut self, title: &str) {
        let m = &mut self.manifest;
        let start = m.sentences.len();
        if m.chapters.last().is_some_and(|c| c.sentence_start == start) {
            m.chapters.pop();
        }
        m.chapters.push(Chapter {
            index: m.chapters.len(),
            title: title.into(),
            sentence_start: start,
            ..Default::default()
        });
    }
    fn add(&mut self, line: &str, anchor: impl Fn(&str, usize, usize) -> Value) -> String {
        let mut html = String::new();
        if self.manifest.chapters.is_empty() {
            self.chapter("Beginning")
        }
        let c = self.manifest.chapters.last_mut().unwrap();
        let mut offset = 0;
        for part in split(line) {
            let i = self.manifest.sentences.len();
            offset += line[offset..].find(part).unwrap_or(0);
            self.manifest.sentences.push(Sentence {
                id: i,
                chapter_index: c.index,
                paragraph_index: self.paragraph,
                text: part.into(),
                anchor: anchor(part, offset, i),
                ..Default::default()
            });
            offset += part.len();
            c.sentence_end = i;
            html.push_str(&format!(
                "<span id=\"s{i}\" data-sid=\"s{i}\">{}</span> ",
                encode_text(part)
            ));
        }
        self.paragraph += 1;
        html
    }
    fn markdown(&mut self, input: &str, plain: bool) -> String {
        static INLINE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(concat!(
                r"\\([!-/:-@\[-`{-~])|!?\[([^\]]*)\]\([^)]*\)|\*\*(\S(?:[^*]*\S)?)\*\*",
                r"|\*(\S(?:[^*]*\S)?)\*|`([^`]+)`|__(\S(?:[^_]*\S)?)__"
            ))
            .unwrap()
        });
        let mut html = String::new();
        let mut fence = false;
        let mut group = "";
        for raw in &logical_lines(input, plain) {
            let raw = raw.as_str();
            let line = raw.trim();
            let mut content = line;
            let mut tag = "p";
            let mut block = "";
            if !plain {
                if line.starts_with("```") {
                    fence = !fence;
                    if !group.is_empty() {
                        html += &format!("</{group}>");
                        group = ""
                    }
                    continue;
                }
                if fence {
                    block = "pre";
                    tag = "code";
                    content = raw
                } else if let Some(q) = line.strip_prefix('>') {
                    tag = "blockquote";
                    content = q.trim_start_matches(['>', ' '])
                } else if let Some((p, t)) = line.split_once(' ') {
                    if p.starts_with('#') && p.len() <= 6 && p.chars().all(|c| c == '#') {
                        tag = ["", "h1", "h2", "h3", "h4", "h5", "h6"][p.len()];
                        // Drop an optional closing sequence such as "## Title ##".
                        let closed = t.trim_end_matches('#');
                        content = if closed.is_empty() || closed.ends_with(' ') {
                            closed.trim()
                        } else {
                            t
                        };
                        if p.len() < 3 {
                            self.chapter(content)
                        }
                    } else if ["*", "-", "+"].contains(&p) {
                        block = "ul";
                        tag = "li";
                        content = t
                    } else if p
                        .strip_suffix('.')
                        .is_some_and(|n| n.parse::<u32>().is_ok())
                    {
                        block = "ol";
                        tag = "li";
                        content = t
                    }
                }
                if !fence && line.starts_with('|') && line.ends_with('|') {
                    if line.chars().all(|c| "|:- ".contains(c)) {
                        continue;
                    }
                    block = "table";
                    tag = "tr";
                    content = line.trim_matches('|')
                }
            }
            if group != block {
                if !group.is_empty() {
                    html += &format!("</{group}>")
                }
                if !block.is_empty() {
                    html += &format!("<{block}>")
                }
                group = block;
            }
            if line.is_empty() && !fence {
                continue;
            }
            html += &format!("<{tag}>");
            for field in content.split(if block == "table" { '|' } else { '\0' }) {
                let field = if plain || fence {
                    field.into()
                } else {
                    INLINE.replace_all(field, "$1$2$3$4$5$6")
                };
                if block == "table" {
                    html += "<td>"
                }
                html += &self.add(
                    &field,
                    |_, _, i| json!({"markdown":{"element_id":format!("s{i}")}}),
                );
                if block == "table" {
                    html += "</td>"
                }
            }
            html += &format!("</{tag}>\n");
        }
        if !group.is_empty() {
            html += &format!("</{group}>")
        }
        html
    }
    fn epub(&mut self, path: &Path) -> Result<()> {
        use quick_xml::{Reader, events::Event};
        let xml = String::from_utf8(unzip(path, "META-INF/container.xml")?)?;
        let container = Html::parse_document(&xml);
        let opf = container
            .select(&sel("rootfile"))
            .find_map(|x| x.attr("full-path"))
            .context("missing package")?;
        let root = opf.rsplit_once('/').map(|x| x.0).unwrap_or("");
        let package = String::from_utf8(unzip(path, opf)?)?;
        let mut r = Reader::from_str(&package);
        let mut items = HashMap::new();
        let mut spine = vec![];
        let mut navigation = Vec::new();
        let mut cover_id = String::new();
        let mut field = String::new();
        loop {
            match r.read_event()? {
                Event::Start(e) | Event::Empty(e) => {
                    let attr = |key: &str| {
                        e.try_get_attribute(key)
                            .ok()
                            .flatten()
                            .and_then(|a| a.unescape_value().ok().map(|v| v.into_owned()))
                            .unwrap_or_default()
                    };
                    field = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                    match field.as_str() {
                        "item" => {
                            let id = attr("id");
                            if attr("properties").split_whitespace().any(|x| x == "nav")
                                || attr("media-type") == "application/x-dtbncx+xml"
                            {
                                navigation.push(id.clone());
                            }
                            if attr("properties").contains("cover-image") {
                                cover_id = id.clone()
                            }
                            let href = percent_encoding::percent_decode_str(&attr("href"))
                                .decode_utf8()?
                                .into_owned();
                            let mut parts = vec![];
                            for p in root.split('/').chain(href.split('/')) {
                                match p {
                                    "" | "." => (),
                                    ".." => {
                                        parts.pop();
                                    }
                                    _ => parts.push(p),
                                }
                            }
                            items.insert(id, parts.join("/"));
                        }
                        "itemref" if attr("linear") != "no" => spine.push(attr("idref")),
                        "meta" if attr("name") == "cover" => cover_id = attr("content"),
                        _ => (),
                    }
                }
                Event::Text(t) => match field.as_str() {
                    "title" if self.title.is_empty() => self.title = clean(&t.unescape()?),
                    "creator" if self.author.is_empty() => self.author = clean(&t.unescape()?),
                    _ => (),
                },
                Event::End(_) => field.clear(),
                Event::Eof => break,
                _ => (),
            }
        }
        let dir = path.parent().unwrap();
        if !dir.join("cover.jpg").exists()
            && let Some(img) = items.get(&cover_id)
            && let Ok(bytes) = unzip(path, img)
        {
            let _ = cover(dir, &bytes);
        }
        ensure!(spine.len() <= 4000, "too many spine entries");
        let mut titles = HashMap::new();
        for id in navigation {
            let Some(file) = items.get(&id) else { continue };
            let Ok(bytes) = unzip(path, file) else {
                continue;
            };
            let nav = Html::parse_document(&String::from_utf8_lossy(&bytes));
            for entry in nav.select(&sel("nav a[href], navpoint")) {
                // Landmarks and page lists also link to chapters but do not name them.
                let skip = entry.ancestors().filter_map(ElementRef::wrap).any(|e| {
                    e.value().name() == "nav"
                        && e.attr("epub:type").is_some_and(|t| {
                            t.split_whitespace()
                                .any(|t| t == "landmarks" || t == "page-list")
                        })
                });
                if skip {
                    continue;
                }
                let link = entry
                    .attr("href")
                    .or_else(|| entry.select(&sel("content")).next()?.attr("src"));
                let Some(link) = link else { continue };
                let name = entry
                    .select(&sel("navlabel"))
                    .next()
                    .map(text)
                    .unwrap_or_else(|| text(entry));
                let file = link
                    .split('#')
                    .next()
                    .unwrap_or("")
                    .rsplit('/')
                    .next()
                    .unwrap_or("");
                if !name.is_empty() && !file.is_empty() {
                    titles
                        .entry(
                            percent_encoding::percent_decode_str(file)
                                .decode_utf8_lossy()
                                .into_owned(),
                        )
                        .or_insert(name);
                }
            }
        }
        let mut total = 0;
        for (index, id) in spine.iter().enumerate() {
            let href = items.get(id).context("broken EPUB spine")?;
            let body =
                String::from_utf8(unzip(path, href)?).context("encrypted or non UTF-8 EPUB")?;
            total += body.len();
            ensure!(total <= 120_000_000, "EPUB too large");
            let doc = Html::parse_document(&body);
            let lines = doc
                .select(&sel("body"))
                .next()
                .map(block_lines)
                .unwrap_or_default();
            let title = titles
                .get(href.rsplit('/').next().unwrap_or(href))
                .cloned()
                .or_else(|| {
                    doc.select(&sel("h1,h2,h3"))
                        .map(text)
                        .find(|s| !s.is_empty())
                })
                .unwrap_or_else(|| format!("Section {}", index + 1));
            self.chapter(&title);
            let all = lines.join(" ");
            let mut base = 0;
            for line in lines {
                self.add(&line, |part, pos, _| {
                    let at = pos + base;
                    let prefix = all[..at]
                        .chars()
                        .rev()
                        .take(24)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<String>();
                    let suffix = all[at + part.len()..].chars().take(24).collect::<String>();
                    json!({"epub":{
                        "href":href, "progression":at as f64/all.len() as f64,
                        "quote":{"exact":part, "prefix":prefix, "suffix":suffix}
                    }})
                });
                base += line.len() + 1;
            }
        }
        Ok(())
    }
    fn pdf(&mut self, path: &Path) -> Result<()> {
        let xml = run(
            Command::new("pdftotext")
                .arg("-bbox-layout")
                .arg(path)
                .arg("-"),
            96_000_000,
        )?;
        let doc = Html::parse_document(std::str::from_utf8(&xml)?);
        let pages = doc.select(&sel("page")).collect::<Vec<_>>();
        let num = |e: ElementRef, key: &str| {
            e.attr(key)
                .and_then(|x| x.parse::<f64>().ok())
                .unwrap_or_default()
        };
        let mut edges = HashMap::new();
        let lines = sel("line");
        let words = sel("word");
        let line_text = |l: ElementRef| l.select(&words).map(text).collect::<Vec<_>>().join(" ");
        for page in &pages {
            let mut seen = HashSet::new();
            for l in page.select(&lines) {
                let y = num(l, "ymin") / num(*page, "height");
                if !(0.08..=0.92).contains(&y) {
                    seen.insert(line_text(l));
                }
            }
            for s in seen {
                *edges.entry(edge_key(&s)).or_insert(0) += 1
            }
        }
        for (i, page) in pages.iter().enumerate() {
            if i % 15 == 0 {
                self.chapter(&format!("Pages {}–{}", i + 1, (i + 15).min(pages.len())))
            }
            let (w, h) = (num(*page, "width").max(1.), num(*page, "height").max(1.));
            for block in page.select(&sel("block")) {
                let mut content = String::new();
                let mut boxes = vec![];
                for l in block.select(&lines) {
                    let t = line_text(l);
                    let y = num(l, "ymin") / h;
                    if !(0.08..=0.92).contains(&y)
                        && (t.parse::<usize>().is_ok()
                            || edges
                                .get(&edge_key(&t))
                                .is_some_and(|&n| n >= 3 && n * 3 >= pages.len()))
                    {
                        continue;
                    }
                    // Rejoin words hyphenated at a line break, but keep "pre-1990".
                    if content.ends_with('-') {
                        if t.starts_with(char::is_lowercase) {
                            content.pop();
                        }
                    } else if !content.is_empty() {
                        content.push(' ')
                    }
                    boxes.push((
                        content.len(),
                        [
                            num(l, "xmin") / w,
                            y,
                            num(l, "xmax") / w,
                            num(l, "ymax") / h,
                        ],
                    ));
                    content += &t;
                }
                self.add(&content, |part, pos, _| {
                    let mut area = [1.0_f64, 1., 0., 0.];
                    for (j, (start, b)) in boxes.iter().enumerate() {
                        if *start >= pos + part.len()
                            || boxes.get(j + 1).is_some_and(|(k, _)| *k <= pos)
                        {
                            continue;
                        }
                        for a in 0..2 {
                            area[a] = area[a].min(b[a]);
                            area[a + 2] = area[a + 2].max(b[a + 2])
                        }
                    }
                    json!({"pdf":{"page_number":i+1,"bbox":area}})
                });
            }
        }
        ensure!(
            !self.manifest.sentences.is_empty(),
            "NO_TEXT_LAYER: scanned PDFs need selectable text"
        );
        let prefix = path.parent().unwrap().join("cover");
        if !prefix.with_extension("jpg").exists() {
            let _ = Command::new("pdftoppm")
                .args([
                    "-jpeg",
                    "-scale-to",
                    "600",
                    "-singlefile",
                    "-f",
                    "1",
                    "-l",
                    "1",
                ])
                .arg(path)
                .arg(prefix)
                .status();
        }
        Ok(())
    }
}
pub fn extract(dir: &Path, format: &str) -> Result<Extracted> {
    let path = dir.join(format!("source.{format}"));
    let mut doc = Extracted::default();
    match format {
        "epub" => doc.epub(&path)?,
        "pdf" => doc.pdf(&path)?,
        "md" | "txt" => {
            ensure!(path.metadata()?.len() <= 10_000_000, "text file too large");
            let html = doc.markdown(&std::fs::read_to_string(path)?, format == "txt");
            std::fs::write(dir.join("rendered.html"), html)?;
        }
        _ => bail!("unsupported format"),
    }
    let m = &mut doc.manifest;
    ensure!(!m.sentences.is_empty(), "no readable text");
    if m.chapters
        .last()
        .is_some_and(|c| c.sentence_start == m.sentences.len())
    {
        m.chapters.pop();
    }
    m.format = format.into();
    Ok(doc)
}
#[cfg(test)]
mod tests;
