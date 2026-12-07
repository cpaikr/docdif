//! The M2 comparison kinds on the content fixture: notes, headers and
//! footers, pictures, text boxes, sections, and computed fields. Each
//! variant changes one thing and must give exactly the expected change.

use docdif::docx::diff::{CompareOptions, Comparison, Kind, Status, compare};
use docdif::docx::model::{Document, View};
use docdif::docx::read_bytes;
use docdif_fixtures::{
    Content, DEFAULT_PAGE, HeaderType as Slot, RawDocument, content, field_runs, notes_xml, paragraph, picture_run,
    png, run, styled, table, text_box_run, with_headings,
};

fn read(doc: &RawDocument) -> Document {
    read_bytes(doc.to_bytes(), View::Accept).unwrap()
}

fn run_both(a: &RawDocument, b: &RawDocument) -> Comparison {
    compare(&read(a), &read(b), &CompareOptions::default())
}

fn ids(c: &Comparison) -> Vec<(String, Kind, Status)> {
    c.changes.iter().map(|c| (c.id.clone(), c.kind, c.status)).collect()
}

/// A named variant of the content fixture.
type Variant = (&'static str, fn(&mut Content));

/// A named variant with the one change id and kind it must give.
type Case = (&'static str, fn(&mut Content), &'static str, Kind);

fn one(id: &str, kind: Kind) -> Vec<(String, Kind, Status)> {
    vec![(id.to_owned(), kind, Status::Changed)]
}

/// Compares the default content fixture with a variant, both ways.
fn variant(change: impl FnOnce(&mut Content)) -> (Comparison, Comparison) {
    let mut c = Content::default();
    change(&mut c);
    let (a, b) = (content(&Content::default()), content(&c));
    (run_both(&a, &b), run_both(&b, &a))
}

#[test]
fn the_content_fixture_compares_equal_to_itself() {
    let doc = content(&Content::default());
    let c = run_both(&doc, &doc);
    assert!(c.changes.is_empty(), "{:?}", ids(&c));
    assert_eq!(c.summary.computed, 0);
}

#[test]
fn each_variant_gives_exactly_its_change_both_ways() {
    let cases: Vec<Case> = vec![
        ("footnote", |c| c.footnote = "Fees include tax.".into(), "note:f1:f1:note", Kind::Note),
        ("endnote", |c| c.endnote = "서명일은 첫 당사자가 서명한 날로 한다.".into(), "note:e1:e1:note", Kind::Note),
        (
            "header",
            |c| c.header = "Bindery services agreement".into(),
            "header:s1.default:s1.default:header",
            Kind::Header,
        ),
        (
            "first header",
            |c| c.first_header = "Harbour City Library".into(),
            "header:s1.first:s1.first:header",
            Kind::Header,
        ),
        ("text box", |c| c.text_box = "Courier route: south gate".into(), "body:p4:p4:x1-1", Kind::Textbox),
        ("picture", |c| c.picture = [40, 40, 200], "body:p3:p3:i1-1", Kind::Picture),
        ("merge field", |c| c.merged = "Quill Bindery".into(), "body:p7:p7:text", Kind::Text),
        ("landscape", |c| c.landscape = true, "section:s2:s2:section", Kind::Section),
    ];
    for (name, change, id, kind) in cases {
        let (forward, back) = variant(change);
        assert_eq!(ids(&forward), one(id, kind), "{name}");
        assert_eq!(ids(&back), one(id, kind), "{name}, swapped");
        assert_eq!(forward.summary.computed, 0, "{name}");
    }
}

#[test]
fn computed_results_are_counted_not_listed() {
    let cases: Vec<Variant> = vec![
        ("page number", |c| c.page = "2".into()),
        ("cross-reference", |c| c.reference = "3".into()),
        ("date", |c| c.date = "8 December 2026".into()),
    ];
    for (name, change) in cases {
        let (forward, back) = variant(change);
        assert!(forward.changes.is_empty(), "{name}: {:?}", ids(&forward));
        assert!(back.changes.is_empty(), "{name}, swapped");
        assert_eq!((forward.summary.computed, back.summary.computed), (1, 1), "{name}");
    }
}

#[test]
fn a_changed_note_carries_its_text_and_where_it_is_referenced() {
    let (c, _) = variant(|c| c.footnote = "Fees include tax.".into());
    let change = &c.changes[0];
    let (base, other) = (change.base.as_ref().unwrap(), change.other.as_ref().unwrap());
    assert_eq!((base.footnote, base.paragraph), (Some(1), Some(2)));
    assert_eq!((base.text.as_str(), other.text.as_str()), ("Fees exclude tax.", "Fees include tax."));
    assert!(change.marks.is_some());
}

fn noted(paragraphs: &[(&str, &str)], notes: &[(&str, &str)]) -> RawDocument {
    let blocks: Vec<String> = paragraphs
        .iter()
        .map(|(text, id)| format!(r#"<w:p>{}<w:r><w:footnoteReference w:id="{id}"/></w:r></w:p>"#, run(text)))
        .collect();
    let blocks = blocks.concat();
    with_headings(&blocks).footnotes(&notes_xml("footnote", notes))
}

#[test]
fn notes_pair_through_their_references_whatever_their_ids() {
    let a = noted(&[("First clause.", "1"), ("Second clause.", "2")], &[("1", "Alpha note."), ("2", "Beta note.")]);
    // The same notes, numbered the other way round, and the second edited.
    let b =
        noted(&[("First clause.", "7"), ("Second clause.", "3")], &[("3", "Beta note, edited."), ("7", "Alpha note.")]);
    let c = run_both(&a, &b);
    assert_eq!(ids(&c), one("note:f2:f1:note", Kind::Note));
    assert_eq!(ids(&run_both(&b, &a)), one("note:f1:f2:note", Kind::Note));
}

#[test]
fn a_note_removed_with_its_paragraph_is_listed_on_one_side() {
    let a = noted(&[("First clause.", "1"), ("Second clause.", "2")], &[("1", "Alpha note."), ("2", "Beta note.")]);
    let b = noted(&[("First clause.", "1")], &[("1", "Alpha note.")]);
    let c = run_both(&a, &b);
    let kinds: Vec<(String, Kind, Status)> = ids(&c);
    assert!(kinds.contains(&("note:f2:-:note".to_owned(), Kind::Note, Status::OnlyBase)), "{kinds:?}");
    let back = ids(&run_both(&b, &a));
    assert!(back.contains(&("note:-:f2:note".to_owned(), Kind::Note, Status::OnlyOther)), "{back:?}");
}

#[test]
fn even_page_headers_are_compared_only_when_in_use() {
    let doc = |text: &str, even: bool| {
        let d = with_headings(&paragraph("Body.")).header(Slot::Even, &paragraph(text));
        if even { d.settings("<w:evenAndOddHeaders/>") } else { d }
    };
    assert!(run_both(&doc("Even A", false), &doc("Even B", false)).changes.is_empty());
    assert_eq!(
        ids(&run_both(&doc("Even A", true), &doc("Even B", true))),
        one("header:s1.even:s1.even:header", Kind::Header)
    );
}

#[test]
fn a_section_with_its_own_header_is_compared_with_the_inherited_one() {
    let two = |second: Option<&str>| {
        let first = r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="rIdA"/></w:sectPr></w:pPr><w:r><w:t>One.</w:t></w:r></w:p>"#;
        let mut d =
            with_headings(&format!("{first}{}", paragraph("Two."))).header_part("rIdA", &paragraph("Shared header"));
        if let Some(text) = second {
            d = d
                .header_part("rIdB", &paragraph(text))
                .section(&format!(r#"<w:headerReference w:type="default" r:id="rIdB"/>{DEFAULT_PAGE}"#));
        }
        d
    };
    // Section 2 names its own header with the same text: nothing changes.
    assert!(run_both(&two(None), &two(Some("Shared header"))).changes.is_empty());
    assert_eq!(
        ids(&run_both(&two(None), &two(Some("Own header")))),
        one("header:s2.default:s2.default:header", Kind::Header)
    );
}

#[test]
fn a_new_table_of_contents_is_one_change_and_its_entries_are_computed() {
    let toc = concat!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> TOC \o "1-3" </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Scope	1</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Fees	2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
    );
    let a = with_headings(&paragraph("Body."));
    let b = with_headings(&format!("{toc}{}", paragraph("Body.")));
    // The paragraph where the field begins holds its instruction, so the
    // new table of contents is listed once; the entries after it are
    // Word's to recompute.
    let c = run_both(&a, &b);
    assert_eq!(ids(&c), [("body:-:p1:paragraph".to_owned(), Kind::Paragraph, Status::OnlyOther)]);
    assert_eq!(c.changes[0].other.as_ref().unwrap().text, "Scope	1");
    assert_eq!(c.summary.computed, 1);
    let back = run_both(&b, &a);
    assert_eq!(ids(&back), [("body:p1:-:paragraph".to_owned(), Kind::Paragraph, Status::OnlyBase)]);
    assert_eq!(back.summary.computed, 1);
}

#[test]
fn pictures_in_new_paragraphs_and_table_cells_and_linked_pictures_are_compared() {
    let with_picture = |colour: [u8; 3], extra: bool| {
        let cell_picture = format!("<w:p>{}</w:p>", picture_run("rIdImg1"));
        let grid = table(&[&["Item", "Photo"]])
            .replace(">Photo</w:t></w:r>", &format!(">Photo</w:t></w:r>{}", picture_run("rIdImg1")));
        let mut blocks = format!("{}{grid}", paragraph("Body."));
        if extra {
            blocks.push_str(&cell_picture);
        }
        with_headings(&blocks).image("document.xml", "rIdImg1", "image1.png", &png(colour))
    };
    // Only the cell's picture changes.
    let c = run_both(&with_picture([1, 1, 1], false), &with_picture([2, 2, 2], false));
    assert_eq!(c.changes.len(), 1, "{:?}", ids(&c));
    assert_eq!(c.changes[0].kind, Kind::Picture);
    assert!(c.changes[0].id.contains("c2-2"), "{}", c.changes[0].id);
    // A paragraph holding only a picture is a new block.
    let c = run_both(&with_picture([1, 1, 1], false), &with_picture([1, 1, 1], true));
    assert!(ids(&c).iter().any(|(_, k, s)| *k == Kind::Picture && *s == Status::OnlyOther), "{:?}", ids(&c));

    let linked = |target: &str| {
        with_headings(&format!("<w:p>{}{}</w:p>", run("Map: "), picture_run("rIdL"))).linked_image(
            "document.xml",
            "rIdL",
            target,
        )
    };
    let c = run_both(&linked("file:///maps/a.png"), &linked("file:///maps/b.png"));
    assert_eq!(ids(&c), one("body:p1:p1:i1-1", Kind::Picture));
    let other = c.changes[0].other.as_ref().unwrap();
    assert_eq!(other.image.as_deref(), Some("link:file:///maps/b.png"));
}

#[test]
fn text_box_text_is_not_part_of_its_paragraph() {
    let boxed = |text: &str| with_headings(&format!("<w:p>{}{}</w:p>", run("Route below."), text_box_run(text)));
    let c = run_both(&boxed("North gate"), &boxed("South gate"));
    assert_eq!(ids(&c), one("body:p1:p1:x1-1", Kind::Textbox));
    let c = run_both(&boxed("North gate"), &with_headings(&paragraph("Route below.")));
    assert_eq!(c.changes.len(), 1, "{:?}", ids(&c));
    assert_eq!((c.changes[0].kind, c.changes[0].status), (Kind::Textbox, Status::OnlyBase));
}

#[test]
fn a_field_inside_a_note_or_footer_is_compared_by_instruction() {
    let footer = |code: &str, result: &str| {
        with_headings(&paragraph("Body."))
            .footer(Slot::Default, &format!("<w:p>{}{}</w:p>", run("Page "), field_runs(code, result)))
    };
    let c = run_both(&footer("PAGE", "1"), &footer("PAGE", "4"));
    assert!(c.changes.is_empty());
    assert_eq!(c.summary.computed, 1);
    let c = run_both(&footer("PAGE", "1"), &footer("NUMPAGES", "1"));
    assert_eq!(ids(&c), one("footer:s1.default:s1.default:footer", Kind::Footer));
}

#[test]
fn notes_referenced_from_table_cells_and_text_boxes_pair_through_their_references() {
    let refer = |xml: String, text: &str, id: &str| {
        let at = format!(">{text}</w:t></w:r>");
        xml.replace(&at, &format!(r#"{at}<w:r><w:footnoteReference w:id="{id}"/></w:r>"#))
    };
    let doc = |cell_id: &str, box_id: &str, notes: &[(&str, &str)]| {
        let blocks = [
            styled("Heading1", "Terms"),
            refer(table(&[&["Item", "Fee"]]), "Fee", cell_id),
            format!("<w:p>{}{}</w:p>", run("Route below."), refer(text_box_run("Boxed"), "Boxed", box_id)),
        ]
        .concat();
        with_headings(&blocks).footnotes(&notes_xml("footnote", notes))
    };
    // The notes are rewritten whole and renumbered: only their references
    // can pair them.
    let a = doc("1", "2", &[("1", "Alpha note about binding."), ("2", "Beta note on couriers.")]);
    let b = doc("5", "4", &[("4", "Delta replaced wholesale."), ("5", "Gamma entirely rewritten.")]);
    let c = run_both(&a, &b);
    assert_eq!(
        ids(&c),
        [
            ("note:f2:f1:note".to_owned(), Kind::Note, Status::Changed),
            ("note:f1:f2:note".to_owned(), Kind::Note, Status::Changed),
        ]
    );
    // The text box's note is at the paragraph anchoring it; the cell's at
    // its table, row, and column; both under the heading.
    let (boxed, cell) = (c.changes[0].base.as_ref().unwrap(), c.changes[1].base.as_ref().unwrap());
    assert_eq!((boxed.footnote, boxed.paragraph, boxed.table), (Some(2), Some(2), None));
    assert_eq!((cell.footnote, cell.table, cell.row, cell.column), (Some(1), Some(1), Some(1), Some(2)));
    assert_eq!(c.changes[1].heading, ["Terms"]);
    // Swapped, the same two pairs, in the other file's note order.
    let back = run_both(&b, &a);
    assert_eq!(
        ids(&back),
        [
            ("note:f2:f1:note".to_owned(), Kind::Note, Status::Changed),
            ("note:f1:f2:note".to_owned(), Kind::Note, Status::Changed),
        ]
    );
}

#[test]
fn many_sections_inheriting_one_header_compare_in_linear_time() {
    use docdif::docx::model::{Block, Paragraph, Section, Story};
    let mut sections = vec![Section { columns: 1, ..Section::default() }; 100_000];
    sections[0].headers.default = Some(0);
    let header = Paragraph { text: "Shared header".to_owned(), ..Paragraph::default() };
    let doc = Document {
        view: View::Accept,
        body: Vec::new(),
        sections,
        headers: vec![Story { blocks: vec![Block::Paragraph(header)] }],
        footers: Vec::new(),
        even_and_odd: false,
        footnotes: Vec::new(),
        endnotes: Vec::new(),
        styles: Vec::new(),
        revisions: Vec::new(),
        not_compared: Vec::new(),
        comments: 0,
        macros: false,
    };
    // Each section looking back for its header, or each pairing reading
    // the header's text again, would take minutes.
    let start = std::time::Instant::now();
    let c = compare(&doc, &doc, &CompareOptions::default());
    assert!(c.changes.is_empty());
    assert!(start.elapsed() < std::time::Duration::from_secs(20), "{:?}", start.elapsed());
}
