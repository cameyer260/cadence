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
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    for (name, body) in files {
        let p = d.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let names: Vec<_> = files.iter().map(|f| f.0).collect();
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
    let n = pages.len();
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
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
            .map(|(x, y, t)| format!("BT /F1 12 Tf {x} {y} Td ({t}) Tj ET"))
            .collect::<Vec<_>>()
            .join("\n");
        objs.push(format!(
            "<< /Length {} >>\nstream\n{stream}\nendstream",
            stream.len()
        ));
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
    assert_eq!(x.manifest.chapters[0].title, "Pages 1–7");
}
