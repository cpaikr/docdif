//! The HTML report's structure: what it must hold for any comparison
//! ([`check`], also run over generated documents), and what it shows for
//! particular ones.

use std::collections::{BTreeSet, HashSet};

use docdif::docx::diff::{Change, CompareOptions, Comparison, Kind, Status, compare};
use docdif::docx::html::{Report, render};
use docdif::docx::model::{Block, Document, View};
use docdif::docx::read_bytes;
use docdif_fixtures::{
    Content, HeaderType, RawDocument, agreement, basic, content, escape, field_runs, notes, notes_xml, numbered,
    numbered_document, paragraph, picture_run, png, run, styled, table, text_box_run, tracked, with_headings,
};

fn read(doc: &RawDocument, view: View) -> Document {
    read_bytes(doc.to_bytes(), view).unwrap()
}

/// A start or end tag, with the text after it.
struct Tag<'a> {
    /// The name, with a slash for an end tag.
    name: &'a str,
    attributes: &'a str,
    text: &'a str,
}

impl<'a> Tag<'a> {
    fn get(&self, name: &str) -> Option<&'a str> {
        let at = self.attributes.find(&format!(" {name}=\""))? + name.len() + 3;
        self.attributes[at..].split('"').next()
    }

    fn has_class(&self, class: &str) -> bool {
        self.get("class").is_some_and(|c| c.split(' ').any(|c| c == class))
    }

    fn changes(&self) -> Vec<usize> {
        self.get("data-c").map(|c| c.split(' ').map(|n| n.parse().unwrap()).collect()).unwrap_or_default()
    }
}

/// The tags after the head, up to the script. Every `<` and `>` of text is
/// escaped, so splitting at them is a parse; [`check`] shows it nests.
fn tags(html: &str) -> Vec<Tag<'_>> {
    let from = html.find("</head>").unwrap() + "</head>".len();
    let body = &html[from..html.rfind("<script>").unwrap()];
    body.split('<')
        .skip(1)
        .map(|part| {
            let (tag, text) = part.split_once('>').expect("a tag ends");
            let at = tag.find(' ').unwrap_or(tag.len());
            Tag { name: &tag[..at], attributes: &tag[at..], text }
        })
        .collect()
}

/// What holds for every report: the changes on the page are the
/// comparison's, tags nest, links lead somewhere, and nothing is fetched or
/// run but the report's own style and script.
fn check(html: &str, c: &Comparison) {
    let tags = tags(html);
    let mut open = Vec::new();
    for t in &tags {
        match t.name.strip_prefix('/') {
            Some(name) => assert_eq!(open.pop(), Some(name)),
            None if ["img", "input"].contains(&t.name) => {}
            None => open.push(t.name),
        }
    }
    assert_eq!(open, ["body"]);

    let all: BTreeSet<usize> = (0..c.changes.len()).collect();
    let buttons = tags.iter().filter(|t| t.has_class("tag")).flat_map(Tag::changes).collect::<BTreeSet<_>>();
    assert_eq!(buttons, all, "a button for every change");
    let marked = tags.iter().filter(|t| !t.has_class("tag")).flat_map(Tag::changes).collect::<BTreeSet<_>>();
    assert_eq!(
        marked,
        all,
        "an element showing every change: {:?}",
        c.changes.iter().map(|c| &c.id).collect::<Vec<_>>()
    );
    let labels = tags[0].get("data-l").unwrap();
    assert_eq!(if labels.is_empty() { 0 } else { labels.split('|').count() }, all.len());
    // The outline counts each change once.
    let counted: usize = tags
        .iter()
        .filter(|t| t.name == "b" && t.get("title").is_some_and(|t| t.starts_with("차이 ")))
        .map(|t| t.text.parse::<usize>().unwrap())
        .sum();
    assert_eq!(counted, all.len(), "{:?}", c.changes.iter().map(|c| (&c.id, c.status)).collect::<Vec<_>>());

    let ids: Vec<&str> = tags.iter().filter_map(|t| t.get("id")).collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len(), "ids are unique");
    for t in &tags {
        if let Some(href) = t.get("href") {
            assert!(ids.contains(&href.strip_prefix('#').expect("only links within the page")), "{href}");
        }
        assert!(t.get("src").is_none_or(|s| s.starts_with("data:image/")));
        assert!(!t.attributes.contains(" on") && !t.attributes.contains(" style="), "{}", t.attributes);
        assert!(!["script", "link", "iframe", "object", "form", "base", "meta"].contains(&t.name), "{}", t.name);
    }
    let policy = "default-src 'none'; img-src data:; style-src 'sha256-";
    assert!(html.starts_with(r#"<!doctype html><html lang="ko">"#) && html.contains(policy));
    check_marks(&tags, c);
    // A note's or header's change is drawn in its own unit alone.
    for (n, change) in c.changes.iter().enumerate().filter(|(_, c)| !c.id.starts_with("body:")) {
        assert!(showing(&tags, n).iter().all(|on| on.len() <= 1), "{}", change.id);
    }
    // Only the paragraphs renumbered have their labels boxed; one may have
    // no label to box.
    let boxed = tags.iter().filter(|t| t.has_class("edited")).count();
    let renumbered: usize =
        c.changes.iter().filter_map(|x| c.pairing.numbered.get(&x.id)).flatten().map(Vec::len).sum();
    assert!(boxed <= renumbered, "{boxed} labels boxed of {renumbered}");
    let style = &html[html.find("<style>").unwrap()..html.find("</style>").unwrap()];
    assert!(!style.contains("url(") && !style.contains("@import"));
}

/// The elements on each side (0 the base's) showing change `n`, as indices
/// into `tags`.
fn showing(tags: &[Tag<'_>], n: usize) -> [Vec<usize>; 2] {
    let (mut out, mut side) = ([Vec::new(), Vec::new()], 0);
    for (k, t) in tags.iter().enumerate() {
        if t.has_class("side") {
            side = usize::from(t.has_class("o"));
        }
        if !t.has_class("tag") && t.changes().contains(&n) {
            out[side].push(k);
        }
    }
    out
}

/// The text of the element at `k`, of what it marks, and of what it shows
/// as computed, without line breaks
/// or the text boxes that are compared on their own.
fn words(tags: &[Tag<'_>], k: usize) -> (String, String, String) {
    let (mut all, mut marked, mut computed) = (String::new(), String::new(), String::new());
    let (mut depth, mut in_mark, mut aside, mut in_field) = (0, 0, None, None);
    for (at, t) in tags.iter().enumerate().skip(k) {
        match t.name {
            "/del" | "/ins" => in_mark -= 1,
            "del" | "ins" => in_mark += 1,
            _ => {}
        }
        if t.name.starts_with('/') {
            depth -= 1;
            if aside == Some(depth) {
                aside = None;
            }
            if in_field == Some(depth) {
                in_field = None;
            }
        } else if !["img", "input"].contains(&t.name) {
            let own = at > k && t.has_class("box") && tags[at + 1].text.starts_with("글상자");
            if aside.is_none()
                && (own
                    || t.name == "figure"
                    || t.has_class("nf")
                    || t.has_class("nr")
                    || t.has_class("no")
                    || t.name == "small")
            {
                aside = Some(depth);
            }
            if t.has_class("f") {
                in_field = Some(depth);
            }
            depth += 1;
        }
        if depth == 0 {
            break;
        }
        if aside.is_none() {
            all.push_str(t.text);
            if in_mark > 0 {
                marked.push_str(t.text);
            }
            if in_field.is_some() {
                computed.push_str(t.text);
            }
        }
    }
    (plain(&all), plain(&marked), plain(&computed))
}

/// Text of the page as the document has it, without line breaks.
fn plain(text: &str) -> String {
    let text = text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    text.replace("&amp;", "&").replace('\n', "")
}

/// Each change of text marks on both sides the words the comparison marks:
/// all of them where it marks none, and only computed results where the
/// texts are the same.
fn check_marks(tags: &[Tag<'_>], c: &Comparison) {
    for (n, change) in c.changes.iter().enumerate() {
        let (Status::Changed, Some(base), Some(other)) = (change.status, &change.base, &change.other) else { continue };
        if [Kind::Numbering, Kind::Picture, Kind::Section].contains(&change.kind) {
            continue;
        }
        let elements = showing(tags, n);
        for (side, text) in [&base.text, &other.text].into_iter().enumerate().filter(|(_, t)| !t.trim().is_empty()) {
            let drawn: Vec<(String, String, String)> = elements[side].iter().map(|&k| words(tags, k)).collect();
            if base.text == other.text {
                assert!(
                    drawn.iter().any(|(all, marked, computed)| (all.contains("개 생략")
                        || all.split_whitespace().collect::<String>()
                            == plain(text).split_whitespace().collect::<String>())
                        && marked == computed),
                    "{}: {drawn:?}",
                    change.id
                );
                continue;
            }
            let units: Vec<u16> = text.encode_utf16().collect();
            let expected = change.marks.as_ref().map_or_else(
                || text.clone(),
                |m| {
                    let ranges = if side == 0 { &m.base } else { &m.other };
                    ranges.iter().map(|r| String::from_utf16(&units[r.0 as usize..r.1 as usize]).unwrap()).collect()
                },
            );
            let expected = expected.replace('\n', "");
            assert!(
                drawn.iter().any(|(_, marked, _)| *marked == expected),
                "{}: {expected:?} not {drawn:?}",
                change.id
            );
        }
    }
}

/// What a filter left out is never shown as the same: its row says so, holds
/// its text, and calls no label automatic that was edited.
fn check_omitted(html: &str, c: &Comparison, docs: [&Document; 2]) {
    let number = |doc: &Document, at: usize| {
        let table = matches!(doc.body[at], Block::Table(_));
        (table, doc.body[..=at].iter().filter(|b| matches!(b, Block::Table(_)) == table).count())
    };
    let main = &html[..html.find("<footer>").unwrap()];
    for (n, line) in c.pairing.body.iter().enumerate() {
        let here: Vec<&Change> = c
            .pairing
            .omitted
            .iter()
            .filter(|c| {
                let on = |place: &Option<docdif::docx::diff::Place>, doc, at: Option<usize>| {
                    place.as_ref().zip(at).is_some_and(|(p, at)| {
                        let (table, k) = number(doc, at);
                        (if table { p.table } else { p.paragraph }) == Some(k)
                    })
                };
                c.id.starts_with("body:") && (on(&c.base, docs[0], line.base) || on(&c.other, docs[1], line.other))
            })
            .collect();
        let Some(row) = main.split(&format!(" id=\"r{n}\">")).nth(1) else {
            assert!(here.is_empty());
            continue;
        };
        let row = row.split("<div class=\"row").next().unwrap();
        assert_eq!(row.contains("표시 제외</small>"), !here.is_empty(), "{n}: {here:?}");
        let text = plain(&row.split('<').map(|p| p.split_once('>').map_or(p, |x| x.1)).collect::<String>());
        for change in here {
            for place in
                [&change.base, &change.other].into_iter().flatten().filter(|p| p.row.is_some() && p.column.is_some())
            {
                let shown = line.base.is_some() && line.other.is_some();
                assert!(!shown || place.text.split('\n').all(|p| text.contains(p)), "{}: {}", change.id, place.text);
            }
            assert!(change.kind != Kind::Numbering || !row.contains("no auto"), "{}", change.id);
        }
    }
}

fn report(a: &Document, b: &Document, options: &CompareOptions) -> (String, Comparison) {
    let c = compare(a, b, options);
    let html = render(&c, a, b, &Report { base: "base.docx", other: "other.docx", warnings: &[] });
    check(&html, &c);
    check_omitted(&html, &c, [a, b]);
    (html, c)
}

fn of(a: &RawDocument, b: &RawDocument) -> (String, Comparison) {
    report(&read(a, View::Accept), &read(b, View::Accept), &CompareOptions::default())
}

/// The rows with changes, each as its HTML.
fn changed_rows(html: &str) -> Vec<&str> {
    let main = &html[..html.find("<footer>").unwrap()];
    main.split(r#"<div class="row "#).skip(1).filter(|r| r.starts_with("dif")).collect()
}

#[test]
fn every_pair_of_fixtures_gives_a_sound_report() {
    let varied = content(&Content {
        footnote: "Fees include tax.".into(),
        first_header: "Harbour City Library".into(),
        footer: "Sheet ".into(),
        picture: [40, 40, 200],
        text_box: "Courier route: south gate".into(),
        date: "8 December 2026".into(),
        landscape: true,
        ..Content::default()
    });
    let docs = [basic(), tracked(), notes(), content(&Content::default()), varied, agreement()];
    for a in &docs {
        for b in &docs {
            of(a, b);
        }
        report(&read(a, View::Reject), &read(a, View::Accept), &CompareOptions::default());
    }
}

#[test]
fn the_word_saved_fixtures_give_sound_reports_of_their_own_revisions() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/word");
    for name in ["word-numbering.docx", "word-saved.docx", "word-tracked.docx"] {
        let bytes = std::fs::read(dir.join(name)).unwrap();
        let (a, b) = (read_bytes(bytes.clone(), View::Reject).unwrap(), read_bytes(bytes, View::Accept).unwrap());
        report(&a, &b, &CompareOptions::default());
    }
}

#[test]
fn a_document_against_itself_says_nothing_changed() {
    let (html, c) = of(&agreement(), &agreement());
    assert!(c.changes.is_empty());
    assert!(html.contains("차이가 없습니다.") && html.contains("차이 없음"));
    assert!(changed_rows(&html).is_empty());
    // With changes filtered out it must not say so.
    let (a, b) = (read(&basic(), View::Accept), read(&agreement(), View::Accept));
    let only = CompareOptions { kinds: vec![Kind::Picture], ..CompareOptions::default() };
    let (html, c) = report(&a, &b, &only);
    assert!(c.changes.is_empty());
    assert!(!html.contains("차이가 없습니다.") && html.contains("표시하지 않은 차이: 문단 "));
    assert!(html.contains("표시 제외") && html.contains("<b id=\"pos\">표시할 차이 없음</b>"));
}

/// Text that would do harm, or break the page, anywhere it is not escaped.
const HOSTILE: &str = "</script><script>alert(1)</script><img src=x onerror=alert(2)>\"'&--><b>|";

#[test]
fn hostile_text_is_only_ever_text() {
    let link = "javascript:alert(3)\"><script>alert(4)</script>";
    let build = |tail: &str| {
        let text = format!("{HOSTILE}{tail}");
        let body = [
            styled("Heading1", &text),
            numbered(1, 0, &text),
            format!("<w:p>{}{}{}</w:p>", run(&text), picture_run("rIdLink"), text_box_run(&text)),
            table(&[&[&text, "x"], &["y", &text]]),
            format!(r#"<w:p>{}<w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#, run("Noted.")),
        ];
        let hostile = escape(HOSTILE);
        let levels = format!(
            r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1{tail}{hostile}"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#
        );
        with_headings(&body.concat())
            .numbering(&levels)
            .header(HeaderType::Default, &paragraph(&text))
            .footnotes(&notes_xml("footnote", &[("1", &text)]))
            .linked_image("document.xml", "rIdLink", &format!("{link}{tail}"))
    };
    let (a, b) = (read(&build("one"), View::Accept), read(&build("two"), View::Accept));
    let c = compare(&a, &b, &CompareOptions::default());
    let warnings = [(HOSTILE.to_owned(), HOSTILE.to_owned())];
    let html = render(&c, &a, &b, &Report { base: HOSTILE, other: HOSTILE, warnings: &warnings });
    check(&html, &c);
    for kind in [Kind::Paragraph, Kind::Numbering, Kind::Table, Kind::Note, Kind::Header, Kind::Textbox, Kind::Picture]
    {
        assert!(
            c.changes.iter().any(|c| c.kind == kind) || kind == Kind::Paragraph,
            "{kind:?} {:?}",
            c.changes.iter().map(|c| &c.id).collect::<Vec<_>>()
        );
    }
    assert_eq!(html.matches("<script>").count(), 1);
    assert_eq!(html.matches("</script>").count(), 1);
    assert!(!html.contains("<img"));
    assert!(html.contains("&lt;/script&gt;&lt;script&gt;alert(1)"));
}

#[test]
fn paired_blocks_share_a_row_and_lone_ones_face_a_gap() {
    let a = with_headings(&["Alpha stays here.", "Bravo is removed.", "Charlie pays 10."].map(paragraph).concat());
    let b = with_headings(&["Alpha stays here.", "Charlie pays 20.", "Delta is wholly new."].map(paragraph).concat());
    let (html, _) = of(&a, &b);
    let rows = changed_rows(&html);
    assert_eq!(rows.len(), 3);
    assert!(rows[0].contains(r#"<div class="side b d del""#) && rows[0].contains(r#"<div class="side o gap">"#));
    assert!(rows[1].contains("Charlie pays <del>10</del>.") && rows[1].contains("Charlie pays <ins>20</ins>."));
    assert!(rows[2].contains(r#"<div class="side b gap">"#) && rows[2].contains(r#"<div class="side o d ins""#));
}

#[test]
fn both_places_of_a_moved_block_link_to_each_other() {
    let moved = "The binder keeps every removed label in a numbered envelope until the loan of the volume ends.";
    let rest = ["Alpha opens the list.", "Bravo follows on.", "Charlie is third.", "Delta closes it."].map(paragraph);
    let a = with_headings(&(paragraph(&format!("{moved} Today.")) + &rest.concat()));
    let b = with_headings(&(rest.concat() + &paragraph(&format!("{moved} Tomorrow."))));
    let (html, c) = of(&a, &b);
    assert!(c.changes.iter().any(|c| c.status == Status::Moved));
    let rows = changed_rows(&html);
    assert_eq!(rows.len(), 2);
    let id = |row: &str| row.split("id=\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
    let link = |to: &str, text: &str| format!(r##"<a class="to" href="#{to}">{text}</a>"##);
    assert!(rows[0].contains("<del>Today</del>") && rows[0].contains(&link(&id(rows[1]), "옮긴 위치로")));
    assert!(rows[1].contains("<ins>Tomorrow</ins>") && rows[1].contains(&link(&id(rows[0]), "원래 위치로")));
    // The old words beside the new ones.
    assert!(rows[1].contains("옮기기 전 문구") && rows[1].contains("<del>Today</del>"));
}

#[test]
fn unchanged_runs_fold_with_context_and_their_heading_stays() {
    let texts: Vec<String> = (0..40).map(|n| format!("Clause {n} stands as it was.")).collect();
    let build = |changed: &str| {
        let mut body: Vec<String> = texts.iter().map(|t| paragraph(t)).collect();
        body[25] = paragraph(changed);
        body.insert(20, styled("Heading1", "Duties"));
        with_headings(&body.concat())
    };
    let (html, _) = of(&build("The fee is 10 a volume."), &build("The fee is 20 a volume."));
    let folds: Vec<&str> = html.split("<details").skip(1).map(|d| d.split_once("</details>").unwrap().0).collect();
    assert_eq!(folds.len(), 2);
    assert!(folds[0].contains("바뀌지 않은 문단·표 20개") && folds[0].contains("Clause 19 "));
    assert!(folds[1].contains("Clause 28 ") && !html.contains("<details class=\"fold\" open"));
    let outside = html.split("<details").map(|d| d.split_once("</details>").map_or(d, |x| x.1)).collect::<String>();
    for shown in ["Duties", "Clause 24 ", "Clause 27 ", "The fee is"] {
        assert!(outside.contains(shown), "{shown}");
    }
}

#[test]
fn marks_count_utf16_units_and_cross_formatting() {
    let bold =
        |t: &str| format!(r#"<w:r><w:rPr><w:b/><w:i w:val="0"/></w:rPr><w:t xml:space="preserve">{t}</w:t></w:r>"#);
    let build = |middle: &str, end: &str| {
        with_headings(&format!(
            "<w:p>{}{}{}</w:p>",
            run("😀😀 갑은 세금계산서를 받은 날부터 삼십일 안에 을에게 "),
            bold(middle),
            run(end)
        ))
    };
    let (html, _) = of(&build("금 100원", "을 지급하기로 한다. 😀"), &build("금 200원", "을 지급하기로 정한다. 😀"));
    let row = changed_rows(&html)[0];
    assert!(row.contains("<del><b>100원</b>") || row.contains("<del><b>100</b></del>"), "{row}");
    let text = |side: &str| -> String { side.split('<').map(|p| p.split_once('>').map_or(p, |x| x.1)).collect() };
    assert!(text(row).contains("삼십일 안에 을에게 금 100원을 지급하기로 한다. 😀"), "{}", text(row));
    assert!(text(row).contains("삼십일 안에 을에게 금 200원을 지급하기로 정한다. 😀"), "{}", text(row));
}

#[test]
fn a_table_keeps_its_spans_and_marks_rows_columns_and_cells() {
    let cell = |pr: &str, t: &str| format!("<w:tc><w:tcPr>{pr}</w:tcPr>{}</w:tc>", paragraph(t));
    let build = |fee: &str, extra: &str| {
        let restart = cell(r#"<w:vMerge w:val="restart"/>"#, "Item");
        with_headings(&format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{restart}{}</w:tr><w:tr>{}{}{}</w:tr><w:tr>{}{}{}</w:tr>{extra}</w:tbl>"#,
            cell(r#"<w:gridSpan w:val="2"/>"#, "Fee"),
            cell("<w:vMerge/>", ""),
            cell("", "Each"),
            cell("", "All"),
            cell("", "Rebinding"),
            cell("", fee),
            cell("", "1,200"),
        ))
    };
    let row = format!("<w:tr>{}{}{}</w:tr>", cell("", "Courier"), cell("", "30"), cell("", "90"));
    let (html, c) = of(&build("120", ""), &build("150", &row));
    assert_eq!(c.changes.len(), 2);
    assert_eq!(html.matches(r#" colspan="2">"#).count(), 2);
    assert_eq!(html.matches(r#" rowspan="2">"#).count(), 2);
    let tags = tags(&html);
    let cell = tags.iter().find(|t| t.name == "td" && t.has_class("chg")).unwrap();
    assert_eq!(cell.changes(), [0]);
    assert!(html.contains("<del>120</del>") && html.contains("<ins>150</ins>"));
    assert_eq!(tags.iter().filter(|t| t.name == "tr" && t.has_class("ins")).count(), 1);
    assert!(html.contains(r#"<small class="chip ins">행 추가</small>"#));
    assert_eq!(html.matches(r#"<tr class="gap"><td colspan="3">"#).count(), 1);
}

#[test]
fn a_removed_column_is_marked_on_every_cell() {
    let a = table(&[&["Item", "Weight", "Fee"], &["Rebinding", "2 kg", "120"], &["Cleaning", "3 kg", "40"]]);
    let b = table(&[&["Item", "Fee"], &["Rebinding", "120"], &["Cleaning", "40"]]);
    let (html, c) = of(&with_headings(&a), &with_headings(&b));
    assert_eq!(c.changes.len(), 1);
    assert_eq!(tags(&html).iter().filter(|t| t.name == "td" && t.has_class("del")).count(), 3);
    assert!(html.contains(r#"<small class="chip del">열 삭제</small>"#));
}

#[test]
fn changed_pictures_are_embedded_and_others_only_described() {
    let build = |colour| {
        with_headings(&format!("<w:p>{}{}</w:p>", picture_run("rId90"), picture_run("rId91")))
            .image("document.xml", "rId90", "a.png", &png(colour))
            .image("document.xml", "rId91", "b.png", &png([1, 2, 3]))
    };
    let (html, _) = of(&build([9, 9, 9]), &build([200, 9, 9]));
    assert_eq!(html.matches("src=\"data:image/png;base64,iVBORw0KGgo").count(), 2);
    assert_eq!(html.matches("PNG · 1 × 1 픽셀").count(), 4);

    // A type browsers draw as a document, or not at all, stays a placeholder.
    let vector = |text: &str| {
        with_headings(&format!("<w:p>{}</w:p>", picture_run("rId90"))).image(
            "document.xml",
            "rId90",
            "a.png",
            format!("<svg onload='{text}'/>").as_bytes(),
        )
    };
    let (html, _) = of(&vector("1"), &vector("2"));
    assert!(!html.contains("<img") && html.contains("그림은 싣지 않음"));
}

#[test]
fn renumbering_is_told_from_a_numbering_change() {
    let build = |extra: &str, level| {
        numbered_document(
            &[
                numbered(1, 1, "The bindery repairs the bindings."),
                extra.to_owned(),
                numbered(1, 1, "The library pays the fee."),
                numbered(1, level, "The term is a year."),
            ]
            .concat(),
        )
    };
    let (html, c) = of(&build("", 1), &build(&numbered(1, 1, "A wholly new duty of care applies."), 2));
    assert_eq!(c.changes.iter().filter(|c| c.kind == Kind::Numbering).count(), 1);
    assert_eq!(html.matches(r#"<span class="no edited">"#).count(), 2);
    assert_eq!(html.matches(r#"<span class="no auto""#).count(), 2);
    assert!(html.contains("번호 형식"));
}

#[test]
fn a_long_table_leaves_out_unchanged_rows_and_says_so() {
    let build = |fee: &str| {
        let rows: Vec<[String; 2]> = (0..500)
            .map(|n| [format!("Volume {n}"), if n == 300 { fee.into() } else { format!("{n} pages") }])
            .collect();
        let rows: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
        with_headings(&table(&rows.iter().map(Vec::as_slice).collect::<Vec<_>>()))
    };
    let (html, c) = of(&build("ten"), &build("twelve"));
    assert_eq!(c.changes.len(), 1);
    assert!(html.contains("Volume 0<") && html.contains("Volume 302<") && !html.contains("Volume 250<"));
    assert_eq!(html.matches("같은 행 295개 생략").count(), 2);
    assert_eq!(html.matches("같은 행 197개 생략").count(), 2);
    assert!(html.contains("일부를 생략했고"));
}

/// A table cell with properties.
fn cell(properties: &str, text: &str) -> String {
    format!("<w:tc><w:tcPr>{properties}</w:tcPr>{}</w:tc>", paragraph(text))
}

fn rows(rows: &[String]) -> String {
    let rows = rows.iter().fold(String::new(), |out, r| out + "<w:tr>" + r + "</w:tr>");
    format!("<w:tbl><w:tblPr/><w:tblGrid/>{rows}</w:tbl>")
}

const WIDE: &str = r#"<w:gridSpan w:val="2"/>"#;

fn only(kind: Kind) -> CompareOptions {
    CompareOptions { kinds: vec![kind], ..CompareOptions::default() }
}

fn filtered(a: &RawDocument, b: &RawDocument, kind: Kind) -> String {
    report(&read(a, View::Accept), &read(b, View::Accept), &only(kind)).0
}

#[test]
fn a_filtered_change_in_a_long_table_is_not_called_the_same() {
    let build = |fee: &str| {
        let each = (0..500).map(|n| cell("", &format!("Volume {n}")) + &cell("", if n == 300 { fee } else { "same" }));
        with_headings(&(rows(&each.collect::<Vec<_>>()) + &paragraph(&format!("The closing fee is {fee} a volume."))))
    };
    let html = filtered(&build("ten"), &build("twelve"), Kind::Text);
    assert!(html.contains("<span class=\"t\">twelve</span>"));
    assert_eq!(html.matches("같은 행 295개 생략").count(), 2);
}

#[test]
fn a_table_of_one_file_is_not_called_the_same_where_it_is_cut() {
    let each: Vec<String> = (0..1100).map(|n| cell("", &format!("Volume {n}"))).collect();
    let stay = paragraph("This stays.");
    let (html, _) = of(&with_headings(&stay), &with_headings(&(stay.clone() + &rows(&each))));
    assert!(html.contains("나머지 행 100개 생략") && html.contains("내용 일부를 생략했고"));
    assert!(!html.contains("같은 행") && !html.contains("바뀌지 않은 내용"));
}

#[test]
fn a_header_opposite_two_others_shows_each_pairs_own_marks() {
    let section = r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="rIdHx"/></w:sectPr></w:pPr><w:r><w:t>End of part one.</w:t></w:r></w:p>"#;
    let header = |word: &str, picture| {
        paragraph(&format!("The bindery agreement draft for the {word} library"))
            + &format!("<w:p>{}</w:p>", picture_run(picture))
    };
    let body = paragraph("The body stays.");
    let image = |doc: RawDocument, source: &str, name: &str, colour| doc.image(source, "rId90", name, &png(colour));
    let a = with_headings(&body).header(HeaderType::Default, &header("harbour", "rId90"));
    let a = image(a, "header1.xml", "a.png", [1, 1, 1]);
    let b = with_headings(&(body + section + &paragraph("Annex.")))
        .header_part("rIdHx", &header("river", "rId90"))
        .header(HeaderType::Default, &header("city", "rId90"));
    let b = image(image(b, "header1.xml", "b.png", [2, 2, 2]), "header2.xml", "c.png", [3, 3, 3]);
    let (html, c) = of(&a, &b);
    assert_eq!(c.changes.iter().filter(|c| c.kind == Kind::Header).count(), 2);
    assert_eq!(c.changes.iter().filter(|c| c.kind == Kind::Picture).count(), 2);
    let tags = tags(&html);
    for (n, change) in c.changes.iter().enumerate().filter(|(_, c)| [Kind::Header, Kind::Picture].contains(&c.kind)) {
        let shown = showing(&tags, n);
        assert_eq!((shown[0].len(), shown[1].len()), (1, 1), "{}", change.id);
        assert_eq!(tags[shown[0][0]].changes(), [n], "{}", change.id);
    }
}

#[test]
fn a_changed_field_marks_its_result_alone() {
    let text = |code: &str| {
        let result = if code.contains("\\r") { "4" } else { "Appendix A" };
        format!("<w:p>{}{}{}</w:p>", run("See clause "), field_runs(code, result), run(" first."))
    };
    let in_body = |code: &str| with_headings(&text(code));
    let in_cell = |code: &str| {
        with_headings(&format!("<w:tbl><w:tblPr/><w:tblGrid/><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>", text(code)))
    };
    let in_header = |code: &str| with_headings(&paragraph("The body stays.")).header(HeaderType::Default, &text(code));
    for build in [&in_body as &dyn Fn(&str) -> RawDocument, &in_cell, &in_header] {
        let (html, c) = of(&build("REF Alpha \\r"), &build("REF Bravo \\r"));
        assert_eq!(c.changes.len(), 1);
        assert_eq!(html.matches("필드 지정 변경</small>").count(), 2);
        assert!(html.contains("<span>REF Alpha \\r</span>") && html.contains("<span>REF Bravo \\r</span>"));
        assert_eq!(html.matches("See clause <del><span class=\"f\"").count(), 1);
        assert_eq!(html.matches("</span></ins> first.").count(), 1);
        let html = of(&build("REF Alpha"), &build("REF Bravo")).0;
        assert_eq!(html.matches(">Appendix A</span></del> first.").count(), 1);
        assert_eq!(html.matches(">Appendix A</span></ins> first.").count(), 1);
    }
}

#[test]
fn a_block_with_listed_and_omitted_changes_says_so() {
    let build =
        |level, text: &str| numbered_document(&(numbered(1, 1, "The bindery repairs.") + &numbered(1, level, text)));
    let (a, b) = (build(1, "The term is one year from signature."), build(2, "The term is two years from signature."));
    let html = filtered(&a, &b, Kind::Numbering);
    assert!(html.contains(">번호</button>") && html.contains("표시 제외</small>"));
    // An edited number left out is not one Word moved.
    let html = filtered(&a, &b, Kind::Text);
    assert!(html.contains(">문구</button>") && html.contains("표시 제외</small>") && !html.contains("no auto"));
    let html = of(&a, &b).0;
    assert!(!html.contains("표시 제외"));
}

#[test]
fn changes_inside_wide_and_merged_cells_are_marked_on_them() {
    let table = |each: &[String]| with_headings(&rows(each));
    // A column gone from under a wide cell.
    let a = table(&[cell("", "Item") + &cell(WIDE, "Fee"), cell("", "Binding") + &cell(WIDE, "120")]);
    let b = table(&[cell("", "Item") + &cell("", "Fee"), cell("", "Binding") + &cell("", "120")]);
    let (html, _) = of(&a, &b);
    assert!(html.contains("열 삭제</small>"));
    of(&b, &a);
    // A cell merged on one side and covered by a wide one on the other.
    let (restart, merged) = (r#"<w:vMerge w:val="restart"/>"#, cell("<w:vMerge/>", ""));
    let last = cell("", "Closing") + &cell("", "Total");
    let a = table(&[cell("", "Item") + &cell(restart, "Fee"), cell("", "Binding") + &merged, last.clone()]);
    let b = table(&[cell("", "Item") + &cell("", "Fee"), cell(WIDE, "Binding"), last]);
    let (_, c) = of(&a, &b);
    assert!(!c.changes.is_empty());
    of(&b, &a);
    // A column only a row in the middle of a long table reaches.
    let long = |extra: &str| {
        let each = (0..500).map(|n| cell("", &format!("Volume {n}")) + if n == 250 { extra } else { "" });
        table(&each.collect::<Vec<_>>())
    };
    let (html, c) = of(&long(""), &long(&cell("", "Remark")));
    assert!(!c.changes.is_empty() && html.contains("Remark"));
}

#[test]
fn what_follows_a_cut_nested_table_keeps_its_marks() {
    let build = |fee: &str, colour| {
        let each: Vec<String> = (0..1100).map(|n| cell("", &format!("Volume {n}"))).collect();
        let picture = format!("<w:p>{}</w:p>", picture_run("rId90"));
        let after = paragraph(&format!("The closing fee is {fee} a volume.")) + &picture;
        with_headings(&format!("<w:tbl><w:tblPr/><w:tblGrid/><w:tr><w:tc>{}{after}</w:tc></w:tr></w:tbl>", rows(&each)))
            .image("document.xml", "rId90", "a.png", &png(colour))
    };
    let (html, c) = of(&build("ten", [1, 1, 1]), &build("twelve", [2, 2, 2]));
    assert_eq!(c.changes.len(), 2);
    assert!(html.contains("fee is <del>ten</del> a") && html.contains("fee is <ins>twelve</ins> a"));
    assert_eq!(html.matches("나머지 행 100개 생략").count(), 2);
}

#[test]
fn a_cut_nested_table_keeps_rows_changed_without_marked_words() {
    let nested = |last: &str, rest: &str| {
        let mut each: Vec<String> = (0..1100).map(|n| cell("", &format!("{rest} {n}"))).collect();
        each[1050] = format!("<w:tc>{last}</w:tc>");
        rows(&each)
    };
    let field = |code: &str| nested(&format!("<w:p>{}</w:p>", field_runs(code, "Appendix A")), "Volume");
    let header = |inner: &str| numbered_document(&paragraph("The body stays.")).header(HeaderType::Default, inner);
    let (html, c) = of(&header(&field("REF Alpha")), &header(&field("REF Bravo")));
    assert_eq!(c.changes.len(), 1);
    assert!(html.contains("<del><span class=\"f\"") && html.matches("나머지 행 50개 생략").count() == 2);
    // A number alone.
    let number = |level| nested(&numbered(1, level, "The last duty."), "Volume");
    let (html, _) = of(&header(&number(1)), &header(&number(2)));
    assert_eq!(html.matches("<span class=\"no edited\">").count(), 2);
    // All of the text.
    let (html, c) = of(&header(&nested(&paragraph("x"), "Volume")), &header(&nested(&paragraph("y"), "열둘")));
    assert!(c.changes[0].marks.is_none());
    assert!(html.contains("<del>Volume 1099</del>") && !html.contains("생략</td>"));
}

#[test]
fn rows_of_a_table_that_lost_a_column_are_not_called_the_same() {
    let build = |weight: &str, fee: &str| {
        let each = (0..500).map(|n| cell("", &format!("Volume {n}")) + weight + &cell("", &format!("Shelf {n}")));
        with_headings(&(rows(&each.collect::<Vec<_>>()) + &paragraph(&format!("The closing fee is {fee} a volume."))))
    };
    let (a, b) = (build(&cell("", "Light"), "ten"), build("", "twelve"));
    for html in [of(&a, &b).0, filtered(&a, &b, Kind::Text)] {
        assert!(html.contains("나머지 행") && !html.contains("같은 행"));
    }
}

#[test]
fn a_gap_beside_a_very_wide_table_covers_all_of_it() {
    let wide = cell("", "The anchor of the row.") + &cell(r#"<w:gridSpan w:val="63"/>"#, "x").repeat(40);
    let added = cell("", "An added row of other words.");
    let (html, _) =
        of(&with_headings(&rows(std::slice::from_ref(&wide))), &with_headings(&rows(&[wide.clone(), added])));
    let gap = html.split("<tr class=\"gap\">").nth(1).unwrap().split("</tr>").next().unwrap();
    let spans = gap.split("colspan=\"").skip(1).map(|s| s.split('"').next().unwrap().parse::<usize>().unwrap());
    assert_eq!(spans.collect::<Vec<_>>(), [1000, 1000, 521]);
    assert_eq!(gap.matches("이 문서에 없는 행").count(), 1);
}

#[test]
fn a_list_step_is_told_from_an_indent_of_the_paragraphs_own() {
    let own = r#"<w:p><w:pPr><w:ind w:left="568"/></w:pPr><w:r><w:t>Indented.</w:t></w:r></w:p>"#;
    let body =
        format!("<w:tbl><w:tblPr/><w:tblGrid/><w:tr><w:tc>{own}{}</w:tc></w:tr></w:tbl>", numbered(1, 1, "A duty."));
    let html = of(&numbered_document(&body), &numbered_document(&body)).0;
    assert!(html.contains(r#"<div class="p i2">"#) && html.contains(r#"<div class="p i1 step">"#));
    assert!(html.contains("td .step { padding-left: 0; }"));
}

#[test]
fn changes_before_a_heading_that_moved_away_are_counted() {
    let heading = styled("Heading1", "The binder keeps every removed label in a numbered envelope until the loan");
    let rest = |n: &str| {
        let first = format!("The list opens with {n} volumes.");
        [first.as_str(), "Bravo follows on.", "Charlie is third.", "Delta closes it."].map(paragraph).concat()
    };
    let (html, c) = of(&with_headings(&(heading.clone() + &rest("ten"))), &with_headings(&(rest("twelve") + &heading)));
    assert!(c.changes.iter().any(|c| c.status == Status::Moved));
    assert!(html.contains("문서 시작"));
}

#[test]
fn only_the_labels_that_changed_are_boxed() {
    let cell = |each: String| {
        numbered_document(&format!("<w:tbl><w:tblPr/><w:tblGrid/><w:tr><w:tc>{each}</w:tc></w:tr></w:tbl>"))
    };
    let build = |level| {
        cell(
            numbered(1, 1, "The first duty.")
                + &numbered(1, 1, "The second duty.")
                + &numbered(1, level, "The third duty."),
        )
    };
    let (html, c) = of(&build(1), &build(2));
    assert_eq!(c.changes.len(), 1);
    assert_eq!(html.matches("<span class=\"no edited\">").count(), 2);
    assert_eq!(html.matches("수준 ·").count(), 2);
}

#[test]
fn merged_cells_and_gaps_draw_in_linear_time() {
    // Many merged cells in a row, and many gaps beside a wide row.
    let merged = |first: &str| {
        let start: String = (0..4000).map(|n| cell(r#"<w:vMerge w:val="restart"/>"#, &format!("w{n}"))).collect();
        let next = "<w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>".repeat(4000);
        let mut each = vec![start];
        each.extend(std::iter::repeat_n(next, 10));
        read(&with_headings(&(paragraph(first) + &rows(&each))), View::Accept)
    };
    let anchor = cell("", "The anchor of one two three four.");
    let wide = anchor.clone() + &r#"<w:tc><w:tcPr><w:gridSpan w:val="63"/></w:tcPr><w:p/></w:tc>"#.repeat(1000);
    let mut tall = vec![anchor];
    tall.extend(std::iter::repeat_n("<w:tc><w:p/></w:tc>".to_owned(), 20_000));
    let gaps = [wide, tall.remove(0)].map(|r| vec![r]);
    let [wide, first] = gaps;
    let tall: Vec<String> = first.into_iter().chain(tall).collect();
    let pairs = [
        (merged("Alpha opens."), merged("Bravo opens.")),
        (read(&with_headings(&rows(&wide)), View::Accept), read(&with_headings(&rows(&tall)), View::Accept)),
    ];
    for (a, b) in pairs {
        let c = compare(&a, &b, &CompareOptions::default());
        let start = std::time::Instant::now();
        let html = render(&c, &a, &b, &Report::default());
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "{:?}", start.elapsed());
        assert!(html.len() < 16 << 20, "{}", html.len());
    }
}

/// Documents of a few words, so that two of them share, move, reword, and
/// renumber much.
mod generated {
    use std::fmt::Write as _;

    use proptest::prelude::*;

    use super::*;

    #[derive(Debug, Clone)]
    struct Text {
        words: usize,
        last: usize,
        level: Option<u8>,
        field: Option<usize>,
        picture: Option<u8>,
        boxed: Option<usize>,
        note: bool,
    }

    #[derive(Debug, Clone)]
    struct CellOf {
        texts: Vec<Text>,
        wide: bool,
        merged: bool,
        nested: bool,
    }

    #[derive(Debug, Clone)]
    enum Piece {
        Heading(usize),
        Text(Text),
        /// Its rows, and whether many plain ones stand among them.
        Table(Vec<Vec<CellOf>>, bool),
        /// The end of a section with this header.
        Section(usize),
    }

    const WORDS: [&str; 4] = [
        "The bindery returns each volume within a week and counts them as",
        "갑은 을에게 매월 말일까지 다음 금액을 지급한다 😀",
        "Labels",
        "The library pays for the courier and the insurance of every loan, that is",
    ];
    const LAST: [&str; 4] = ["ten", "twelve", "열둘", ""];

    fn text() -> impl Strategy<Value = Text> {
        let some = |n: usize| prop::option::weighted(0.2, 0..n);
        (
            0..4usize,
            0..4usize,
            prop::option::weighted(0.6, 0..3u8),
            some(3),
            prop::option::weighted(0.15, 0..3u8),
            some(4),
            prop::bool::weighted(0.1),
        )
            .prop_map(|(words, last, level, field, picture, boxed, note)| Text {
                words,
                last,
                level,
                field,
                picture,
                boxed,
                note,
            })
    }

    fn piece() -> impl Strategy<Value = Piece> {
        let cell = (
            prop::collection::vec(text(), 1..3),
            prop::bool::weighted(0.3),
            prop::bool::weighted(0.3),
            prop::bool::weighted(0.1),
        )
            .prop_map(|(texts, wide, merged, nested)| CellOf { texts, wide, merged, nested });
        let table = prop::collection::vec(prop::collection::vec(cell, 1..4), 1..5);
        prop_oneof![
            2 => (0..4usize).prop_map(Piece::Heading),
            6 => text().prop_map(Piece::Text),
            3 => (table, prop::bool::weighted(0.1)).prop_map(|(rows, long)| Piece::Table(rows, long)),
            2 => (0..3usize).prop_map(Piece::Section),
        ]
    }

    /// A document, and another made of it by replacing, dropping, and
    /// moving.
    fn pair() -> impl Strategy<Value = (Vec<Piece>, Vec<Piece>)> {
        let edits = prop::collection::vec((0..10u8, piece()), 9);
        (prop::collection::vec(piece(), 0..9), edits, 0..9usize).prop_map(|(a, edits, turn)| {
            let mut b = Vec::new();
            for (old, (edit, new)) in a.iter().zip(edits) {
                match (edit, old, new) {
                    (0, ..) => {}
                    (1, _, new) => b.extend([old.clone(), new]),
                    (2 | 3, _, new) => b.push(new),
                    // The same table but for its first row.
                    (4 | 5, Piece::Table(rows, long), Piece::Table(other, _)) => {
                        b.push(Piece::Table(
                            other.into_iter().take(1).chain(rows.iter().skip(1).cloned()).collect(),
                            *long,
                        ));
                    }
                    // Or but for the last words of its first cell.
                    (6, Piece::Table(rows, long), Piece::Text(other)) => {
                        let mut rows = rows.clone();
                        let text = rows[0][0].texts.last_mut().expect("a cell has text");
                        *text = Text { last: other.last, level: other.level, field: other.field, ..text.clone() };
                        b.push(Piece::Table(rows, *long));
                    }
                    (4..=6, Piece::Text(t), Piece::Text(other)) => {
                        b.push(Piece::Text(Text {
                            last: other.last,
                            level: other.level,
                            field: other.field,
                            ..t.clone()
                        }));
                    }
                    _ => b.push(old.clone()),
                }
            }
            if turn < 2 && !b.is_empty() {
                let by = turn % b.len();
                b.rotate_left(by);
            }
            (a, b)
        })
    }

    fn inline(t: &Text) -> String {
        let mut out = String::from("<w:p>");
        if let Some(level) = t.level {
            let _ = write!(out, r#"<w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr></w:pPr>"#);
        }
        out += &run(&format!("{} {}", WORDS[t.words], LAST[t.last]));
        if let Some(field) = t.field {
            out += &field_runs(["REF Alpha", "REF Bravo", "PAGE"][field], "Appendix A");
        }
        if let Some(picture) = t.picture {
            out += &picture_run(&format!("rId9{picture}"));
        }
        if let Some(boxed) = t.boxed {
            out += &text_box_run(&format!("Route {}", LAST[boxed]));
        }
        if t.note {
            out += r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
        }
        out + "</w:p>"
    }

    fn build(pieces: &[Piece]) -> RawDocument {
        let mut body = String::new();
        for piece in pieces {
            let piece = match piece {
                Piece::Heading(k) => styled("Heading1", ["Duties", "Fees", "The term of the loan", ""][*k]),
                Piece::Text(t) => inline(t),
                Piece::Section(k) => format!(
                    r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="rIdH{k}"/></w:sectPr></w:pPr>{}</w:p>"#,
                    run("The part ends.")
                ),
                Piece::Table(each, long) => {
                    let row = |cells: &Vec<CellOf>| -> String {
                        let cell = |c: &CellOf| {
                            let wide = if c.wide { WIDE } else { "" };
                            let merge = if c.merged { "<w:vMerge/>" } else { r#"<w:vMerge w:val="restart"/>"# };
                            let mut inner: String =
                                if c.merged { "<w:p/>".into() } else { c.texts.iter().map(inline).collect() };
                            if c.nested && !c.merged {
                                inner =
                                    format!("{}{inner}", rows(&[cell("", "Inner"), cell("", LAST[c.texts[0].last])]));
                            }
                            format!("<w:tc><w:tcPr>{wide}{merge}</w:tcPr>{inner}</w:tc>")
                        };
                        cells.iter().map(cell).collect()
                    };
                    let mut each: Vec<String> = each.iter().map(row).collect();
                    if *long {
                        let plain: Vec<String> = (0..210).map(|n| super::cell("", &format!("Volume {n}"))).collect();
                        each.splice(1..1, plain);
                    }
                    rows(&each)
                }
            };
            body += &piece;
        }
        // The last block is never a table, as in Word.
        body += &paragraph("The end.");
        let last = pieces.iter().filter(|p| matches!(p, Piece::Text(t) if t.last == 1)).count();
        let mut doc = numbered_document(&body)
            .footnotes(&notes_xml("footnote", &[("1", &format!("The fee of note {last} excludes the tax."))]));
        doc = doc.header(HeaderType::Default, &paragraph(&format!("The bindery agreement draft, {last}")));
        for (k, name) in ["harbour", "city", "river"].into_iter().enumerate() {
            let header = paragraph(&format!("The bindery agreement draft for the {name} library, {last}"));
            doc = doc.header_part(&format!("rIdH{k}"), &header);
            doc = doc.image("document.xml", &format!("rId9{k}"), &format!("{k}.png"), &png([k as u8, 0, 0]));
        }
        doc
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 192, ..ProptestConfig::default() })]
        #[test]
        fn any_pair_gives_a_sound_report((a, b) in pair(), kinds in prop::collection::vec(0..Kind::ALL.len(), 0..3)) {
            let (a, b) = (read(&build(&a), View::Accept), read(&build(&b), View::Accept));
            report(&a, &b, &CompareOptions::default());
            let kinds = kinds.into_iter().map(|k| Kind::ALL[k]).collect();
            report(&a, &b, &CompareOptions { kinds, ..CompareOptions::default() });
        }
    }
}
