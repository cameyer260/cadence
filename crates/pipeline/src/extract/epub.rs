use super::{BLOCKS, Extracted, clean, cover, sel, text, unzip};
use anyhow::{Context, Result, ensure};
use indexmap::IndexMap;
use percent_encoding::percent_decode_str;
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use scraper::{ElementRef, Html};
use serde_json::json;
use std::{collections::HashMap, path::Path};

fn attr(e: &BytesStart<'_>, key: &str) -> String {
    e.try_get_attribute(key)
        .ok()
        .flatten()
        .and_then(|a| a.unescape_value().ok().map(|v| v.into_owned()))
        .unwrap_or_default()
}

// Links in the package, nav and NCX each have their own base directory.
fn resolve(base: &str, link: &str) -> Option<(String, String)> {
    let (file, fragment) = link.split_once('#').unwrap_or((link, ""));
    let file = percent_decode_str(file).decode_utf8().ok()?;
    let fragment = percent_decode_str(fragment)
        .decode_utf8()
        .ok()?
        .into_owned();
    if file.is_empty() {
        return Some((base.into(), fragment));
    }
    if file.starts_with('/') || file.contains([':', '\\']) {
        return None;
    }
    let root = base.rsplit_once('/').map_or("", |p| p.0);
    let mut parts = vec![];
    for part in root.split('/').chain(file.split('/')) {
        match part {
            "" | "." => (),
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some((parts.join("/"), fragment))
}

struct Item {
    href: String,
    image: bool,
}

#[derive(Default)]
struct Link {
    href: String,
    title: String,
    depth: usize,
}

fn html_links(xml: &str) -> Vec<Link> {
    let doc = Html::parse_document(xml);
    doc.select(&sel("nav a[href]"))
        .filter_map(|a| {
            let nav = a
                .ancestors()
                .filter_map(ElementRef::wrap)
                .find(|e| e.value().name() == "nav")?;
            let types = nav.attr("epub:type").unwrap_or_default();
            if types
                .split_whitespace()
                .any(|s| matches!(s, "landmarks" | "page-list"))
                || !(types.split_whitespace().any(|s| s == "toc")
                    || nav.attr("role") == Some("doc-toc"))
            {
                return None;
            }
            Some(Link {
                href: a.attr("href")?.to_string(),
                title: text(a),
                depth: a
                    .ancestors()
                    .filter_map(ElementRef::wrap)
                    .filter(|e| e.value().name() == "li")
                    .count(),
            })
        })
        .collect()
}

// Record a point on entry, before its children. Read only its own label and target.
fn ncx_links(xml: &str) -> Result<Vec<Link>> {
    let mut r = Reader::from_str(xml);
    let mut links = Vec::new();
    let mut stack = Vec::<usize>::new();
    let mut label = false;
    loop {
        match r.read_event()? {
            Event::Start(e) if e.local_name().as_ref() == b"navPoint" => {
                stack.push(links.len());
                links.push(Link {
                    depth: stack.len(),
                    ..Default::default()
                });
            }
            Event::End(e) if e.local_name().as_ref() == b"navPoint" => {
                stack.pop();
            }
            Event::Start(e) if e.local_name().as_ref() == b"navLabel" => label = true,
            Event::End(e) if e.local_name().as_ref() == b"navLabel" => label = false,
            Event::Text(t) if label => {
                if let Some(&index) = stack.last() {
                    links[index].title.push_str(&t.unescape()?);
                }
            }
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == b"content" => {
                if let Some(&index) = stack.last() {
                    links[index].href = attr(&e, "src");
                }
            }
            Event::Eof => break,
            _ => (),
        }
    }
    Ok(links)
}

// Keep TOC order for label selection. The spine and block order govern
// narration and quote positions even if a publisher lists links out of order.
type Toc = IndexMap<String, Link>;

fn clean_toc_title(title: &str) -> String {
    let t = clean(title);
    // Strip trailing dot leaders from print-derived NCX entries such as "Introduction........".
    let trimmed = t.trim_end_matches(['.', ' ', '\u{2026}']);
    if t.len() >= trimmed.len() + 4 && !trimmed.is_empty() {
        trimmed.to_owned()
    } else {
        t
    }
}

fn navigation(
    path: &Path,
    items: &HashMap<String, Item>,
    mut nav: Vec<(bool, String)>,
) -> HashMap<String, Toc> {
    let mut documents = HashMap::<String, Toc>::new();
    nav.sort_by_key(|(ncx, _)| *ncx);
    for (ncx, id) in nav {
        let Some(item) = items.get(&id) else { continue };
        let Ok(bytes) = unzip(path, &item.href) else {
            continue;
        };
        let xml = String::from_utf8_lossy(&bytes);
        let links = if ncx {
            ncx_links(&xml).unwrap_or_default()
        } else {
            html_links(&xml)
        };
        let mut local = HashMap::<String, Toc>::new();
        for mut link in links {
            link.title = clean_toc_title(&link.title);
            if link.title.is_empty() || link.href.is_empty() {
                continue;
            }
            let Some((file, fragment)) = resolve(&item.href, &link.href) else {
                continue;
            };
            let toc = local.entry(file).or_default();
            // A part and its first chapter often share a target. Keep the most
            // specific name while preserving the first entry at equal depth.
            if toc.get(&fragment).is_none_or(|old| old.depth < link.depth) {
                toc.insert(fragment, link);
            }
        }
        // Prefer the EPUB3 TOC. Use NCX for books or documents without one.
        for (file, toc) in local {
            documents.entry(file).or_insert(toc);
        }
    }
    documents
}

fn footnote(e: ElementRef<'_>) -> bool {
    if [("epub:type", "noteref"), ("role", "doc-noteref")]
        .iter()
        .any(|(attr, token)| {
            e.attr(attr)
                .is_some_and(|v| v.split_whitespace().any(|s| s == *token))
        })
    {
        return true;
    }
    if e.value().name() != "a" {
        return false;
    }
    let Some(href) = e.attr("href") else {
        return false;
    };
    let mark = text(e);
    let bracketed = (mark.starts_with('[') && mark.ends_with(']'))
        || (mark.starts_with('(') && mark.ends_with(')'));
    let max_len = if bracketed { 6 } else { 4 };
    if mark.is_empty()
        || mark.chars().count() > max_len
        || !mark
            .chars()
            .all(|c| c.is_ascii_digit() || "[]()*†‡§¶#".contains(c))
    {
        return false;
    }
    let sup = |x: ElementRef<'_>| x.value().name() == "sup";
    if e.ancestors().filter_map(ElementRef::wrap).any(sup)
        || e.descendants().filter_map(ElementRef::wrap).any(sup)
    {
        return true;
    }
    let note_hint = [Some(href), e.attr("id"), e.attr("class")]
        .into_iter()
        .flatten()
        .any(|v| {
            let lower = v.to_ascii_lowercase();
            lower.contains("note")
                || lower.contains("fn")
                || lower.contains("ftn")
                || lower.contains("nref")
        });
    href.contains('#') && (bracketed || note_hint)
}

struct Line<'a> {
    text: String,
    title: Option<&'a str>,
}

// Only a TOC target can interrupt inline text. Carry an empty anchor forward
// to the first nonempty block, even across closing or image-only elements.
fn block_lines<'a>(root: ElementRef<'_>, toc: &'a Toc) -> Vec<Line<'a>> {
    let mut out = vec![];
    let mut buf = String::new();
    let mut pending = None;
    let mut flush = |buf: &mut String, title: &mut Option<&'a str>| {
        let line = clean(buf);
        if !line.is_empty() {
            out.push(Line {
                text: line,
                title: title.take(),
            });
        }
        buf.clear();
    };
    let mut stack = vec![(*root, false)];
    while let Some((node, closing)) = stack.pop() {
        if let Some(t) = node.value().as_text() {
            buf.push_str(t);
            continue;
        }
        let Some(e) = ElementRef::wrap(node) else {
            continue;
        };
        let name = e.value().name();
        let block = BLOCKS.contains(&name);
        if block {
            flush(&mut buf, &mut pending);
        }
        if closing
            || matches!(name, "script" | "style" | "rt" | "rp" | "svg" | "template")
            || footnote(e)
        {
            continue;
        }
        if let Some(id) = e
            .attr("id")
            .or_else(|| e.attr("xml:id"))
            .or_else(|| e.attr("name").filter(|_| name == "a"))
            && !id.is_empty()
            && let Some(link) = toc.get(id)
        {
            flush(&mut buf, &mut pending);
            pending = Some(&link.title);
        }
        if name == "br" {
            buf.push(' ');
            continue;
        }
        if block {
            stack.push((node, true));
        }
        stack.extend(node.children().rev().map(|c| (c, false)));
    }
    flush(&mut buf, &mut pending);
    out
}

impl Extracted {
    pub(super) fn epub(&mut self, path: &Path) -> Result<()> {
        let xml = String::from_utf8(unzip(path, "META-INF/container.xml")?)?;
        let container = Html::parse_document(&xml);
        let opf = container
            .select(&sel("rootfile"))
            .find_map(|x| x.attr("full-path"))
            .context("missing package")?;
        let package = String::from_utf8(unzip(path, opf)?)?;
        let mut r = Reader::from_str(&package);
        let mut items = HashMap::new();
        let mut spine = vec![];
        let mut nav = vec![];
        let mut cover_ids = vec![];
        let mut field = String::new();
        loop {
            match r.read_event()? {
                Event::Start(e) | Event::Empty(e) => {
                    field = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                    match field.as_str() {
                        "item" => {
                            let id = attr(&e, "id");
                            let props = attr(&e, "properties");
                            let media = attr(&e, "media-type");
                            let href = attr(&e, "href");
                            let ncx = media == "application/x-dtbncx+xml" || href.ends_with(".ncx");
                            if props.split_whitespace().any(|x| x == "nav") || ncx {
                                nav.push((ncx, id.clone()));
                            }
                            if props.split_whitespace().any(|x| x == "cover-image") {
                                cover_ids.insert(0, id.clone());
                            }
                            if let Some((href, _)) = resolve(opf, &href) {
                                items.insert(
                                    id,
                                    Item {
                                        href,
                                        image: media.starts_with("image/"),
                                    },
                                );
                            }
                        }
                        "itemref" if attr(&e, "linear") != "no" => spine.push(attr(&e, "idref")),
                        "meta" if attr(&e, "name") == "cover" => {
                            cover_ids.push(attr(&e, "content"))
                        }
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
            && let Some(img) = cover_ids
                .iter()
                .filter_map(|id| items.get(id))
                .find(|i| i.image)
            && let Ok(bytes) = unzip(path, &img.href)
        {
            let _ = cover(dir, &bytes);
        }
        ensure!(spine.len() <= 4000, "too many spine entries");
        let titles = navigation(path, &items, nav);
        let mut total = 0;
        for id in spine {
            let item = items.get(&id).context("broken EPUB spine")?;
            if item.image {
                continue;
            }
            let body = String::from_utf8(unzip(path, &item.href)?)
                .context("encrypted or non UTF-8 EPUB")?;
            total += body.len();
            ensure!(total <= 120_000_000, "EPUB too large");
            let empty = Toc::default();
            self.spine_document(&body, &item.href, titles.get(&item.href).unwrap_or(&empty));
        }
        Ok(())
    }

    fn spine_document(&mut self, body: &str, href: &str, toc: &Toc) {
        let doc = Html::parse_document(body);
        let Some(root) = doc.select(&sel("body")).next() else {
            return;
        };
        let lines = block_lines(root, toc);
        if lines.is_empty() {
            return;
        }
        if lines[0].title.is_none() {
            let title = toc
                .get("")
                .or_else(|| {
                    // Some older editions link to an ID missing from the book.
                    // Retain the TOC label when no fragment actually resolves.
                    if lines.iter().all(|l| l.title.is_none()) {
                        toc.first().map(|(_, link)| link)
                    } else {
                        None
                    }
                })
                .map(|l| l.title.clone())
                .or_else(|| {
                    doc.select(&sel("h1,h2,h3"))
                        .map(text)
                        .find(|s| !s.is_empty())
                })
                .or_else(|| doc.select(&sel("title")).map(text).find(|s| !s.is_empty()))
                .unwrap_or_else(|| format!("Section {}", self.manifest.chapters.len() + 1));
            self.chapter(&title);
        }
        let all = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let mut base = 0;
        for line in lines {
            if let Some(title) = line.title {
                self.chapter(title);
            }
            self.add(&line.text, |part, pos, _| {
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
            base += line.text.len() + 1;
        }
    }
}
