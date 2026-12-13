//! The reader on the Word-saved fixtures in `fixtures/word/`: the facts
//! TODO.md records as observed there, held by a test so a re-saved fixture
//! or a reader change cannot drift from them unnoticed.
//!
//! Each test checks the shape Word wrote (in `word/document.xml`) and how
//! the reader reads it. Every word in the fixtures is invented
//! (`scripts/word_fixture.py`).

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use docdif::docx::diff::{CompareOptions, compare};
use docdif::docx::model::{
    Block, Document, Emphasis, HeaderType, Image, Location, Look, Numbering, Paragraph, RevisionKind, Table, View,
    all_paragraphs,
};
use docdif::docx::read_path;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/word").join(name)
}

fn read(name: &str, view: View) -> Document {
    read_path(&fixture(name), view).unwrap()
}

/// The main part as Word wrote it.
fn document_xml(name: &str) -> String {
    part_xml(name, "word/document.xml")
}

fn count(xml: &str, needle: &str) -> usize {
    xml.matches(needle).count()
}

fn paragraph<'a>(doc: &'a Document, starts: &str) -> &'a Paragraph {
    doc.paragraphs().find(|p| p.text.starts_with(starts)).unwrap()
}

fn table(doc: &Document) -> &Table {
    let tables: Vec<&Table> = doc.tables().collect();
    assert_eq!(tables.len(), 1);
    tables[0]
}

fn kinds(doc: &Document) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for r in &doc.revisions {
        *out.entry(format!("{:?}", r.kind)).or_default() += 1;
    }
    out
}

#[test]
fn fields_are_complex_and_read_as_their_cached_results() {
    for name in ["word-saved.docx", "word-tracked.docx"] {
        let xml = document_xml(name);
        assert_eq!(count(&xml, "<w:fldSimple"), 0, "{name}");
        // The table of contents, four PAGEREFs, and the cross-reference.
        assert_eq!(count(&xml, r#"<w:fldChar w:fldCharType="begin"/>"#), 6, "{name}");
        assert_eq!(count(&xml, r#"<w:fldChar w:fldCharType="end"/>"#), 6, "{name}");
        assert_eq!(count(&xml, " TOC \\o "), 1, "{name}");
        assert_eq!(count(&xml, " PAGEREF _Toc"), 4, "{name}");
        assert_eq!(count(&xml, " \\w \\h "), 1, "{name}");
        // The table of contents is not a content control, and the only
        // markup-compatibility block is the text box's.
        assert_eq!(count(&xml, "<w:sdt>") + count(&xml, "<w:sdt "), 0, "{name}");
        assert_eq!(count(&xml, "<mc:AlternateContent>"), 1, "{name}");

        let doc = read(name, View::Accept);
        assert!(doc.paragraphs().all(|p| !p.text.contains("PAGEREF") && !p.text.contains("TOC")), "{name}");
        let toc: Vec<&str> = doc
            .paragraphs()
            .filter(|p| p.style.as_deref().is_some_and(|s| s.starts_with("TOC")))
            .map(|p| p.text.as_str())
            .collect();
        // The field's cached result: the entries and their page numbers.
        assert_eq!(toc.len(), 4, "{name}");
        assert_eq!(toc[1], "1\tScope of work\t1", "{name}");
        assert_eq!(paragraph(&doc, "See clause").text, "See clause 2", "{name}");
    }
}

#[test]
fn numbering_is_direct_and_headings_come_from_styles() {
    let xml = document_xml("word-saved.docx");
    assert_eq!(count(&xml, "<w:numPr>"), 9);
    let doc = read("word-saved.docx", View::Accept);
    let numbered: Vec<&Numbering> = doc.paragraphs().filter_map(|p| p.numbering.as_deref()).collect();
    assert_eq!(numbered.len(), 9);
    assert!(numbered.iter().all(|n| n.num == 1));
    assert_eq!(numbered.iter().filter(|n| n.level == 0).count(), 3);
    assert_eq!(numbered.iter().filter(|n| n.level == 1).count(), 6);
    let levels: Vec<u8> = doc.paragraphs().filter_map(|p| p.outline).collect();
    assert_eq!(levels, [0, 1, 1, 1]);
}

#[test]
fn the_saved_fixture_has_two_sections_a_merged_cell_and_no_revisions() {
    let xml = document_xml("word-saved.docx");
    assert_eq!(count(&xml, r#"<w:gridSpan w:val="2"/>"#), 1);
    assert_eq!(count(&xml, "<w:vMerge"), 0);
    let doc = read("word-saved.docx", View::Accept);
    assert!(doc.revisions.is_empty());
    assert_eq!(doc.paragraphs().count(), 20);
    assert_eq!(doc.sections.len(), 2);
    let table = table(&doc);
    let widths: Vec<Vec<u32>> = table.rows.iter().map(|r| r.cells.iter().map(|c| c.span).collect()).collect();
    assert_eq!(widths, [vec![1, 1, 1], vec![1, 1, 1], vec![1, 2]]);
    assert_eq!(table.texts()[2], ["Cleaning", "40"]);
    assert!(doc.not_compared.is_empty());
    assert_eq!((doc.footnotes.len(), doc.endnotes.len()), (1, 1));
}

#[test]
fn the_tracked_fixture_holds_each_kind_of_revision() {
    let xml = document_xml("word-tracked.docx");
    for (needle, n) in [
        ("<w:ins ", 7),
        ("<w:del ", 2),
        // A relocated paragraph: its runs and its paragraph mark.
        ("<w:moveFrom ", 2),
        ("<w:moveTo ", 2),
        ("<w:moveFromRangeStart ", 1),
        ("<w:moveToRangeStart ", 1),
        ("<w:rPrChange ", 2),
        ("<w:pPrChange ", 1),
    ] {
        assert_eq!(count(&xml, needle), n, "{needle}");
    }
    // A deleted paragraph mark: `w:del` in a paragraph's `w:rPr`.
    assert_eq!(count(&xml, "<w:rPr><w:del "), 1);

    let accepted = read("word-tracked.docx", View::Accept);
    let rejected = read("word-tracked.docx", View::Reject);
    let expected: BTreeMap<String, usize> = [
        ("Insert", 3),
        ("Delete", 1),
        ("MoveFrom", 1),
        ("MoveTo", 1),
        ("ParagraphInsert", 3),
        ("ParagraphDelete", 2),
        ("RowInsert", 1),
        ("Format", 3),
    ]
    .into_iter()
    .map(|(k, n)| (k.to_owned(), n))
    .collect();
    assert_eq!(kinds(&accepted), expected);
    // The revisions are the file's, whichever view is read.
    assert_eq!(accepted.revisions, rejected.revisions);
    assert!(accepted.revisions.iter().all(|r| r.author.is_some() && r.date.is_some()));

    let one = |kind: RevisionKind| accepted.revisions.iter().find(|r| r.kind == kind).unwrap();
    // Body paragraphs are counted as written, every change shown.
    assert_eq!(one(RevisionKind::ParagraphDelete).at, Location::Paragraph { paragraph: 11 });
    assert_eq!(one(RevisionKind::MoveTo).at, Location::Paragraph { paragraph: 14 });
    assert_eq!(one(RevisionKind::MoveFrom).at, Location::Paragraph { paragraph: 16 });
    assert_eq!(one(RevisionKind::MoveTo).text, one(RevisionKind::MoveFrom).text);
    assert_eq!(one(RevisionKind::RowInsert).at, Location::Table { table: 1, row: 4, column: None });
    let inserted: Vec<&str> =
        accepted.revisions.iter().filter(|r| r.kind == RevisionKind::Insert).map(|r| r.text.as_str()).collect();
    assert_eq!(inserted, ["damaged ", "Labels", "main "]);
    // A change in a text box is placed at the paragraph it hangs off.
    let boxed = accepted.revisions.iter().find(|r| r.text == "main ").unwrap();
    assert_eq!(boxed.at, Location::Paragraph { paragraph: 18 });
    let p = paragraph(&accepted, "See clause");
    assert_eq!(all_paragraphs(&p.text_boxes[0].blocks)[0].text, "Courier route: main north gate");
}

#[test]
fn rejecting_every_change_gives_back_the_saved_document() {
    let saved = read("word-saved.docx", View::Accept);
    let mut rejected = read("word-tracked.docx", View::Reject);
    // Word writes the list's own indent into the old properties of the
    // paragraph whose mark was deleted.
    let pays = rejected.body.iter_mut().find_map(|b| match b {
        Block::Paragraph(p) if p.text.starts_with("The library pays") => Some(p),
        _ => None,
    });
    assert_eq!(std::mem::take(&mut pays.unwrap().indent), 992);
    assert_eq!(rejected.body, saved.body);
    assert_eq!(rejected.sections.len(), 2);
}

#[test]
fn bold_set_as_a_tracked_change_follows_the_view() {
    let emphasis = |view| {
        let doc = read("word-tracked.docx", view);
        doc.paragraphs().find(|p| p.text == "Scope of work").unwrap().emphasis.clone()
    };
    assert!(emphasis(View::Reject).is_empty());
    let bold = Look { bold: true, ..Look::default() };
    assert_eq!(emphasis(View::Accept), [Emphasis { range: 0..13, look: bold }]);
}

#[test]
fn accepting_every_change_joins_moves_and_inserts() {
    let saved = read("word-saved.docx", View::Accept);
    let doc = read("word-tracked.docx", View::Accept);
    // The deleted paragraph mark joins two paragraphs into one.
    assert_eq!(doc.paragraphs().count(), saved.paragraphs().count() - 1);
    let joined = paragraph(&saved, "The library pays").text.clone() + &paragraph(&saved, "Fees are due").text;
    let pays = paragraph(&doc, "The library pays");
    assert_eq!(pays.text, joined);
    let numbering = pays.numbering.as_deref().unwrap();
    assert_eq!((numbering.num, numbering.level), (1, 1));

    // The moved paragraph stands above the term paragraph, and the
    // paragraph it left is gone with its mark.
    let moved = &doc.revisions.iter().find(|r| r.kind == RevisionKind::MoveTo).unwrap().text;
    let texts: Vec<&str> = doc.paragraphs().map(|p| p.text.as_str()).collect();
    let at = texts.iter().position(|t| t == moved).unwrap();
    assert!(texts[at + 1].starts_with("이 계약의 기간"));
    assert_eq!(texts.iter().filter(|t| *t == moved).count(), 1);
    let empty_listed = doc.paragraphs().filter(|p| p.text.is_empty() && p.numbering.is_some()).count();
    // The deleted sentence's paragraph.
    assert_eq!(empty_listed, 1);

    assert!(paragraph(&doc, "The bindery repairs").text.contains(" damaged "));
    let rows = table(&doc).texts();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[3], ["Labels", ""]);
    assert!(doc.body.iter().all(|b| !matches!(b, Block::Paragraph(p) if p.text.contains("cleans each volume"))));
}

fn part_xml(name: &str, part: &str) -> String {
    let file = std::fs::File::open(fixture(name)).unwrap();
    let mut zip = zip::ZipArchive::new(file).unwrap();
    let mut xml = String::new();
    zip.by_name(part).unwrap().read_to_string(&mut xml).unwrap();
    xml
}

fn story_text(blocks: &[Block]) -> Vec<String> {
    all_paragraphs(blocks).iter().map(|p| p.text.clone()).collect()
}

#[test]
fn a_text_box_is_one_choice_with_a_vml_fallback_and_is_read_once() {
    let xml = document_xml("word-saved.docx");
    assert_eq!(count(&xml, r#"<mc:Choice Requires="wps">"#), 1);
    assert_eq!(count(&xml, "<wps:txbx>"), 1);
    assert_eq!(count(&xml, "<v:textbox"), 1);
    assert_eq!(count(&xml, "<w:txbxContent>"), 2);
    // Anchored, not inline, and at the paragraph it was added to.
    assert_eq!(count(&xml, "<wp:anchor "), 1);

    let doc = read("word-saved.docx", View::Accept);
    let p = paragraph(&doc, "See clause");
    assert_eq!(p.text, "See clause 2", "the text box is not part of the paragraph's text");
    assert_eq!(p.text_boxes.len(), 1);
    assert_eq!(story_text(&p.text_boxes[0].blocks), ["Courier route: north gate"]);
    assert_eq!(doc.body_text_boxes(), 1);
}

#[test]
fn an_inline_picture_keeps_its_bytes_and_is_found_through_its_relationship() {
    let xml = document_xml("word-saved.docx");
    assert_eq!(count(&xml, "<wp:inline "), 1);
    assert_eq!(count(&xml, "<a:blip r:embed="), 1);
    let rels = part_xml("word-saved.docx", "word/_rels/document.xml.rels");
    assert!(rels.contains(r#"relationships/image" Target="media/image1.png""#), "{rels}");

    let saved = read("word-saved.docx", View::Accept);
    let tracked = read("word-tracked.docx", View::Accept);
    let picture = |doc: &Document| paragraph(doc, "Schedule").pictures.clone();
    assert!(matches!(picture(&saved)[..], [Image::Embedded(_)]));
    assert_eq!(picture(&saved), picture(&tracked));
    assert_eq!(saved.body_pictures(), 1);
}

#[test]
fn notes_headers_and_footers_are_read_and_the_second_section_names_none() {
    let doc = read("word-saved.docx", View::Accept);
    // Word puts a space between the note's mark and its text.
    let note = |blocks: &[Block]| story_text(blocks).concat();
    assert_eq!(note(&doc.footnotes[0].blocks), " Fees exclude tax.");
    assert_eq!(note(&doc.endnotes[0].blocks), " 서명일은 마지막 당사자가 서명한 날로 한다.");
    assert_eq!(paragraph(&doc, "Fees are due").notes.len() + paragraph(&doc, "The library pays").notes.len(), 1);

    // Word writes even-page parts too, without turning even pages on.
    let xml = document_xml("word-saved.docx");
    assert_eq!(count(&xml, "<w:headerReference "), 3);
    assert_eq!(count(&xml, "<w:footerReference "), 3);
    assert!(!part_xml("word-saved.docx", "word/settings.xml").contains("evenAndOddHeaders"));
    assert!(!doc.even_and_odd);
    let (s1, s2) = (&doc.sections[0], &doc.sections[1]);
    assert!(s1.title_page && s1.headers.even.is_some());
    assert_eq!((s2.headers.default, s2.footers.default), (None, None));
    assert!(s2.landscape && !s1.landscape);

    let header = |footer, section, slot| {
        doc.header_in(footer, section, slot).map(|k| note(&if footer { &doc.footers } else { &doc.headers }[k].blocks))
    };
    assert_eq!(header(false, 0, HeaderType::Default).as_deref(), Some("Bindery service agreement"));
    assert_eq!(header(false, 1, HeaderType::Default).as_deref(), Some("Bindery service agreement"));
    assert_eq!(header(false, 0, HeaderType::First).as_deref(), Some("Harbour Library"));
    assert_eq!(header(false, 0, HeaderType::Even), None);

    // The page number is a complex field; the first page's date a simple one.
    let field = |slot| {
        let story = &doc.footers[doc.header_in(true, 0, slot).unwrap()];
        all_paragraphs(&story.blocks).iter().flat_map(|p| p.fields.clone()).collect::<Vec<_>>()
    };
    let page = field(HeaderType::Default);
    assert_eq!((page[0].instruction.as_str(), page[0].computed), (r"PAGE \* MERGEFORMAT", true));
    let date = field(HeaderType::First);
    assert_eq!((date[0].instruction.as_str(), date[0].computed), (r"DATE \* MERGEFORMAT", true));
    assert!(part_xml("word-saved.docx", "word/footer3.xml").contains(r#"<w:fldSimple w:instr=" DATE "#));
}

const NUMBERING: &str = "word-numbering.docx";

/// Every labelled paragraph of the body and its table, in order.
fn labels(doc: &Document) -> Vec<(String, String)> {
    all_paragraphs(&doc.body)
        .iter()
        .filter(|p| !p.label().is_empty())
        .map(|p| (p.label().to_owned(), p.text.clone()))
        .collect()
}

#[test]
fn word_writes_each_kind_of_list_as_the_numbering_rules_expect() {
    let numbering = part_xml(NUMBERING, "word/numbering.xml");
    let styles = part_xml(NUMBERING, "word/styles.xml");
    let document = document_xml(NUMBERING);
    for format in [
        "ganada",
        "decimalEnclosedCircle",
        "chosung",
        "koreanCounting",
        "koreanDigital",
        "koreanLegal",
        "koreanDigital2",
        "decimalZero",
        "lowerLetter",
        "upperRoman",
        "bullet",
    ] {
        assert!(numbering.contains(&format!(r#"<w:numFmt w:val="{format}"/>"#)), "{format}");
    }
    assert!(numbering.contains(r#"<w:lvlText w:val="제%1조"/>"#));
    assert!(numbering.contains("<w:isLgl/>"));
    // Restarted with `w:startOverride`, and a level replaced whole.
    assert!(numbering.contains(r#"<w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride>"#));
    assert!(numbering.contains(r#"<w:lvlOverride w:ilvl="0"><w:lvl w:ilvl="0">"#));
    // A style's level and its list's level name each other; the first
    // level is left out of the style.
    for (style, level) in [("Heading1", ""), ("Heading2", r#"<w:ilvl w:val="1"/>"#), ("Shelf", "")] {
        assert!(numbering.contains(&format!(r#"<w:pStyle w:val="{style}"/>"#)), "{style}");
        let at = styles.find(&format!(r#"w:styleId="{style}""#)).unwrap();
        let end = at + styles[at..].find("</w:style>").unwrap();
        assert!(styles[at..end].contains(&format!("<w:numPr>{level}<w:numId ")), "{style}");
    }
    assert_eq!(count(&document, r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="0"/></w:numPr>"#), 1);
    // The tracked change of level keeps the old one.
    assert_eq!(count(&document, "<w:pPrChange "), 1);
}

#[test]
fn every_label_of_the_numbering_document_is_the_one_word_shows() {
    // What Word's ListString gives; scripts/numbering_parity.py checks it
    // against Word itself.
    let before: &[(&str, &str)] = &[
        ("제1조", "Loans"),
        ("1.1", "The library lends volumes to the bindery."),
        ("1.2", "Each loan lasts thirty days."),
        ("1.2.1", "A loan may be renewed once."),
        // Empty, and counted.
        ("1.2.2", ""),
        ("1.2.3", "A renewal is asked for in writing."),
        // "Note to the reader" opts out with numId 0.
        ("제2조", "요금"),
        ("2.1", "요금은 매월 말에 정산한다."),
        ("가.", "대여 목록을 확인한다."),
        ("①", "서가 번호를 적는다."),
        ("ㄱ)", "겉장을 살핀다."),
        ("(하나)", "책등을 살핀다."),
        ("일)", "면지를 살핀다."),
        ("[일]", "실을 살핀다."),
        ("一.", "풀을 살핀다."),
        ("01.", "Weigh the volume."),
        ("(a)", "Sign the list."),
        ("Part I", "Crates"),
        ("1.1", "Pine crates"),
        ("1.2", "Oak crates"),
        ("Step 1:", "Open the crate."),
        ("Step 2:", "Count the volumes."),
        ("Step 3:", "Close the crate."),
        ("Step 1:", "Label the crate."),
        ("Step 2:", "Seal the crate."),
        ("I.", "North shelf"),
        ("II.", "South shelf"),
        ("III.", "East shelf"),
        ("IV.", "West shelf"),
        ("•", "Tape"),
        ("•", "Thread"),
        ("1)", "Spine"),
        ("2)", "Cover"),
        ("3)", ""),
        ("4)", "Endpapers"),
        ("Box 1.", "Tape measures"),
        ("Box 2.", "Awls"),
        ("Box 5.", "Needles"),
        ("Box 6.", "Beeswax"),
        ("Box 7.", "Bone folders"),
        // The replaced level letters the count it shares.
        ("Box H.", "Linen"),
    ];
    let owned = |all: &[(&str, &str)]| -> Vec<(String, String)> {
        all.iter().map(|(l, t)| ((*l).to_owned(), (*t).to_owned())).collect()
    };
    assert_eq!(labels(&read(NUMBERING, View::Reject)), owned(before));

    // Accepted: a clause inserted, a step deleted, and a crate moved up a
    // level, each renumbering what follows it.
    let mut after = before.to_vec();
    after.remove(21);
    after.insert(2, ("1.2", "The bindery signs for each loan."));
    for (at, label) in [(3, "1.3"), (4, "1.3.1"), (5, "1.3.2"), (6, "1.3.3"), (20, "Part II"), (22, "Step 2:")] {
        after[at].0 = label;
    }
    assert_eq!(labels(&read(NUMBERING, View::Accept)), owned(&after));
}

#[test]
fn the_numbering_documents_tracked_changes_are_three_changes_and_the_rest_computed() {
    let (before, after) = (read(NUMBERING, View::Reject), read(NUMBERING, View::Accept));
    let result = compare(&before, &after, &CompareOptions::default());
    let ids: Vec<&str> = result.changes.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["body:-:p4:paragraph", "body:p22:p23:numbering", "body:p24:-:paragraph"]);
    assert_eq!(result.summary.computed, 4);
}
