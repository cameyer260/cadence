//! PDF text from Poppler's bounding-box layout. Chapters come from a reliable
//! outline, then heading sizes relative to the body text, then explicit
//! headings such as "Chapter 3". Without useful evidence the book stays one
//! chapter. A chapter can start at any paragraph, including mid-page.

use super::{CLOSERS, Extracted, clean, edge_key, run, sel, text};
use anyhow::{Result, ensure};
use regex::Regex;
use scraper::{ElementRef, Html};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    ops::RangeInclusive,
    path::Path,
    process::Command,
    sync::LazyLock,
};

/// Lines starting outside this vertical range are margin lines.
const BODY_ZONE: RangeInclusive<f64> = 0.08..=0.92;
/// Headings are at least this much taller than the body text.
const HEADING_RATIO: f64 = 1.2;

struct Line {
    text: String,
    bbox: [f64; 4],
    size: f64,
    margin: bool,
    running: bool,
}

/// Lines read as one paragraph, and the places a chapter can start.
#[derive(Default)]
pub(super) struct Unit {
    page: usize,
    text: String,
    boxes: Vec<(usize, [f64; 4])>,
    size: f64,
    lines: usize,
    margin: bool,
    running: bool,
}

pub(super) struct Start {
    unit: usize,
    title: String,
}

pub(super) struct Entry {
    pub(super) level: usize,
    pub(super) title: String,
    pub(super) page: Option<usize>,
}

const NUMBER: &str = r"\d{1,3}|[ivxlcdm]+|(?:one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen|twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety)(?:[\s-](?:one|two|three|four|five|six|seven|eight|nine))?";
static EXPLICIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)^(?:(?:chapter|chap\.|part|book|volume|vol\.)\s+({NUMBER})\b|(?:prologue|epilogue|preface|foreword|introduction|afterword|appendix|conclusion|interlude|postscript|acknowledge?ments)\b)\s*[.:—–-]?\s*(.*)$"
    ))
    .unwrap()
});
static LABEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)^(?:(chapter|chap\.|part|book|volume|vol\.|section)\s+)?({NUMBER})[.:]?$"
    ))
    .unwrap()
});
static LEADER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\.\s?){4,}|(?:…|\.\s\.\s\.)\s*\d+\s*$").unwrap());
static DOT_LEADER_RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:\s*\.){4,}").unwrap());
static TRAILING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\S+(?:\s+\S+)+\s+\d{1,3}$|^\p{L}\S*(?:\s+\S+)*\s+[ivxlc]+$").unwrap()
});
static PAGE_MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:page|p\.?)?\s*\d+$").unwrap());
static PART: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:part|book|volume|vol\.)\s+\S").unwrap());
static CHAPTER_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:chapter|chap\.)\s").unwrap());

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
fn roman(s: &str) -> Option<u32> {
    let up = s.to_ascii_uppercase();
    if s != up && s != s.to_ascii_lowercase() {
        return None;
    }
    const TABLE: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let (mut rest, mut value) = (up.as_str(), 0);
    for (v, r) in TABLE {
        let mut count = 0;
        while let Some(x) = rest.strip_prefix(r) {
            rest = x;
            value += v;
            count += 1;
            if count > 3 || (r.len() == 2 && count > 1) {
                return None;
            }
        }
    }
    (rest.is_empty() && value > 0).then_some(value)
}
// Digits, number words and canonical Roman numerals, but not words like "did".
fn number(s: &str) -> bool {
    s.chars().any(|c| !"ivxlcdmIVXLCDM".contains(c)) || roman(s).is_some()
}
fn sentence_end(t: &str) -> bool {
    t.trim_end_matches(CLOSERS)
        .ends_with(['.', '!', '?', '。', '！', '？'])
}
// Contents entries end with a page number or dot leaders.
fn toc_entry(t: &str) -> bool {
    LEADER.is_match(t) || (TRAILING.is_match(t) && label(t).is_none())
}
/// Some(true) for "Chapter 3", Some(false) for a bare "3" or "IV".
fn label(t: &str) -> Option<bool> {
    let c = LABEL.captures(t.trim())?;
    number(&c[2]).then(|| c.get(1).is_some())
}
fn heading_like(t: &str) -> bool {
    let words = t.split_whitespace().count();
    t.chars().count() <= 120
        && words <= 16
        && t.chars().any(char::is_alphanumeric)
        && !t.starts_with(char::is_lowercase)
        && !t.ends_with([',', ';', '-'])
        && !(sentence_end(t) && words > 8)
        && !toc_entry(t)
}
fn explicit(t: &str) -> bool {
    let t = t.trim();
    let Some(c) = EXPLICIT.captures(t) else {
        return false;
    };
    let rest = c.get(2).map_or("", |m| m.as_str());
    c.get(1).is_none_or(|n| number(n.as_str()))
        && t.split_whitespace().count() <= 14
        && (rest.is_empty()
            || rest.starts_with(|c: char| {
                c.is_uppercase() || c.is_ascii_digit() || "\"“‘'([".contains(c)
            }))
        && heading_like(t)
}
fn title_like(u: &Unit) -> bool {
    u.lines <= 2 && heading_like(&u.text) && !u.text.ends_with('.') && label(&u.text).is_none()
}

fn is_page_num_token(w: &str) -> bool {
    w.parse::<usize>().is_ok()
        || (!w.is_empty() && w.len() <= 5 && w.chars().all(|c| "ivxlc".contains(c)))
}

fn strip_margin_page_num(s: &str) -> &str {
    let s = s.trim();
    let s = match s.split_once(char::is_whitespace) {
        Some((first, rest)) if is_page_num_token(first) => rest.trim_start(),
        _ => s,
    };
    match s.rsplit_once(char::is_whitespace) {
        Some((left, last))
            if is_page_num_token(last) && !label(s).is_some_and(|explicit| explicit) =>
        {
            left.trim_end()
        }
        _ => s,
    }
}

/// Lines grouped by block, after dropping page numbers and running margins.
fn read(doc: &Html) -> (usize, Vec<(usize, Vec<Line>)>) {
    let pages = doc.select(&sel("page")).collect::<Vec<_>>();
    let num = |e: ElementRef, key: &str| {
        e.attr(key)
            .and_then(|x| x.parse::<f64>().ok())
            .unwrap_or_default()
    };
    let (lines, words) = (sel("line"), sel("word"));
    let line_text = |l: ElementRef| l.select(&words).map(text).collect::<Vec<_>>().join(" ");
    let (mut edges, mut exact, mut stripped_exact) =
        (HashMap::new(), HashMap::new(), HashMap::new());
    for page in &pages {
        let mut seen = HashSet::new();
        for l in page.select(&lines) {
            if !BODY_ZONE.contains(&(num(l, "ymin") / num(*page, "height"))) {
                seen.insert(line_text(l));
            }
        }
        let mut seen_stripped = HashSet::new();
        for s in seen {
            let stripped = strip_margin_page_num(&s);
            if !stripped.is_empty() {
                seen_stripped.insert(stripped.to_owned());
            }
            *edges.entry(edge_key(&s)).or_insert(0) += 1;
            *exact.entry(s).or_insert(0) += 1;
        }
        for s in seen_stripped {
            *stripped_exact.entry(s).or_insert(0) += 1;
        }
    }
    let mut blocks = vec![];
    for (i, page) in pages.iter().enumerate() {
        let (w, h) = (num(*page, "width").max(1.), num(*page, "height").max(1.));
        // Track y-positions of standalone numeric page numbers in margins so paired
        // per-section odd-page running headers (e.g. "1.3. Section" beside "3") are dropped.
        let page_num_ys: Vec<f64> = page
            .select(&lines)
            .filter_map(|l| {
                let y = num(l, "ymin") / h;
                (!BODY_ZONE.contains(&y) && is_page_num_token(line_text(l).trim())).then_some(y)
            })
            .collect();
        for block in page.select(&sel("block")) {
            let mut kept = vec![];
            for l in block.select(&lines) {
                let t = line_text(l);
                let y = num(l, "ymin") / h;
                let margin = !BODY_ZONE.contains(&y);
                // "Chapter 1" and "Chapter 2" at page tops share a key but are
                // headings unless the exact text repeats.
                let seen = if explicit(&t) {
                    exact.get(&t).copied().unwrap_or(0)
                } else {
                    edges.get(&edge_key(&t)).copied().unwrap_or(0)
                };
                let stripped = strip_margin_page_num(&t);
                let repeated_head = stripped_exact.get(stripped).copied().unwrap_or(0) >= 3;
                let paired_with_page_num = !explicit(&t)
                    && page_num_ys.iter().any(|py| (py - y).abs() < 0.015)
                    && pages.len() >= 5;
                if margin
                    && (is_page_num_token(t.trim())
                        || repeated_head
                        || paired_with_page_num
                        || (seen >= 3 && seen * 3 >= pages.len()))
                {
                    continue;
                }
                let mut heights = l
                    .select(&words)
                    .map(|w| num(w, "ymax") - num(w, "ymin"))
                    .collect::<Vec<_>>();
                heights.sort_by(f64::total_cmp);
                kept.push(Line {
                    size: heights.get(heights.len() / 2).copied().unwrap_or_default(),
                    bbox: [
                        num(l, "xmin") / w,
                        y,
                        num(l, "xmax") / w,
                        num(l, "ymax") / h,
                    ],
                    margin,
                    running: margin && (seen >= 2 || repeated_head),
                    text: t,
                });
            }
            blocks.push((i, kept));
        }
    }
    (pages.len(), blocks)
}

/// The character-weighted median line height outside the margins.
fn body_size(blocks: &[(usize, Vec<Line>)]) -> f64 {
    let mut sizes = blocks
        .iter()
        .flat_map(|b| &b.1)
        .filter(|l| !l.margin && l.size > 0.)
        .map(|l| (l.size, l.text.chars().count()))
        .collect::<Vec<_>>();
    sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: usize = sizes.iter().map(|s| s.1).sum();
    let mut seen = 0;
    for (size, n) in sizes {
        seen += n;
        if seen * 2 >= total {
            return size;
        }
    }
    0.
}

// Poppler can put a heading in the same block as the paragraph after it.
fn breaks(lines: &[Line], j: usize, widest: f64, open: usize) -> bool {
    let (a, b) = (&lines[j - 1], &lines[j]);
    let (ea, eb) = (explicit(&a.text), explicit(&b.text));
    let resized = a.size > 0. && b.size > 0. && a.size.max(b.size) >= a.size.min(b.size) * 1.15;
    // A short or capitalized line after "Chapter 3" is that chapter's title.
    let titled = j >= 2 && open == 1 && explicit(&lines[j - 2].text) && !ea && {
        let letters = a.text.chars().filter(|c| c.is_alphabetic());
        heading_like(&a.text)
            && !a.text.ends_with('.')
            && (letters.clone().count() >= 3 && letters.clone().all(char::is_uppercase)
                || a.bbox[2] - a.bbox[0] <= widest * 0.6)
    };
    resized
        || a.margin != b.margin
        || (eb && !ea && sentence_end(&a.text))
        || (ea && !eb && open == 1)
        || titled
}

fn units(blocks: Vec<(usize, Vec<Line>)>) -> Vec<Unit> {
    let mut out = vec![];
    for (page, lines) in blocks {
        let widest = lines
            .iter()
            .map(|l| l.bbox[2] - l.bbox[0])
            .fold(0., f64::max);
        let fresh = || Unit {
            page,
            margin: true,
            ..Default::default()
        };
        let mut unit = fresh();
        let mut weight = 0.;
        for (j, l) in lines.iter().enumerate() {
            if j > 0 && breaks(&lines, j, widest, unit.lines) {
                out.push(std::mem::replace(&mut unit, fresh()));
                weight = 0.;
            }
            // Rejoin words hyphenated at a line break, but keep "pre-1990".
            if unit.text.ends_with('-') {
                if l.text.starts_with(char::is_lowercase) {
                    unit.text.pop();
                }
            } else if !unit.text.is_empty() {
                unit.text.push(' ')
            }
            unit.boxes.push((unit.text.len(), l.bbox));
            unit.text += &l.text;
            let n = l.text.chars().count() as f64;
            unit.size = (unit.size * weight + l.size * n) / (weight + n).max(1.);
            weight += n;
            unit.lines += 1;
            unit.margin &= l.margin;
            unit.running |= l.running;
        }
        out.push(unit);
    }
    out.retain(|u| !u.text.is_empty());
    out
}

fn outline(path: &Path) -> Vec<Entry> {
    let Ok(xml) = run(
        Command::new("pdftohtml")
            .args([
                "-xml", "-stdout", "-i", "-hidden", "-q", "-f", "1", "-l", "1",
            ])
            .arg(path),
        16_000_000,
    ) else {
        return vec![];
    };
    parse_outline(&String::from_utf8_lossy(&xml)).unwrap_or_default()
}

pub(super) fn parse_outline(xml: &str) -> Result<Vec<Entry>> {
    use quick_xml::{Reader, events::Event};
    // Page text is escaped, so the first tag is the outline.
    let Some(at) = xml.find("<outline>") else {
        return Ok(vec![]);
    };
    let mut r = Reader::from_str(&xml[at..]);
    let (mut depth, mut out, mut item) = (0, vec![], None::<Entry>);
    loop {
        match r.read_event()? {
            Event::Start(e) if e.name().as_ref() == b"outline" => depth += 1,
            Event::End(e) if e.name().as_ref() == b"outline" => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Event::Start(e) if e.name().as_ref() == b"item" => {
                let page = e
                    .try_get_attribute("page")?
                    .and_then(|a| a.unescape_value().ok()?.parse().ok());
                item = Some(Entry {
                    level: depth - 1,
                    title: String::new(),
                    page,
                });
            }
            Event::Text(t) => {
                if let Some(i) = &mut item {
                    i.title += &t.unescape()?
                }
            }
            Event::End(e) if e.name().as_ref() == b"item" => {
                if let Some(mut i) = item.take() {
                    i.title = clean(&i.title);
                    out.push(i)
                }
            }
            Event::Eof => break,
            _ => (),
        }
    }
    Ok(out)
}

fn locate(units: &[Unit], page: usize, from: usize, title: &str) -> Option<usize> {
    let t = norm(title);
    let (mut near, mut long) = (None, None);
    for k in (from..units.len())
        .skip_while(|&k| units[k].page < page)
        .take_while(|&k| units[k].page == page)
    {
        let u = norm(&units[k].text);
        if u == t {
            return Some(k);
        }
        if t.len() < 4 || u.len() < 4 {
            continue;
        }
        if units[k].lines <= 3
            && (u.starts_with(&t)
                || t.starts_with(&u)
                || (u.ends_with(&t) && u.len() <= t.len() + 8)
                || (t.ends_with(&u) && t.len() <= u.len() + 12))
        {
            near = near.or(Some(k));
        }
        if u.starts_with(&t) {
            long = long.or(Some(k));
        }
    }
    near.or(long)
}

fn resolve(units: &[Unit], list: &[&Entry], pages: usize) -> Option<Vec<Start>> {
    let list = list
        .iter()
        .filter(|e| !e.title.is_empty() && e.page.is_some_and(|p| (1..=pages).contains(&p)))
        .collect::<Vec<_>>();
    // Bookmarks that only name pages say nothing about chapters.
    if list.len() < 2
        || list.iter().filter(|e| PAGE_MARK.is_match(&e.title)).count() * 5 >= list.len() * 4
    {
        return None;
    }
    let mut starts: Vec<(usize, String, bool)> = vec![];
    let mut disordered = 0;
    for e in &list {
        let page = e.page.unwrap() - 1;
        if starts.last().is_some_and(|s| units[s.0].page > page) {
            disordered += 1;
            continue;
        }
        let from = starts.last().map_or(0, |s| s.0 + s.2 as usize);
        let found = locate(units, page, from, &e.title).map(|k| (k, true));
        let (unit, matched) =
            found.unwrap_or_else(|| (units.partition_point(|u| u.page < page), false));
        if unit == units.len() {
            continue;
        }
        match starts.last_mut() {
            Some(last) if last.0 >= unit => {
                if matched || !last.2 {
                    *last = (unit, e.title.clone(), matched)
                }
            }
            _ => starts.push((unit, e.title.clone(), matched)),
        }
    }
    // An outline that stops early, such as front matter only, is incomplete.
    let last_page = starts.last().map_or(0, |s| units[s.0].page + 1);
    (disordered * 4 <= list.len() && starts.len() >= 2 && (pages < 10 || last_page * 5 > pages))
        .then(|| {
            starts
                .into_iter()
                .map(|(unit, title, _)| Start { unit, title })
                .collect()
        })
}

fn from_outline(units: &[Unit], entries: &[Entry], pages: usize) -> Option<Vec<Start>> {
    let children = |i: usize| -> Vec<usize> {
        let level = entries[i].level;
        (i + 1..entries.len())
            .take_while(|&j| entries[j].level > level)
            .filter(|&j| entries[j].level == level + 1)
            .collect()
    };
    let mut level: Vec<usize> = (0..entries.len())
        .filter(|&i| entries[i].level == 0)
        .collect();
    let mut lead = vec![];
    // A single top entry, usually the book title, wraps the chapters.
    while let &[only] = level.as_slice() {
        let c = children(only);
        if c.is_empty() {
            break;
        }
        lead.push(only);
        level = c;
    }
    let (mut flat, mut nested) = (lead.clone(), lead);
    for &i in &level {
        flat.push(i);
        nested.push(i);
        let c = children(i);
        let chapters = c
            .iter()
            .filter(|&&j| CHAPTER_WORD.is_match(&entries[j].title))
            .count();
        // Parts list their chapters; chapters list sections, which stay inside.
        if !c.is_empty() && (PART.is_match(&entries[i].title) || chapters * 2 >= c.len()) {
            nested.extend(c)
        }
    }
    [nested, flat].into_iter().find_map(|list| {
        let list = list.iter().map(|&i| &entries[i]).collect::<Vec<_>>();
        resolve(units, &list, pages)
    })
}

fn typography(units: &[Unit], big: &[bool], top: &[bool], limit: usize) -> Option<Vec<usize>> {
    let mut cands = (0..units.len()).filter(|&k| big[k]).collect::<Vec<_>>();
    cands.sort_by(|&a, &b| units[b].size.total_cmp(&units[a].size));
    let mut levels: Vec<Vec<usize>> = vec![];
    for k in cands {
        match levels.last_mut() {
            Some(l) if units[k].size >= units[l[0]].size * 0.94 => l.push(k),
            _ => levels.push(vec![k]),
        }
    }
    // The largest repeated heading size marks chapters.
    let primary = levels.iter().position(|l| l.len() >= 2)?;
    let first = *levels[primary].iter().min()?;
    let mut chosen = levels[primary].clone();
    // A larger heading before the first chapter, such as the title, names the front matter.
    chosen.extend(levels[..primary].iter().flatten().filter(|&&k| k < first));
    if chosen.len() > limit {
        return None;
    }
    // Smaller headings that open pages, such as chapters within parts.
    for l in &levels[primary + 1..] {
        if l.len() >= 2
            && l.iter().filter(|&&k| top[k]).count() * 3 >= l.len() * 2
            && chosen.len() + l.len() <= limit
        {
            chosen.extend(l)
        }
    }
    chosen.sort_unstable();
    Some(chosen)
}

/// Joins labels such as "Chapter 3" to the title beside them.
fn group(units: &[Unit], chosen: &[usize], heading: &[bool]) -> Vec<(Start, usize)> {
    let picked: HashSet<usize> = chosen.iter().copied().collect();
    let same = |a: usize, b: usize| units[a].page == units[b].page;
    let mut out: Vec<(Start, usize)> = vec![];
    let mut free = 0;
    for &k in chosen {
        if k < free {
            continue;
        }
        let mut first = k;
        if k > free && same(k - 1, k) && heading[k - 1] && label(&units[k - 1].text).is_some() {
            first = k - 1
        }
        let mut last = k;
        while last - first < 2 && last + 1 < units.len() && same(last, last + 1) {
            let next = &units[last + 1];
            let similar = picked.contains(&(last + 1))
                && next.size >= units[k].size * 0.94
                && next.size <= units[k].size / 0.94;
            if explicit(&next.text)
                || !title_like(next)
                || !(label(&units[last].text).is_some() || similar)
            {
                break;
            }
            last += 1;
        }
        let mut title = String::new();
        for u in &units[first..=last] {
            if !title.is_empty() {
                title += match label(&title) {
                    None => " ",
                    Some(_) if title.ends_with(['.', ':']) => " ",
                    Some(false) => ". ",
                    Some(true) => ": ",
                };
            }
            title += &u.text;
        }
        free = last + 1;
        // A margin line repeating the previous chapter title is a running head.
        if units[first].margin && out.last().is_some_and(|g| norm(&g.0.title) == norm(&title)) {
            continue;
        }
        let title = title.chars().take(200).collect();
        out.push((Start { unit: first, title }, last));
    }
    out
}

fn from_layout(units: &[Unit], body: f64, limit: usize) -> Vec<Start> {
    let n = units.len();
    let shaped = |k: usize| {
        let u = &units[k];
        let tiny = u.text.chars().filter(|c| c.is_alphanumeric()).count() < 2;
        // A drop capital continues into lowercase text.
        let dropped = units
            .get(k + 1)
            .is_some_and(|v| v.page == u.page && v.text.starts_with(char::is_lowercase));
        u.lines <= 3
            && !u.running
            && heading_like(&u.text)
            && !(tiny && (dropped || label(&u.text) != Some(false)))
    };
    let mut big = (0..n)
        .map(|k| body > 0. && units[k].size >= body * HEADING_RATIO && shaped(k))
        .collect::<Vec<_>>();
    let mut named = (0..n)
        .map(|k| units[k].lines <= 2 && shaped(k) && explicit(&units[k].text))
        .collect::<Vec<_>>();
    // Roman numerals standing alone count when they run in sequence.
    let romans = (0..n)
        .filter(|&k| units[k].lines == 1 && shaped(k))
        .filter_map(|k| {
            let t = units[k].text.trim_end_matches('.');
            (t == t.to_ascii_uppercase()).then(|| Some((k, roman(t)?)))?
        })
        .collect::<Vec<_>>();
    if romans.len() >= 2
        && romans
            .windows(2)
            .all(|w| w[1].1 == w[0].1 + 1 || w[1].1 == 1)
    {
        for (k, _) in romans {
            named[k] = true
        }
    }
    // Contents pages list headings without starting them.
    // Units arrive in page order, so each page is one contiguous run.
    let mut start = 0;
    while start < n {
        let end = (start..n)
            .find(|&k| units[k].page != units[start].page)
            .unwrap_or(n);
        let listed = (start..end).filter(|&k| named[k]).count();
        let titled = (start..end).any(|k| {
            matches!(
                norm(&units[k].text).as_str(),
                "contents" | "tableofcontents"
            )
        });
        if titled || (listed >= 3 && listed * 4 >= (end - start) * 3) {
            big[start..end].fill(false);
            named[start..end].fill(false);
        }
        start = end;
    }
    let heading = (0..n).map(|k| big[k] || named[k]).collect::<Vec<_>>();
    let mut top = vec![false; n];
    let mut open = true;
    for k in 0..n {
        if k == 0 || units[k].page != units[k - 1].page {
            open = true
        }
        top[k] = open;
        open &= heading[k] || units[k].margin;
    }
    let named = (0..n).filter(|&k| named[k]).collect::<Vec<_>>();
    let sized = typography(units, &big, &top, limit)
        .map(|t| group(units, &t, &heading))
        .filter(|g| g.len() <= limit);
    let starts = match sized {
        // Sizes win when they agree with explicit headings or there are none.
        Some(g)
            if named.len() < 2 || {
                // Groups are sorted, so find the last one starting at or before k.
                let covered = named
                    .iter()
                    .filter(|&&k| {
                        let i = g.partition_point(|(s, _)| s.unit <= k);
                        i > 0 && k <= g[i - 1].1
                    })
                    .count();
                covered * 2 >= named.len()
            } =>
        {
            g
        }
        _ if named.len() >= 2 => group(units, &named, &heading),
        _ => return vec![],
    };
    if starts.len() < 2 {
        return vec![];
    }
    starts.into_iter().map(|g| g.0).collect()
}

pub(super) fn chapters(units: &[Unit], pages: usize, body: f64, outline: &[Entry]) -> Vec<Start> {
    let limit = 8.max(pages * 2 / 3 + 2);
    from_outline(units, outline, pages).unwrap_or_else(|| from_layout(units, body, limit))
}

impl Extracted {
    pub(super) fn pdf(&mut self, path: &Path) -> Result<()> {
        let xml = run(
            Command::new("pdftotext")
                .arg("-bbox-layout")
                .arg(path)
                .arg("-"),
            96_000_000,
        )?;
        let doc = Html::parse_document(std::str::from_utf8(&xml)?);
        let (pages, blocks) = read(&doc);
        let body = body_size(&blocks);
        let units = units(blocks);
        let mut starts = chapters(&units, pages, body, &outline(path))
            .into_iter()
            .peekable();
        for (k, u) in units.iter().enumerate() {
            while let Some(s) = starts.next_if(|s| s.unit == k) {
                self.chapter(&s.title)
            }
            // Collapse table-of-contents dot leaders (". . . . .") before sentence splitting
            // so hundreds of bare dots are never emitted as spoken sentences.
            let line = if DOT_LEADER_RUN.is_match(&u.text) {
                clean(&DOT_LEADER_RUN.replace_all(&u.text, " "))
            } else {
                u.text.clone()
            };
            if line.is_empty() {
                continue;
            }
            self.add(&line, |part, pos, _| {
                let mut area = [1.0_f64, 1., 0., 0.];
                for (j, (start, b)) in u.boxes.iter().enumerate() {
                    if *start >= pos + part.len()
                        || u.boxes.get(j + 1).is_some_and(|(k, _)| *k <= pos)
                    {
                        continue;
                    }
                    for a in 0..2 {
                        area[a] = area[a].min(b[a]);
                        area[a + 2] = area[a + 2].max(b[a + 2])
                    }
                }
                if area[0] > area[2]
                    && let Some((_, first)) = u.boxes.first()
                {
                    area = *first;
                }
                json!({"pdf":{"page_number":u.page+1,"bbox":area}})
            });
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
