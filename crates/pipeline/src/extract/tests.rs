use super::*;
use std::fs;

fn texts(x: &Extracted) -> Vec<&str> {
    x.manifest
        .sentences
        .iter()
        .map(|s| s.text.as_str())
        .collect()
}
fn text_doc(body: &str, format: &str) -> Extracted {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(format!("source.{format}")), body).unwrap();
    extract(dir.path(), format).unwrap()
}

#[test]
fn sentences_respect_punctuation_quotes_and_abbreviations() {
    let cases: &[(&str, &[&str])] = &[
        (
            "It cost 3.14 dollars. Then it rose to 2.5! Did it? Yes.",
            &[
                "It cost 3.14 dollars.",
                "Then it rose to 2.5!",
                "Did it?",
                "Yes.",
            ],
        ),
        (
            "“Mr. Smith left,” she said. (Dr. Jones stayed.) The end.",
            &[
                "“Mr. Smith left,” she said.",
                "(Dr. Jones stayed.)",
                "The end.",
            ],
        ),
        (
            "She whispered, “He told me ‘go.’” Then she left.",
            &["She whispered, “He told me ‘go.’”", "Then she left."],
        ),
        (
            "He said \"Stop.\" Nobody moved. J. R. R. Tolkien wrote it, e.g. this one.",
            &[
                "He said \"Stop.\"",
                "Nobody moved.",
                "J. R. R. Tolkien wrote it, e.g. this one.",
            ],
        ),
        (
            "Sammy Davis Jr. sang. Mt. Fuji rose.",
            &["Sammy Davis Jr. sang.", "Mt. Fuji rose."],
        ),
        (
            "「こんにちは。」と言った。次の文です！最後？",
            &["「こんにちは。」と言った。", "次の文です！", "最後？"],
        ),
    ];
    for (input, want) in cases {
        assert_eq!(split(input), *want, "{input}");
    }
}

#[test]
fn long_unicode_lines_split_on_char_boundaries() {
    let mixed = format!("{}🍎and more.", "a".repeat(449));
    let parts = split(&mixed);
    assert_eq!(parts.concat(), mixed);
    assert!(parts.iter().all(|p| p.len() <= 450));
    let cjk = "漢".repeat(400);
    let parts = split(&cjk);
    assert!(parts.len() > 1);
    assert_eq!(parts.concat(), cjk);
    assert!(parts.iter().all(|p| p.len() <= 450));
    let words = "naïve café ".repeat(120);
    let parts = split(&words);
    assert!(parts.iter().all(|p| p.len() <= 450 && !p.starts_with(' ')));
    assert_eq!(parts.join(" "), words.trim());
    assert!(
        parts
            .iter()
            .all(|p| !p.ends_with("caf") && !p.starts_with('é'))
    );
}

#[test]
fn markdown_joins_wrapped_lines_and_skips_markup() {
    let md = "Title\n=====\n\n# Part One #\n\nThis sentence is hard\nwrapped across lines. A second\none follows.\n\n---\n\n* * *\n\n>Quoted *without* a space.\n> > Nested **quote**.\n\n- An item that\n  continues.\n- Second \\*literal\\* item.\n\nMath like 2 * 3 * 4 stays.\n\n## Part Two\n\n```\nlet x = 1;\n```\n\n| A | B |\n|---|---|\n| one | two |\n";
    let x = text_doc(md, "md");
    assert_eq!(
        texts(&x),
        [
            "Title",
            "Part One",
            "This sentence is hard wrapped across lines.",
            "A second one follows.",
            "Quoted without a space.",
            "Nested quote.",
            "An item that continues.",
            "Second *literal* item.",
            "Math like 2 * 3 * 4 stays.",
            "Part Two",
            "let x = 1;",
            "A",
            "B",
            "one",
            "two",
        ]
    );
    let titles: Vec<_> = x
        .manifest
        .chapters
        .iter()
        .map(|c| c.title.as_str())
        .collect();
    assert_eq!(titles, ["Title", "Part One", "Part Two"]);
    let s = &x.manifest.sentences;
    assert_eq!(s[2].paragraph_index, s[3].paragraph_index);
    assert_eq!(x.manifest.chapters[1].sentence_start, 1);
    assert_eq!(x.manifest.chapters[1].sentence_end, 8);
    for (i, s) in s.iter().enumerate() {
        assert_eq!(s.id, i);
        assert_eq!(s.anchor["markdown"]["element_id"], format!("s{i}"));
    }
}

#[test]
fn plain_text_joins_hard_wrapped_paragraphs() {
    let txt = "CHAPTER I\n\nIt was a dark and\nstormy night. The rain\nfell.\nA new line paragraph.\n\nNext *para* [x](y).\n";
    let x = text_doc(txt, "txt");
    assert_eq!(
        texts(&x),
        [
            "CHAPTER I",
            "It was a dark and stormy night.",
            "The rain fell.",
            "A new line paragraph.",
            "Next *para* [x](y).",
        ]
    );
    let p: Vec<_> = x
        .manifest
        .sentences
        .iter()
        .map(|s| s.paragraph_index)
        .collect();
    assert_eq!(p, [0, 1, 1, 2, 3]);
}

fn epub(files: &[(&str, &str)]) -> (tempfile::TempDir, Extracted) {
    epub_files(files, None)
}
fn epub_files(
    files: &[(&str, &str)],
    image: Option<(&str, &[u8])>,
) -> (tempfile::TempDir, Extracted) {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    for (name, body) in files {
        let p = d.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let mut names: Vec<_> = files.iter().map(|f| f.0).collect();
    if let Some((name, bytes)) = image {
        fs::write(d.join(name), bytes).unwrap();
        names.push(name);
    }
    assert!(
        Command::new("zip")
            .current_dir(d)
            .arg("-q")
            .arg("source.epub")
            .args(&names)
            .status()
            .unwrap()
            .success()
    );
    let x = extract(d, "epub").unwrap();
    (dir, x)
}

#[test]
fn epub_inline_formatting_breaks_nesting_and_navigation() {
    let opf = r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>
      The  Odd &amp; Book </dc:title><dc:creator>A. Writer</dc:creator></metadata>
      <manifest><item id="nav" href="nav.xhtml" properties="nav" media-type="application/xhtml+xml"/>
      <item id="c1" href="text/c%201.xhtml" media-type="application/xhtml+xml"/>
      <item id="c2" href="text/c2.xhtml" media-type="application/xhtml+xml"/></manifest>
      <spine><itemref idref="nav" linear="no"/><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#;
    let nav = r##"<html xmlns:epub="http://www.idpf.org/2007/ops"><body>
      <nav epub:type="landmarks"><ol><li><a epub:type="bodymatter" href="text/c%201.xhtml">Start of Content</a></li></ol></nav>
      <nav epub:type="toc"><ol><li><a href="text/c%201.xhtml">Chapter <em>One</em></a></li><li><a href="text/c2.xhtml#top">Chapter Two</a></li></ol></nav>
      <nav epub:type="page-list"><ol><li><a href="text/c2.xhtml#p9">9</a></li></ol></nav></body></html>"##;
    let c1 = r##"<html xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ignored head</title><style>p{color:red}</style></head><body>
      <h1>Chapter <i>One</i></h1>
      <p>Roses are <b>red</b>,<br/>violets are blue.</p>
      <p>She<span>’</span>d say it<a epub:type="noteref" href="#n1">1</a> twice.</p>
      <div>Loose text in a div. <p>Inner paragraph.</p> Tail text.</div>
      <ul><li>Parent item <ul><li>Child item.</li></ul></li></ul>
      <p><ruby>漢<rp>(</rp><rt>かん</rt><rp>)</rp></ruby>字です。</p>
      <figure><svg><text>Axis label</text></svg><img src="a.png" alt="Alt text"/><figcaption>A caption.</figcaption></figure>
      <table><tr><th>Head</th></tr><tr><td>Cell.</td></tr></table>
      <script>var x = 1;</script></body></html>"##;
    let c2 = r#"<html><body>Bare body text. <h2>Not the title</h2></body></html>"#;
    let (_dir, x) = epub(&[
        (
            "META-INF/container.xml",
            r#"<container><rootfiles><rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#,
        ),
        ("OEBPS/book.opf", opf),
        ("OEBPS/nav.xhtml", nav),
        ("OEBPS/text/c 1.xhtml", c1),
        ("OEBPS/text/c2.xhtml", c2),
    ]);
    assert_eq!(x.title, "The Odd & Book");
    assert_eq!(x.author, "A. Writer");
    assert_eq!(
        texts(&x),
        [
            "Chapter One",
            "Roses are red, violets are blue.",
            "She’d say it twice.",
            "Loose text in a div.",
            "Inner paragraph.",
            "Tail text.",
            "Parent item",
            "Child item.",
            "漢字です。",
            "A caption.",
            "Head",
            "Cell.",
            "Bare body text.",
            "Not the title",
        ]
    );
    let titles: Vec<_> = x
        .manifest
        .chapters
        .iter()
        .map(|c| c.title.as_str())
        .collect();
    assert_eq!(titles, ["Chapter One", "Chapter Two"]);
    let s = &x.manifest.sentences;
    assert_eq!(s[0].anchor["epub"]["href"], "OEBPS/text/c 1.xhtml");
    assert_eq!(s[12].anchor["epub"]["href"], "OEBPS/text/c2.xhtml");
    assert_eq!(s[12].anchor["epub"]["progression"], 0.0);
    assert_eq!(s[1].anchor["epub"]["quote"]["prefix"], "Chapter One ");
    assert_eq!(x.manifest.chapters[1].sentence_start, 12);
}

fn pdf(pages: &[Vec<(f64, f64, String)>]) -> String {
    let sized: Vec<Vec<_>> = pages
        .iter()
        .map(|p| p.iter().map(|(x, y, t)| (12., *x, *y, t.clone())).collect())
        .collect();
    pdf_with(&sized, &[])
}
// Pages of (font size, x, y, text) and outline entries of (level, title, page index).
fn pdf_with(pages: &[Vec<(f64, f64, f64, String)>], outline: &[(usize, &str, usize)]) -> String {
    let n = pages.len();
    let root = 4 + 2 * n;
    let mut objs = vec![
        format!(
            "<< /Type /Catalog /Pages 2 0 R{} >>",
            if outline.is_empty() {
                String::new()
            } else {
                format!(" /Outlines {root} 0 R")
            }
        ),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {n} >>",
            (0..n)
                .map(|i| format!("{} 0 R", 4 + 2 * i))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    for (i, lines) in pages.iter().enumerate() {
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 600] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>", 5 + 2 * i));
        let stream = lines
            .iter()
            .map(|(s, x, y, t)| format!("BT /F1 {s} Tf {x} {y} Td ({t}) Tj ET"))
            .collect::<Vec<_>>()
            .join("\n");
        objs.push(format!(
            "<< /Length {} >>\nstream\n{stream}\nendstream",
            stream.len()
        ));
    }
    if !outline.is_empty() {
        // Object ids: root, then one per entry in order.
        let id = |i: usize| root + 1 + i;
        let parent = |i: usize| {
            (0..i)
                .rev()
                .find(|&j| outline[j].0 + 1 == outline[i].0)
                .map_or(root, id)
        };
        let siblings = |i: usize| -> Vec<usize> {
            (0..outline.len())
                .filter(|&j| outline[j].0 == outline[i].0 && parent(j) == parent(i))
                .collect()
        };
        let kids =
            |p: usize| -> Vec<usize> { (0..outline.len()).filter(|&j| parent(j) == p).collect() };
        let top = kids(root);
        objs.push(format!(
            "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {} >>",
            id(top[0]),
            id(*top.last().unwrap()),
            top.len()
        ));
        for (i, (_, title, page)) in outline.iter().enumerate() {
            let sib = siblings(i);
            let at = sib.iter().position(|&j| j == i).unwrap();
            let mut o = format!(
                "<< /Title ({title}) /Parent {} 0 R /Dest [{} 0 R /XYZ 0 600 0]",
                parent(i),
                4 + 2 * page
            );
            if at > 0 {
                o += &format!(" /Prev {} 0 R", id(sib[at - 1]));
            }
            if let Some(&next) = sib.get(at + 1) {
                o += &format!(" /Next {} 0 R", id(next));
            }
            let k = kids(id(i));
            if !k.is_empty() {
                o += &format!(
                    " /First {} 0 R /Last {} 0 R /Count {}",
                    id(k[0]),
                    id(*k.last().unwrap()),
                    k.len()
                );
            }
            objs.push(o + " >>");
        }
    }
    let mut out = "%PDF-1.4\n".to_owned();
    let mut offsets = vec![];
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let x = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
    for o in offsets {
        out += &format!("{o:010} 00000 n \n");
    }
    out + &format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n",
        objs.len() + 1
    )
}
fn pdf_doc(pages: &[Vec<(f64, f64, f64, String)>], outline: &[(usize, &str, usize)]) -> Extracted {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("source.pdf"), pdf_with(pages, outline)).unwrap();
    extract(dir.path(), "pdf").unwrap()
}
fn chapter_list(x: &Extracted) -> Vec<(String, usize, String)> {
    x.manifest
        .chapters
        .iter()
        .map(|c| {
            let s = &x.manifest.sentences[c.sentence_start];
            assert_eq!(s.chapter_index, c.index);
            (
                c.title.clone(),
                s.anchor["pdf"]["page_number"].as_u64().unwrap() as usize,
                s.text.clone(),
            )
        })
        .collect()
}
// Body lines of a page, 12 pt from y = 480 downward, after optional (size, text) headings at the top.
fn page(heads: &[(f64, &str)], body: &[&str]) -> Vec<(f64, f64, f64, String)> {
    let mut y = 520.;
    let mut v = vec![];
    for (s, t) in heads {
        v.push((*s, 40., y, t.to_string()));
        y -= s * 2.;
    }
    for t in body {
        v.push((12., 40., y, t.to_string()));
        y -= 14.;
    }
    v
}
fn chapters_of(x: &Extracted) -> Vec<(&str, usize)> {
    x.manifest
        .chapters
        .iter()
        .map(|c| (c.title.as_str(), c.sentence_start))
        .collect()
}
const PROSE: [&str; 3] = [
    "The river ran beside the road for a long while.",
    "Nobody spoke as the light faded over the hills.",
    "Morning came slowly and the travellers moved on.",
];

#[test]
fn pdf_drops_running_headers_and_rejoins_hyphens() {
    let bodies = [
        [
            "This is a known",
            "fact about hyphen-",
            "ation in print. Pre-",
            "1990 era.",
        ],
        ["Page two starts here.", "Another line of text.", "", ""],
        ["The third page.", "", "", ""],
        ["Final page text.", "", "", ""],
        ["Odd page five.", "", "", ""],
        ["Six.", "", "", ""],
        ["Seven.", "", "", ""],
    ];
    let n = bodies.len();
    let pages: Vec<Vec<(f64, f64, String)>> = bodies
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let header = if i % 2 == 0 {
                "The Book Title"
            } else {
                "Chapter Name"
            };
            let mut v = vec![
                (40., 580., header.to_owned()),
                (40., 15., format!("Page {} of {n}", i + 1)),
                (350., 15., (i + 1).to_string()),
            ];
            for (j, t) in b.iter().enumerate().filter(|x| !x.1.is_empty()) {
                v.push((40., 500. - 14. * j as f64, t.to_string()));
            }
            v
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("source.pdf"), pdf(&pages)).unwrap();
    let x = extract(dir.path(), "pdf").unwrap();
    assert_eq!(
        texts(&x),
        [
            "This is a known fact about hyphenation in print.",
            "Pre-1990 era.",
            "Page two starts here.",
            "Another line of text.",
            "The third page.",
            "Final page text.",
            "Odd page five.",
            "Six.",
            "Seven.",
        ]
    );
    let s = &x.manifest.sentences;
    assert_eq!(s[2].anchor["pdf"]["page_number"], 2);
    let b: Vec<f64> = serde_json::from_value(s[0].anchor["pdf"]["bbox"].clone()).unwrap();
    assert!(
        b[0] > 0.05 && b[0] < 0.15 && b[1] < b[3] && b[3] < 0.25,
        "{b:?}"
    );
    // No headings or outline: one chapter, not page groups.
    assert_eq!(chapters_of(&x), [("Beginning", 0)]);
}

#[test]
fn pdf_without_evidence_stays_one_chapter_past_fifteen_pages() {
    let pages: Vec<_> = (0..20)
        .map(|i| {
            let mut p = page(&[], &PROSE);
            p.push((10., 350., 15., (i + 1).to_string()));
            p
        })
        .collect();
    let x = pdf_doc(&pages, &[]);
    assert_eq!(chapters_of(&x), [("Beginning", 0)]);
    assert_eq!(x.manifest.sentences.len(), 60);
    for (i, s) in x.manifest.sentences.iter().enumerate() {
        assert_eq!(s.id, i);
        assert_eq!(s.anchor["pdf"]["page_number"], i / 3 + 1);
    }
}

#[test]
fn pdf_heading_sizes_mark_chapters_but_not_sections_or_running_heads() {
    let mut pages = vec![page(&[(28., "The Long Road")], &["A novel in two parts."])];
    for (n, name) in [(1, "Departure"), (2, "Arrival"), (3, "Home")] {
        for p in 0..3 {
            let mut v = if p == 0 {
                page(&[(20., &format!("Chapter {n}")), (20., name)], &PROSE)
            } else {
                // Section headings are larger than the body but smaller than chapters.
                page(&[(15., "A Short Section")], &PROSE)
            };
            // Running heads repeat the chapter name in the top margin.
            v.push((10., 40., 585., name.to_string()));
            pages.push(v);
        }
    }
    let x = pdf_doc(&pages, &[]);
    let got = chapter_list(&x);
    let titles: Vec<_> = got.iter().map(|c| (c.0.as_str(), c.1)).collect();
    assert_eq!(
        titles,
        [
            ("The Long Road", 1),
            ("Chapter 1: Departure", 2),
            ("Chapter 2: Arrival", 5),
            ("Chapter 3: Home", 8)
        ]
    );
    assert_eq!(got[1].2, "Chapter 1");
    assert!(
        x.manifest
            .sentences
            .iter()
            .any(|s| s.text == "A Short Section")
    );
}

#[test]
fn pdf_explicit_headings_skip_contents_and_body_mentions() {
    let pages = vec![
        page(
            &[],
            &[
                "Contents",
                "Chapter 1 The Storm 2",
                "Chapter 2 The Calm 3",
                "Chapter 3 After 4",
            ],
        ),
        // Uniform text puts each heading in the paragraph block below it.
        page(
            &[],
            &[
                "CHAPTER 1",
                "THE STORM",
                "Rain fell on the town all night.",
                "See Chapter 3 for more.",
            ],
        ),
        page(
            &[],
            &[
                "Wind followed the rain.",
                "Chapter 2: The Calm",
                "The sea went flat.",
            ],
        ),
        page(
            &[],
            &[
                "Chapter 3 is where it ends.",
                "CHAPTER III",
                "After",
                "It was quiet.",
            ],
        ),
    ];
    let x = pdf_doc(&pages, &[]);
    assert_eq!(
        chapter_list(&x)
            .iter()
            .map(|c| (c.0.as_str(), c.1, c.2.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                "Beginning",
                1,
                "Contents Chapter 1 The Storm 2 Chapter 2 The Calm 3 Chapter 3 After 4"
            ),
            ("CHAPTER 1: THE STORM", 2, "CHAPTER 1"),
            ("Chapter 2: The Calm", 3, "Chapter 2: The Calm"),
            ("CHAPTER III: After", 4, "CHAPTER III"),
        ]
    );
    assert!(
        x.manifest
            .sentences
            .iter()
            .any(|s| s.text == "See Chapter 3 for more.")
    );
    assert!(
        x.manifest
            .sentences
            .iter()
            .any(|s| s.text == "Chapter 3 is where it ends.")
    );
}

#[test]
fn pdf_chapters_can_start_mid_page_with_exact_boxes() {
    let mut p = page(&[(18., "Prologue")], &PROSE[..1]);
    p.push((18., 40., 380., "First Light".into()));
    p.push((12., 40., 340., PROSE[1].into()));
    p.push((12., 40., 326., PROSE[2].into()));
    let x = pdf_doc(&[p], &[]);
    assert_eq!(chapters_of(&x), [("Prologue", 0), ("First Light", 2)]);
    let s = &x.manifest.sentences;
    assert_eq!(s[2].text, "First Light");
    assert_eq!(s[2].chapter_index, 1);
    let b: Vec<f64> = serde_json::from_value(s[2].anchor["pdf"]["bbox"].clone()).unwrap();
    assert!(b[1] > 0.3 && b[3] < 0.4, "{b:?}");
    for (i, s) in s.iter().enumerate() {
        assert_eq!(s.id, i);
    }
}

#[test]
fn pdf_outline_wins_over_typography_and_page_bookmarks_do_not() {
    let pages = vec![
        page(&[(24., "Big Title")], &["Copyright page text."]),
        page(&[(12., "Opening")], &PROSE),
        // Two outline chapters share this page.
        page(&[(16., "Middle")], &PROSE[..1]),
        page(&[(24., "Big Title")], &PROSE),
    ];
    let outline = [
        (0, "The Book", 0),
        (1, "Part One", 1),
        (2, "Chapter 1 Opening", 1),
        (2, "Chapter 2 Middle", 2),
        (1, "Ending", 2),
    ];
    let mut pages = pages;
    pages[2].push((16., 40., 400., "Ending".into()));
    pages[2].push((12., 40., 370., PROSE[1].into()));
    let x = pdf_doc(&pages, &outline);
    assert_eq!(
        chapter_list(&x)
            .iter()
            .map(|c| (c.0.as_str(), c.1, c.2.as_str()))
            .collect::<Vec<_>>(),
        [
            ("The Book", 1, "Big Title"),
            ("Chapter 1 Opening", 2, "Opening"),
            ("Chapter 2 Middle", 3, "Middle"),
            ("Ending", 3, "Ending"),
        ]
    );
    // Bookmarks naming pages fall back to the layout, here the repeated large title.
    let marks = [
        (0, "Page 1", 0),
        (0, "Page 2", 1),
        (0, "Page 3", 2),
        (0, "Page 4", 3),
    ];
    let x = pdf_doc(&pages, &marks);
    assert_eq!(chapters_of(&x), [("Big Title", 0), ("Big Title", 10)]);
}

#[test]
fn pdf_outline_xml_keeps_levels_and_escapes() {
    let xml = "<pdf2xml><page><text>a &lt;outline&gt;</text></page><outline>\n<item page=\"1\">Part &amp; One</item>\n<outline>\n<item page=\"2\">Chapter  1</item>\n</outline>\n<item>No page</item>\n</outline></pdf2xml>";
    let e = pdf::parse_outline(xml).unwrap();
    let got: Vec<_> = e
        .iter()
        .map(|e| (e.level, e.title.as_str(), e.page))
        .collect();
    assert_eq!(
        got,
        [
            (0, "Part & One", Some(1)),
            (1, "Chapter 1", Some(2)),
            (0, "No page", None)
        ]
    );
}

#[test]
fn pdf_page_top_chapter_labels_on_every_page_are_kept() {
    // Twenty one-page chapters with the label in the top margin zone.
    let pages: Vec<_> = (1..=20)
        .map(|n| {
            let mut p = vec![(12., 40., 585., format!("Chapter {n}"))];
            p.extend(page(&[], &PROSE[..2]));
            p
        })
        .collect();
    let x = pdf_doc(&pages, &[]);
    let titles: Vec<_> = x
        .manifest
        .chapters
        .iter()
        .map(|c| c.title.as_str())
        .collect();
    assert_eq!(titles.len(), 20, "{titles:?}");
    assert_eq!(titles[19], "Chapter 20");
    assert_eq!(
        x.manifest.sentences[x.manifest.chapters[19].sentence_start].text,
        "Chapter 20"
    );
}

const CONTAINER: (&str, &str) = (
    "META-INF/container.xml",
    r#"<container><rootfiles><rootfile full-path="OPS/pkg.opf"/></rootfiles></container>"#,
);

#[test]
fn epub3_resolves_fragment_targets_and_nested_duplicates_by_full_path() {
    let opf = r#"<package><manifest>
        <item id="nav" properties="nav" href="toc/nav.xhtml"/>
        <item id="a" href="a/story.xhtml"/>
        <item id="b" href="b/story.xhtml"/>
        </manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
    let nav = r#"<nav epub:type="landmarks"><a href="../a/story.xhtml#one">Wrong</a></nav>
        <nav epub:type="toc"><ol>
        <li><a href="../a/story.xhtml#one">Part One</a><ol>
            <li><a href="../a/story.xhtml#one">The <em>First</em> Day</a></li>
            <li><a href="../a/./story.xhtml#day%202">The Second Day</a></li>
            <li><a href="../a/story.xhtml#third">The Third Day</a></li>
        </ol></li>
        <li><a href="../b/story.xhtml#one">Last Day</a></li>
        </ol></nav>
        <nav epub:type="page-list"><a href="../a/story.xhtml#page">2</a></nav>"#;
    let (_, x) = epub(&[
        CONTAINER,
        ("OPS/pkg.opf", opf),
        ("OPS/toc/nav.xhtml", nav),
        (
            "OPS/a/story.xhtml",
            r#"<body><section id="one"><h1>One</h1>
            <p>First. <span id="page">Still first.</span> <span id="day 2">Second.</span></p>
            <a id="third"></a><p>Third.</p></section></body>"#,
        ),
        ("OPS/b/story.xhtml", r#"<h2 id="one">Last.</h2>"#),
    ]);
    assert_eq!(
        texts(&x),
        [
            "One",
            "First.",
            "Still first.",
            "Second.",
            "Third.",
            "Last."
        ]
    );
    assert_eq!(
        chapters_of(&x),
        [
            ("The First Day", 0),
            ("The Second Day", 3),
            ("The Third Day", 4),
            ("Last Day", 5)
        ]
    );
    assert_eq!(x.manifest.chapters[0].sentence_end, 2);
    let anchors: Vec<_> = x
        .manifest
        .sentences
        .iter()
        .map(|s| &s.anchor["epub"])
        .collect();
    assert_eq!(anchors[3]["href"], "OPS/a/story.xhtml");
    assert_eq!(anchors[5]["href"], "OPS/b/story.xhtml");
    assert!(anchors[3]["progression"].as_f64().unwrap() > 0.);
    assert_eq!(anchors[3]["quote"]["suffix"], " Third.");
    assert_eq!(anchors[5]["progression"], 0.);
}

#[test]
fn epub2_ncx_parent_and_children_in_one_document() {
    let (_, x) = epub(&[
        CONTAINER,
        (
            "OPS/pkg.opf",
            r#"<package><manifest>
            <item id="toc" media-type="application/x-dtbncx+xml" href="nav/toc.ncx"/>
            <item id="book" href="body.xhtml"/>
            </manifest><spine toc="toc"><itemref idref="book"/></spine></package>"#,
        ),
        (
            "OPS/nav/toc.ncx",
            r#"<ncx><navMap>
            <navPoint><navLabel><text>Part I</text></navLabel><content src="../body.xhtml#part"/>
              <navPoint><navLabel><text>Red &amp; Gold</text></navLabel><content src="../body.xhtml#red"/></navPoint>
              <navPoint><navLabel><text>Blue</text></navLabel><content src="../body.xhtml#blue"/></navPoint>
            </navPoint>
            </navMap></ncx>"#,
        ),
        (
            "OPS/body.xhtml",
            r#"<div id="part"><p>Intro.</p><p id="red">Red.</p>
            <a name="blue"></a><p>Blue.</p></div>"#,
        ),
    ]);
    assert_eq!(
        chapters_of(&x),
        [("Part I", 0), ("Red & Gold", 1), ("Blue", 2)]
    );
    assert_eq!(texts(&x), ["Intro.", "Red.", "Blue."]);
}

#[test]
fn epub_skips_image_spines_and_only_removes_linked_superscript_markers() {
    let (_, x) = epub(&[
        CONTAINER,
        (
            "OPS/pkg.opf",
            r#"<package><manifest>
            <item id="img" href="map.png" media-type="image/png"/>
            <item id="map" href="map.xhtml"/><item id="body" href="body.xhtml"/>
            <item id="end" href="end.xhtml"/>
            </manifest><spine><itemref idref="img"/><itemref idref="map"/>
            <itemref idref="body"/><itemref idref="map"/><itemref idref="end"/>
            <itemref idref="map"/></spine></package>"#,
        ),
        ("OPS/map.xhtml", r#"<body><img src="map.png"/></body>"#),
        (
            "OPS/body.xhtml",
            r##"<p>Read<sup><a href="#n">[1]</a></sup> it<a href="#n"><sup>†</sup></a>
            now<a role="doc-noteref" href="#n">note</a>.</p>
            <p>x<sup>2</sup> and 3<a href="#n"><sup>rd</sup></a> and <sup><a>4</a></sup>.</p>
            <p><a href="#n"><sup>12345</sup></a> stays<sup><a href="#n">‡</a></sup>.</p>"##,
        ),
        ("OPS/end.xhtml", "<p>End.</p>"),
    ]);
    assert_eq!(
        texts(&x),
        ["Read it now.", "x2 and 3rd and 4.", "12345 stays.", "End."]
    );
    assert_eq!(chapters_of(&x), [("Section 1", 0), ("Section 2", 3)]);
}

#[test]
fn epub_cover_meta_accepts_reversed_attributes_and_checks_media_type() {
    let jpeg = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=64x64",
            "-frames:v",
            "1",
            "-f",
            "mjpeg",
            "pipe:1",
        ])
        .output()
        .unwrap()
        .stdout;
    assert!(jpeg.starts_with(&[255, 216, 255]));
    for (mime, expected) in [("image/jpeg", true), ("application/xhtml+xml", false)] {
        let opf = format!(
            r#"<package><metadata><meta content="c" name="cover"/></metadata>
            <manifest><item id="c" href="cover.jpg" media-type="{mime}"/><item id="b" href="b.xhtml"/></manifest>
            <spine><itemref idref="b"/></spine></package>"#
        );
        let (dir, _) = epub_files(
            &[
                CONTAINER,
                ("OPS/pkg.opf", &opf),
                ("OPS/b.xhtml", "<p>Hello.</p>"),
            ],
            Some(("OPS/cover.jpg", &jpeg)),
        );
        assert_eq!(dir.path().join("cover.jpg").exists(), expected);
    }
}

#[test]
fn pdf_without_selectable_text_reports_no_text_layer() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("source.pdf"), pdf(&[vec![]])).unwrap();
    let error = extract(dir.path(), "pdf").err().unwrap();
    assert!(error.to_string().contains("NO_TEXT_LAYER"));
}

#[test]
fn pdf_table_cells_keep_text_and_column_positions() {
    let x = pdf_doc(
        &[vec![
            (12., 40., 500., "Fruit".into()),
            (12., 240., 500., "Price".into()),
            (12., 40., 465., "Apple".into()),
            (12., 240., 465., "12".into()),
            (12., 40., 430., "Pear".into()),
            (12., 240., 430., "23".into()),
        ]],
        &[],
    );
    assert_eq!(chapters_of(&x), [("Beginning", 0)]);
    for (i, expected) in ["Fruit", "Price", "Apple", "12", "Pear", "23"]
        .iter()
        .enumerate()
    {
        let matches: Vec<_> = x
            .manifest
            .sentences
            .iter()
            .filter(|s| s.text == *expected)
            .collect();
        assert_eq!(matches.len(), 1, "{:?}", texts(&x));
        let left = matches[0].anchor["pdf"]["bbox"][0].as_f64().unwrap();
        assert_eq!(left > 0.5, i % 2 == 1);
    }
}

#[test]
fn pdf_two_column_blocks_follow_reading_order() {
    let x = pdf_doc(
        &[vec![
            (12., 40., 500., "Left first.".into()),
            (12., 240., 500., "Right first.".into()),
            (12., 40., 486., "Left second.".into()),
            (12., 240., 486., "Right second.".into()),
            (12., 40., 472., "Left third.".into()),
            (12., 240., 472., "Right third.".into()),
        ]],
        &[],
    );
    assert_eq!(
        texts(&x),
        [
            "Left first.",
            "Left second.",
            "Left third.",
            "Right first.",
            "Right second.",
            "Right third."
        ]
    );
    assert_eq!(chapters_of(&x), [("Beginning", 0)]);
}

#[test]
fn pdf_ignores_partial_front_matter_outline_and_repeated_chapter_heads() {
    let pages: Vec<_> = (0..15)
        .map(|i| {
            let mut p = page(
                &[],
                &[
                    "See Chapter 3 for examples.",
                    "Chapter 3 discusses this further.",
                ],
            );
            p.push((10., 40., 585., "Chapter 3".into()));
            p.push((10., 350., 15., format!("{}", i + 1)));
            p
        })
        .collect();
    let x = pdf_doc(&pages, &[(0, "Title", 0), (0, "Contents", 1)]);
    assert_eq!(chapters_of(&x), [("Beginning", 0)]);
    assert_eq!(texts(&x).len(), 30);
}

#[test]
fn pdf_collapses_toc_dot_leaders_and_drops_per_chapter_running_headers() {
    let mut pages = vec![page(
        &[],
        &[
            "Contents",
            "1.1 What is a program? . . . . . . . . . . . . . . . . 1",
            "1.2 Running code . . . . . . . . . . . . . . . . . . . 2",
        ],
    )];
    for n in 0..12 {
        let mut p = page(&[], &["Body sentence here."]);
        if n % 2 == 0 {
            p.push((10., 40., 585., format!("{}", n + 2)));
            p.push((10., 100., 585., "Chapter 1. The way of the program".into()));
        } else {
            p.push((10., 40., 585., format!("1.{} Section heading", n)));
            p.push((10., 340., 585., format!("{}", n + 2)));
        }
        pages.push(p);
    }
    let x = pdf_doc(&pages, &[]);
    assert!(
        x.manifest
            .sentences
            .iter()
            .all(|s| s.text.chars().any(char::is_alphanumeric)),
        "dot leaders must not emit punctuation-only sentences: {:?}",
        texts(&x)
    );
    assert!(
        x.manifest
            .sentences
            .iter()
            .all(|s| !s.text.contains("Chapter 1. The way")),
        "per-chapter running headers should be dropped: {:?}",
        texts(&x)
    );
    assert!(
        x.manifest
            .sentences
            .iter()
            .all(|s| !s.text.contains("Section heading")),
        "odd-page running headers paired with page numbers should be dropped: {:?}",
        texts(&x)
    );
}

#[test]
fn epub_skips_plain_footnote_links_and_trims_toc_dot_leaders() {
    let opf = r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Notes</dc:title></metadata>
      <manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
      <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest>
      <spine><itemref idref="c1"/></spine></package>"#;
    let ncx = r#"<ncx><navMap><navPoint id="p1"><navLabel><text>Introduction....................</text></navLabel><content src="c1.xhtml"/></navPoint></navMap></ncx>"#;
    let c1 = r##"<html><body><p>Alpha<a href="#fn1" id="fnref1">12</a> and beta<a href="#end2">[4]</a> end here.</p></body></html>"##;
    let (_dir, x) = epub(&[
        (
            "META-INF/container.xml",
            r#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#,
        ),
        ("book.opf", opf),
        ("toc.ncx", ncx),
        ("c1.xhtml", c1),
    ]);
    assert_eq!(x.manifest.chapters[0].title, "Introduction");
    assert_eq!(texts(&x), ["Alpha and beta end here."]);
}
