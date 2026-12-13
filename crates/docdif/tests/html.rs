//! The HTML report's structure: what it must hold for any comparison
//! ([`check`]), and what it shows for particular ones.

use std::collections::{BTreeSet, HashSet};

use docdif::docx::diff::{CompareOptions, Comparison, Kind, Status, compare};
use docdif::docx::html::{Report, render};
use docdif::docx::model::{Document, View};
use docdif::docx::read_bytes;
use docdif_fixtures::{
    Content, HeaderType, RawDocument, agreement, basic, content, escape, notes, notes_xml, numbered, numbered_document,
    paragraph, picture_run, png, run, styled, table, text_box_run, tracked, with_headings,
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
    assert_eq!(counted, all.len());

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
    let style = &html[html.find("<style>").unwrap()..html.find("</style>").unwrap()];
    assert!(!style.contains("url(") && !style.contains("@import"));
}

fn report(a: &Document, b: &Document, options: &CompareOptions) -> (String, Comparison) {
    let c = compare(a, b, options);
    let html = render(&c, a, b, &Report { base: "base.docx", other: "other.docx", warnings: &[] });
    check(&html, &c);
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
    assert!(html.contains("표시 제외"));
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
