//! The body comparison on synthetic documents: paragraphs inserted,
//! deleted, edited, moved, and moved and edited; table rows, columns, and
//! cells; typed labels; boilerplate; tracked-change views; and the
//! self-compare and mirror properties.

use docdif::docx::diff::{AlignMode, Change, CompareOptions, Comparison, Kind, Place, Status, StatusCounts, compare};
use docdif::docx::model::{Block, Cell, Document, Paragraph, Row as TableRow, Table, View};
use docdif::docx::read_bytes;
use docdif_fixtures::{
    DEFAULT_PAGE, HeaderType as Slot, RawDocument, clause_lists, field_runs, list_level, numbered, numbered_document,
    paragraph, picture_run, png, run as text_run, styled, table, text_box_run, with_headings,
};
use std::fmt::Write as _;

use proptest::prelude::*;

fn read(doc: &RawDocument, view: View) -> Document {
    read_bytes(doc.to_bytes(), view).unwrap()
}

fn body(blocks: &[String]) -> Document {
    read(&with_headings(&blocks.concat()), View::Accept)
}

fn paragraphs(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|t| paragraph(t)).collect()
}

fn run(base: &Document, other: &Document) -> Comparison {
    compare(base, other, &CompareOptions::default())
}

/// Where a place is, as `p3` or `t1r2c3`.
fn at(place: Option<&Place>) -> Option<String> {
    place.map(|p| {
        let part = |prefix: &str, n: Option<usize>| n.map(|n| format!("{prefix}{n}")).unwrap_or_default();
        [part("p", p.paragraph), part("t", p.table), part("r", p.row), part("c", p.column)].concat()
    })
}

type Row = (String, Kind, Status, Option<String>, Option<String>);

/// Each change as its id, kind, status, and the two places.
fn rows(c: &Comparison) -> Vec<Row> {
    c.changes.iter().map(|c| (c.id.clone(), c.kind, c.status, at(c.base.as_ref()), at(c.other.as_ref()))).collect()
}

fn row(id: &str, kind: Kind, status: Status, base: Option<&str>, other: Option<&str>) -> Row {
    (id.to_owned(), kind, status, base.map(str::to_owned), other.map(str::to_owned))
}

/// The marked parts of a change's two texts.
fn marked(c: &Change) -> (Vec<String>, Vec<String>) {
    let cut = |text: &str, runs: &[(u32, u32)]| -> Vec<String> {
        let units: Vec<u16> = text.encode_utf16().collect();
        runs.iter().map(|(s, e)| String::from_utf16(&units[*s as usize..*e as usize]).unwrap()).collect()
    };
    let marks = c.marks.as_ref().expect("a changed text carries marks");
    (cut(&c.base.as_ref().unwrap().text, &marks.base), cut(&c.other.as_ref().unwrap().text, &marks.other))
}

fn counts(same: usize, changed: usize, only_base: usize, only_other: usize, moved: usize) -> StatusCounts {
    StatusCounts { same, changed, only_base, only_other, moved }
}

const CLAUSES: [&str; 10] = [
    "The library lends its reference volumes to the bindery for repair.",
    "Each volume travels in a padded crate sealed by the courier.",
    "The bindery records the condition of every spine on arrival.",
    "Loose pages are reattached with archival paste and linen thread.",
    "Gilt lettering is restored only with the curator's written consent.",
    "Repaired volumes are photographed before they leave the workshop.",
    "The bindery invoices the library at the end of every quarter.",
    "Disputes about workmanship go first to the head conservator.",
    "Either party may end this agreement with ninety days of notice.",
    "This agreement is governed by the laws of the harbour district.",
];

#[test]
fn paragraphs_inserted_deleted_edited_moved_and_moved_and_edited() {
    let c = CLAUSES;
    let base = body(&paragraphs(&c));
    let edited = "The bindery invoices the library at the end of every month.";
    let moved_edited = "Loose pages are reattached with archival paste and cotton thread.";
    let inserted = "A spare key to the workshop is held by the night porter.";
    // Base:  1 2 3 4 5 6 7 8 9 10
    // Other: 1 3 + 6 7' 8 9 2 10 4'  (5 deleted)
    let other = body(&paragraphs(&[c[0], c[2], inserted, c[5], edited, c[7], c[8], c[1], c[9], moved_edited]));

    let result = run(&base, &other);
    assert_eq!(
        rows(&result),
        [
            row("body:p5:-:paragraph", Kind::Paragraph, Status::OnlyBase, Some("p5"), None),
            row("body:-:p3:paragraph", Kind::Paragraph, Status::OnlyOther, None, Some("p3")),
            row("body:p7:p5:text", Kind::Text, Status::Changed, Some("p7"), Some("p5")),
            row("body:p2:p8:paragraph", Kind::Paragraph, Status::Moved, Some("p2"), Some("p8")),
            row("body:p4:p10:paragraph", Kind::Paragraph, Status::Moved, Some("p4"), Some("p10")),
            row("body:p4:p10:text", Kind::Text, Status::Changed, Some("p4"), Some("p10")),
        ]
    );
    assert_eq!(marked(&result.changes[2]), (vec!["quarter".to_owned()], vec!["month".to_owned()]));
    assert_eq!(marked(&result.changes[5]), (vec!["linen".to_owned()], vec!["cotton".to_owned()]));
    assert_eq!(result.summary.blocks, counts(6, 1, 1, 1, 2));
    assert!(!result.fell_back);
}

#[test]
fn a_heading_path_locates_each_change() {
    let base = body(&[styled("Heading1", "Agreement"), styled("Heading2", "Article 1 (Loans)"), paragraph(CLAUSES[0])]);
    let other = body(&[
        styled("Heading1", "Agreement"),
        styled("Heading2", "Article 1 (Loans)"),
        paragraph("The library lends its rare volumes to the bindery for repair."),
    ]);
    let result = run(&base, &other);
    assert_eq!(rows(&result), [row("body:p3:p3:text", Kind::Text, Status::Changed, Some("p3"), Some("p3"))]);
    assert_eq!(result.changes[0].heading, ["Agreement", "Article 1 (Loans)"]);
}

// Tables. Every table test puts the table between two paragraphs, so the
// table is the body's first table and its third block.

const FEES: [[&str; 3]; 5] = [
    ["Item", "Fee", "Unit"],
    ["Rebinding", "120", "volume"],
    ["Cleaning", "40", "shelf"],
    ["Repair", "75", "page"],
    ["Boxing", "30", "box"],
];

fn table_doc(rows: &[Vec<&str>]) -> Document {
    let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
    body(&[paragraph(CLAUSES[0]), table(&rows), paragraph(CLAUSES[1])])
}

fn fees() -> Vec<Vec<&'static str>> {
    FEES.iter().map(|r| r.to_vec()).collect()
}

#[test]
fn a_table_row_inserted() {
    let mut other = fees();
    other.insert(3, vec!["Sewing", "90", "volume"]);
    let result = run(&table_doc(&fees()), &table_doc(&other));
    assert_eq!(rows(&result), [row("body:t1:t1:r-4", Kind::Table, Status::OnlyOther, None, Some("t1r4"))]);
    assert_eq!(result.changes[0].other.as_ref().unwrap().text, "Sewing | 90 | volume");
    assert_eq!(result.summary.blocks, counts(2, 1, 0, 0, 0));
}

#[test]
fn a_table_row_deleted() {
    let mut other = fees();
    other.remove(2);
    let result = run(&table_doc(&fees()), &table_doc(&other));
    assert_eq!(rows(&result), [row("body:t1:t1:r3-", Kind::Table, Status::OnlyBase, Some("t1r3"), None)]);
}

#[test]
fn a_table_column_inserted() {
    let hours = ["Hours", "3", "1", "2", "1"];
    let other: Vec<Vec<&str>> = fees().into_iter().zip(hours).map(|(r, h)| vec![r[0], h, r[1], r[2]]).collect();
    let result = run(&table_doc(&fees()), &table_doc(&other));
    assert_eq!(rows(&result), [row("body:t1:t1:c-2", Kind::Table, Status::OnlyOther, None, Some("t1c2"))]);
    assert_eq!(result.changes[0].other.as_ref().unwrap().text, "Hours");
}

#[test]
fn a_table_cell_edited() {
    let mut other = fees();
    other[3][1] = "80";
    let result = run(&table_doc(&fees()), &table_doc(&other));
    assert_eq!(
        rows(&result),
        [row("body:t1:t1:r4-4c2-2", Kind::Table, Status::Changed, Some("t1r4c2"), Some("t1r4c2"))]
    );
    let place = |p: &Option<Place>| p.as_ref().unwrap().text.clone();
    assert_eq!((place(&result.changes[0].base), place(&result.changes[0].other)), ("75".to_owned(), "80".to_owned()));
}

#[test]
fn a_table_row_moved() {
    let mut other = fees();
    let cleaning = other.remove(2);
    other.push(cleaning);
    let result = run(&table_doc(&fees()), &table_doc(&other));
    assert_eq!(rows(&result), [row("body:t1:t1:r3-5", Kind::Table, Status::Moved, Some("t1r3"), Some("t1r5"))]);
}

#[test]
fn a_table_and_a_paragraph_moved_past_each_other() {
    let rows_: Vec<&[&str]> = FEES.iter().map(<[&str; 3]>::as_slice).collect();
    let base = body(&[paragraph(CLAUSES[0]), table(&rows_), paragraph(CLAUSES[1]), paragraph(CLAUSES[2])]);
    let other = body(&[paragraph(CLAUSES[0]), paragraph(CLAUSES[1]), paragraph(CLAUSES[2]), table(&rows_)]);
    let result = run(&base, &other);
    assert_eq!(rows(&result), [row("body:t1:t1:table", Kind::Table, Status::Moved, Some("t1"), Some("t1"))]);
}

#[test]
fn two_columns_swapped_are_one_column_moved() {
    let swapped: Vec<Vec<&str>> = fees().into_iter().map(|r| vec![r[0], r[2], r[1]]).collect();
    let result = run(&table_doc(&fees()), &table_doc(&swapped));
    let changes = rows(&result);
    assert_eq!(changes.len(), 1, "{changes:?}");
    let (id, kind, status, base, other) = &changes[0];
    assert_eq!((kind, status), (&Kind::Table, &Status::Moved));
    assert!(id == "body:t1:t1:c2-3" || id == "body:t1:t1:c3-2", "{id}");
    assert!(
        base.as_deref().is_some_and(|b| b.starts_with("t1c")) && other.as_deref().is_some_and(|o| o.starts_with("t1c"))
    );
}

#[test]
fn a_column_swap_does_not_pair_a_row_with_another_row() {
    // "Paris" is in the first column of one row and the second of the
    // other; swapping the columns moves it between the rows' first cells.
    let base: Vec<Vec<&str>> = vec![vec!["Paris", "Rome"], vec!["Berlin", "Paris"]];
    let other: Vec<Vec<&str>> = vec![vec!["Rome", "Paris"], vec!["Paris", "Berlin"]];
    let result = run(&table_doc(&base), &table_doc(&other));
    let changes = rows(&result);
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!((changes[0].1, changes[0].2), (Kind::Table, Status::Moved));
    assert!(changes[0].0.starts_with("body:t1:t1:c"), "{changes:?}");
}

#[test]
fn blank_tables_and_rows_are_the_same_in_a_self_comparison() {
    let doc = body(&[
        paragraph(CLAUSES[0]),
        table(&[&[""]]),
        paragraph(CLAUSES[1]),
        table(&[&["Item", "Fee"], &["", ""], &["Repair", "75"]]),
        table(&[&[" ", ""], &["", ""]]),
    ]);
    let result = run(&doc, &doc);
    assert!(result.changes.is_empty(), "{:#?}", result.changes);
    assert_eq!(result.summary.blocks, counts(5, 0, 0, 0, 0));
    // A blank table still pairs with a blank table, not with one that has text.
    let other = body(&[paragraph(CLAUSES[0]), table(&[&["Item"]]), paragraph(CLAUSES[1])]);
    let result = run(&body(&[paragraph(CLAUSES[0]), table(&[&[""]]), paragraph(CLAUSES[1])]), &other);
    assert_eq!(result.summary.blocks, counts(2, 0, 1, 1, 0));
}

#[test]
fn a_paragraph_replaced_by_a_table_stays_at_its_position() {
    let base = body(&paragraphs(&[CLAUSES[0], CLAUSES[1]]));
    let rows_: Vec<&[&str]> = FEES.iter().map(<[&str; 3]>::as_slice).collect();
    let other = body(&[table(&rows_), paragraph(CLAUSES[2])]);
    let options = CompareOptions { align: AlignMode::Position, ..CompareOptions::default() };
    let result = compare(&base, &other, &options);
    let ids: Vec<&str> = result.changes.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["body:p1:-:paragraph", "body:-:t1:table", "body:p2:p1:text"]);
    // A limit keeps the first block's replacement, not the later edit.
    let limited = compare(&base, &other, &CompareOptions { limit: 1, ..options });
    assert_eq!(limited.changes[0].id, "body:p1:-:paragraph");
}

/// A body of `n` paragraphs, each its own text.
fn many(n: usize) -> Document {
    let body = (0..n).map(|k| Block::Paragraph(Paragraph { text: format!("clause {k}"), ..Paragraph::default() }));
    Document { body: body.collect(), ..read(&with_headings(""), View::Accept) }
}

#[test]
fn many_deletions_after_many_kept_blocks_are_placed_without_rescanning() {
    // Each deletion's place is the kept block before it: scanning every
    // kept pair for each would be 10^10 steps.
    let n = 100_000;
    let options = CompareOptions { align: AlignMode::Position, limit: 1, ..CompareOptions::default() };
    let result = compare(&many(2 * n), &many(n), &options);
    assert_eq!(result.summary.blocks, counts(n, 0, n, 0, 0));
    assert_eq!(result.changes[0].id, format!("body:p{}:-:paragraph", n + 1));
}

#[test]
fn a_wide_row_over_many_short_rows_is_compared_without_a_full_grid_scan() {
    // One row of n cells above n one-cell rows: n² grid positions, of
    // which only 2n hold a cell.
    let n = 50_000;
    let cell = |text: String| Cell {
        span: 1,
        merged_up: false,
        blocks: vec![Block::Paragraph(Paragraph { text, ..Paragraph::default() })],
    };
    let mut rows_ = vec![TableRow { before: 0, cells: (0..n).map(|k| cell(format!("head {k}"))).collect() }];
    rows_.extend((0..n).map(|k| TableRow { before: 0, cells: vec![cell(format!("row {k}"))] }));
    let doc = Document { body: vec![Block::Table(Table { rows: rows_ })], ..read(&with_headings(""), View::Accept) };
    let mut edited = doc.clone();
    let Block::Table(t) = &mut edited.body[0] else { unreachable!() };
    t.rows[n].cells[0] = cell("row edited".to_owned());
    let result = run(&doc, &edited);
    assert_eq!(rows(&result).len(), 1, "{:?}", rows(&result));
    assert_eq!(result.changes[0].id, format!("body:t1:t1:r{0}-{0}c1-1", n + 1));
}

// Typed labels: an article inserted renumbers every later one by hand.

#[test]
fn renumbered_korean_articles_still_pair() {
    let base = body(&[
        styled("Heading2", "제1조 (목적)"),
        paragraph("이 계약은 도서관과 제본소 사이의 수선 업무를 정한다."),
        styled("Heading2", "제2조 (기간)"),
        paragraph("계약 기간은 서명한 날부터 일 년으로 한다."),
        styled("Heading2", "제3조 (해지)"),
        paragraph("어느 당사자든 구십 일 전에 알리고 계약을 끝낼 수 있다."),
    ]);
    let other = body(&[
        styled("Heading2", "제1조 (목적)"),
        paragraph("이 계약은 도서관과 제본소 사이의 수선 업무를 정한다."),
        styled("Heading2", "제2조 (정의)"),
        paragraph("수선이란 표지와 책등을 원래 상태로 되돌리는 일을 말한다."),
        styled("Heading2", "제3조 (기간)"),
        paragraph("계약 기간은 서명한 날부터 일 년으로 한다."),
        styled("Heading2", "제4조 (해지)"),
        paragraph("어느 당사자든 구십 일 전에 알리고 계약을 끝낼 수 있다."),
    ]);
    let result = run(&base, &other);
    assert_eq!(
        rows(&result),
        [
            row("body:-:p3:paragraph", Kind::Paragraph, Status::OnlyOther, None, Some("p3")),
            row("body:-:p4:paragraph", Kind::Paragraph, Status::OnlyOther, None, Some("p4")),
            row("body:p3:p5:text", Kind::Text, Status::Changed, Some("p3"), Some("p5")),
            row("body:p5:p7:text", Kind::Text, Status::Changed, Some("p5"), Some("p7")),
        ]
    );
    // A short heading that changed in its number has too little in common
    // to mark word by word; its two texts are reported whole.
    let texts = |c: &Change| (c.base.as_ref().unwrap().text.clone(), c.other.as_ref().unwrap().text.clone());
    assert_eq!(texts(&result.changes[2]), ("제2조 (기간)".to_owned(), "제3조 (기간)".to_owned()));
}

#[test]
fn renumbered_decimal_clauses_still_pair() {
    let base = body(&[
        styled("Heading2", "1.1 Collection"),
        paragraph(CLAUSES[1]),
        styled("Heading2", "1.2 Inspection"),
        paragraph(CLAUSES[2]),
        styled("Heading2", "1.3 Invoicing"),
        paragraph(CLAUSES[6]),
    ]);
    // 1.1 deleted with its clause; the rest move up a number.
    let other = body(&[
        styled("Heading2", "1.1 Inspection"),
        paragraph(CLAUSES[2]),
        styled("Heading2", "1.2 Invoicing"),
        paragraph(CLAUSES[6]),
    ]);
    let result = run(&base, &other);
    assert_eq!(
        rows(&result),
        [
            row("body:p1:-:paragraph", Kind::Paragraph, Status::OnlyBase, Some("p1"), None),
            row("body:p2:-:paragraph", Kind::Paragraph, Status::OnlyBase, Some("p2"), None),
            row("body:p3:p1:text", Kind::Text, Status::Changed, Some("p3"), Some("p1")),
            row("body:p5:p3:text", Kind::Text, Status::Changed, Some("p5"), Some("p3")),
        ]
    );
}

// Boilerplate: every article ends in a near-identical notice clause.

fn notice(days: &str) -> String {
    paragraph(&format!("The bindery shall give the library written notice of any delay within {days} days."))
}

#[test]
fn boilerplate_does_not_pair_across_articles() {
    let base = body(&[
        styled("Heading2", "Article 1 (Collection)"),
        paragraph(CLAUSES[1]),
        notice("ten"),
        styled("Heading2", "Article 2 (Inspection)"),
        paragraph(CLAUSES[2]),
        notice("twenty"),
        styled("Heading2", "Article 3 (Repair)"),
        paragraph(CLAUSES[3]),
        notice("thirty"),
        styled("Heading2", "Article 4 (Return)"),
        paragraph(CLAUSES[5]),
    ]);
    // Articles 2 and 3 lose their notice clause; article 4 gains one.
    let other = body(&[
        styled("Heading2", "Article 1 (Collection)"),
        paragraph(CLAUSES[1]),
        notice("ten"),
        styled("Heading2", "Article 2 (Inspection)"),
        paragraph(CLAUSES[2]),
        styled("Heading2", "Article 3 (Repair)"),
        paragraph(CLAUSES[3]),
        styled("Heading2", "Article 4 (Return)"),
        paragraph(CLAUSES[5]),
        notice("forty"),
    ]);
    let result = run(&base, &other);
    assert_eq!(
        rows(&result),
        [
            row("body:p6:-:paragraph", Kind::Paragraph, Status::OnlyBase, Some("p6"), None),
            row("body:p9:-:paragraph", Kind::Paragraph, Status::OnlyBase, Some("p9"), None),
            row("body:-:p10:paragraph", Kind::Paragraph, Status::OnlyOther, None, Some("p10")),
        ]
    );
}

#[test]
fn boilerplate_moved_unchanged_to_another_article_is_not_a_move() {
    // As above, but article 4's new notice repeats article 2's word for
    // word: it is still one of several near twins, so it pairs only in order.
    let base = body(&[
        styled("Heading2", "Article 1 (Collection)"),
        paragraph(CLAUSES[1]),
        notice("ten"),
        styled("Heading2", "Article 2 (Inspection)"),
        paragraph(CLAUSES[2]),
        notice("twenty"),
        styled("Heading2", "Article 3 (Repair)"),
        paragraph(CLAUSES[3]),
        notice("thirty"),
        styled("Heading2", "Article 4 (Return)"),
        paragraph(CLAUSES[5]),
    ]);
    let other = body(&[
        styled("Heading2", "Article 1 (Collection)"),
        paragraph(CLAUSES[1]),
        notice("ten"),
        styled("Heading2", "Article 2 (Inspection)"),
        paragraph(CLAUSES[2]),
        styled("Heading2", "Article 3 (Repair)"),
        paragraph(CLAUSES[3]),
        styled("Heading2", "Article 4 (Return)"),
        paragraph(CLAUSES[5]),
        notice("twenty"),
    ]);
    let result = run(&base, &other);
    assert_eq!(
        rows(&result),
        [
            row("body:p6:-:paragraph", Kind::Paragraph, Status::OnlyBase, Some("p6"), None),
            row("body:p9:-:paragraph", Kind::Paragraph, Status::OnlyBase, Some("p9"), None),
            row("body:-:p10:paragraph", Kind::Paragraph, Status::OnlyOther, None, Some("p10")),
        ]
    );
    // A paragraph with no near twin that moved unchanged is still a move.
    let base = body(&paragraphs(&[CLAUSES[0], CLAUSES[1], CLAUSES[2], CLAUSES[3]]));
    let other = body(&paragraphs(&[CLAUSES[1], CLAUSES[2], CLAUSES[3], CLAUSES[0]]));
    assert_eq!(
        rows(&run(&base, &other)),
        [row("body:p1:p4:paragraph", Kind::Paragraph, Status::Moved, Some("p1"), Some("p4"))]
    );
}

#[test]
fn boilerplate_edited_in_place_pairs_within_its_article() {
    let base = body(&[
        styled("Heading2", "Article 1 (Collection)"),
        notice("ten"),
        styled("Heading2", "Article 2 (Inspection)"),
        notice("twenty"),
        styled("Heading2", "Article 3 (Repair)"),
        notice("thirty"),
    ]);
    let other = body(&[
        styled("Heading2", "Article 1 (Collection)"),
        notice("ten"),
        styled("Heading2", "Article 2 (Inspection)"),
        notice("fifteen"),
        styled("Heading2", "Article 3 (Repair)"),
        notice("thirty"),
    ]);
    let result = run(&base, &other);
    assert_eq!(rows(&result), [row("body:p4:p4:text", Kind::Text, Status::Changed, Some("p4"), Some("p4"))]);
}

// Tracked changes: the same file read in its two views.

#[test]
fn rejected_against_accepted_view_shows_the_tracked_changes() {
    let doc = docdif_fixtures::tracked();
    let (rejected, accepted) = (read(&doc, View::Reject), read(&doc, View::Accept));
    let result = run(&rejected, &accepted);
    assert_eq!(
        rows(&result),
        [
            row("body:p2:p2:text", Kind::Text, Status::Changed, Some("p2"), Some("p2")),
            row("body:p3:p3:text", Kind::Text, Status::Changed, Some("p3"), Some("p3")),
            row("body:p4:-:paragraph", Kind::Paragraph, Status::OnlyBase, Some("p4"), None),
        ]
    );
    let texts = |c: &Change| (c.base.as_ref().unwrap().text.clone(), c.other.as_ref().unwrap().text.clone());
    assert_eq!(
        texts(&result.changes[0]),
        (
            "The bindery repairs the bindings. Cleaning is included.".to_owned(),
            "The bindery repairs the damaged bindings.".to_owned()
        )
    );
    assert_eq!(
        texts(&result.changes[1]),
        ("Fees are due within thirty days".to_owned(), "Fees are due within thirty days of each invoice.".to_owned())
    );
    // Each view against itself shows nothing.
    assert!(run(&rejected, &rejected).changes.is_empty());
    assert!(run(&accepted, &accepted).changes.is_empty());
}

#[test]
fn a_tracked_row_insertion_is_a_row_only_the_accepted_view_has() {
    let by = r#"w:id="1" w:author="Reviewer" w:date="2026-01-05T09:00:00Z""#;
    let cells =
        |texts: &[&str]| -> String { texts.iter().map(|t| ["<w:tc>", &paragraph(t), "</w:tc>"].concat()).collect() };
    let xml = format!(
        r#"{}<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}</w:tr><w:tr><w:trPr><w:ins {by}/></w:trPr>{}</w:tr><w:tr>{}</w:tr></w:tbl>"#,
        paragraph(CLAUSES[0]),
        cells(&["Item", "Fee"]),
        cells(&["Sewing", "90"]),
        cells(&["Cleaning", "40"]),
    );
    let doc = with_headings(&xml);
    let result = run(&read(&doc, View::Reject), &read(&doc, View::Accept));
    assert_eq!(rows(&result), [row("body:t1:t1:r-2", Kind::Table, Status::OnlyOther, None, Some("t1r2"))]);
}

// Numbering.

fn agreement(blocks: &[String]) -> Document {
    read(&numbered_document(&blocks.concat()), View::Accept)
}

/// Paragraphs of list 1's second level, under an article.
fn clauses(texts: &[&str]) -> Vec<String> {
    let mut out = vec![styled("Heading2", "Terms of the service")];
    out.extend(texts.iter().map(|t| numbered(1, 1, t)));
    out
}

fn label(p: Option<&Place>) -> Option<&str> {
    p.unwrap().label.as_deref()
}

fn numbering(c: &Change) -> (Option<&str>, Option<&str>) {
    (c.base.as_ref().unwrap().numbering.as_deref(), c.other.as_ref().unwrap().numbering.as_deref())
}

#[test]
fn an_inserted_clause_is_one_change_and_renumbers_the_rest_without_listing_them() {
    let base = agreement(&clauses(&[CLAUSES[0], CLAUSES[1], CLAUSES[2], CLAUSES[3]]));
    let other = agreement(&clauses(&[
        CLAUSES[0],
        "Lost volumes are replaced by the courier.",
        CLAUSES[1],
        CLAUSES[2],
        CLAUSES[3],
    ]));
    let result = run(&base, &other);
    assert_eq!(rows(&result), [row("body:-:p3:paragraph", Kind::Paragraph, Status::OnlyOther, None, Some("p3"))]);
    assert_eq!(label(result.changes[0].other.as_ref()), Some("1.2"));
    assert_eq!(result.changes[0].heading, ["제1조 Terms of the service"]);
    assert_eq!((result.summary.computed, result.summary.blocks.same), (3, 5));
    // So is an inserted article, under which every label changes.
    let article = [styled("Heading2", "Definitions and notices"), numbered(1, 1, "A volume is a bound book.")];
    let other = agreement(&[article.as_slice(), &clauses(&[CLAUSES[0], CLAUSES[1], CLAUSES[2], CLAUSES[3]])].concat());
    let result = run(&base, &other);
    assert_eq!(result.changes.len(), 2);
    assert!(result.changes.iter().all(|c| c.status == Status::OnlyOther));
    assert_eq!(result.summary.computed, 5);
}

#[test]
fn a_changed_text_is_listed_with_both_labels() {
    let base = agreement(&clauses(&[CLAUSES[0], CLAUSES[1]]));
    let edited = CLAUSES[1].replacen(' ', " never ", 1);
    let other = agreement(&clauses(&[CLAUSES[0], "Lost volumes are replaced by the courier.", &edited]));
    let result = run(&base, &other);
    let text = result.changes.iter().find(|c| c.kind == Kind::Text).unwrap();
    assert_eq!((label(text.base.as_ref()), label(text.other.as_ref())), (Some("1.2"), Some("1.3")));
    assert_eq!((result.changes.len(), result.summary.computed), (2, 1));
}

#[test]
fn a_level_a_format_and_numbering_itself_are_listed_when_they_change() {
    let base = agreement(&clauses(&[CLAUSES[0], CLAUSES[1], CLAUSES[2]]));
    let with_second = |p: String| {
        let mut blocks = clauses(&[CLAUSES[0], CLAUSES[1], CLAUSES[2]]);
        blocks[2] = p;
        run(&base, &agreement(&blocks))
    };
    let clause = r#"1.2 (level 2, "%1.%2" decimal, decimal)"#;
    for (changed, expected, computed) in [
        (numbered(1, 2, CLAUSES[1]), Some(r#"(a) (level 3, "(%3)" lowerLetter)"#), 1),
        (numbered(3, 0, CLAUSES[1]), Some(r#"가. (level 1, "%1." ganada, starts the list at 1)"#), 1),
        (paragraph(CLAUSES[1]), None, 1),
        // The text changed too: both are listed.
        (paragraph(&CLAUSES[1].replacen(' ', " never ", 1)), None, 1),
    ] {
        let result = with_second(changed);
        let listed: Vec<&Change> = result.changes.iter().filter(|c| c.kind == Kind::Numbering).collect();
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].id.as_str(), listed[0].status), ("body:p3:p3:numbering", Status::Changed));
        assert_eq!(numbering(listed[0]), (Some(clause), expected));
        // The clause after it only counts differently.
        assert_eq!(result.summary.computed, computed);
        assert_eq!(result.summary.blocks.changed, 1);
    }
    // A list's definition changed: the paragraphs' own XML did not.
    let body = clauses(&[CLAUSES[0], CLAUSES[1]]).concat();
    let lists = clause_lists();
    let redefined = numbered_document(&body).numbering(&lists.replace("%1.%2", "%1-%2"));
    let result = run(&agreement(&clauses(&[CLAUSES[0], CLAUSES[1]])), &read(&redefined, View::Accept));
    let ids: Vec<&str> = result.changes.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["body:p2:p2:numbering", "body:p3:p3:numbering"]);
    assert_eq!(result.summary.computed, 0);
}

#[test]
fn a_restart_is_listed_unless_the_paragraph_the_list_began_with_went_away() {
    let articles = |second: &[(u32, &str)]| -> Document {
        let first = [(1, CLAUSES[0]), (1, CLAUSES[1])];
        agreement(&first.iter().chain(second).map(|(num, t)| numbered(*num, 0, t)).collect::<Vec<_>>())
    };
    let (two, three) = (CLAUSES[2], CLAUSES[3]);
    let going_on = articles(&[(1, two), (1, three)]);
    let restarted = articles(&[(2, two), (2, three)]);
    let result = run(&going_on, &restarted);
    assert_eq!(rows(&result), [row("body:p3:p3:numbering", Kind::Numbering, Status::Changed, Some("p3"), Some("p3"))]);
    assert_eq!(
        numbering(&result.changes[0]),
        (
            Some(r#"제3조 (level 1, "제%1조" decimal)"#),
            Some(r#"제1조 (level 1, "제%1조" decimal, starts the list at 1)"#)
        )
    );
    assert_eq!(result.summary.computed, 1);
    // Word's own restart makes a new list of the same format.
    let apart = articles(&[(4, two), (4, three)]);
    let result = run(&going_on, &apart);
    assert_eq!(rows(&result), [row("body:p3:p3:numbering", Kind::Numbering, Status::Changed, Some("p3"), Some("p3"))]);
    assert!(run(&restarted, &apart).changes.is_empty());
    // With a list's first paragraph deleted, it begins with the next one,
    // which nobody edited.
    for (num, full) in [(2, &restarted), (4, &apart)] {
        let result = run(full, &articles(&[(num, three)]));
        assert_eq!(rows(&result), [row("body:p3:-:paragraph", Kind::Paragraph, Status::OnlyBase, Some("p3"), None)]);
        assert_eq!(result.summary.computed, 1);
    }
}

/// What a comparison lists: each change's kind and label on both sides.
fn listed(result: &Comparison) -> Vec<(Kind, String, String)> {
    let shown = |p: &Option<Place>| p.as_ref().and_then(|p| p.label.clone()).unwrap_or_default();
    result.changes.iter().map(|c| (c.kind, shown(&c.base), shown(&c.other))).collect()
}

/// Paragraphs `(w:num, letter)` at the first level, each letter a text of
/// its own; a blank letter is a blank paragraph.
fn listing(all: &[(u32, &str)]) -> Document {
    let text = |letter: &str| {
        if letter.is_empty() { String::new() } else { ["one", "two", "six"].map(|w| format!("{letter}{w}")).join(" ") }
    };
    agreement(&all.iter().map(|(num, letter)| numbered(*num, 0, &text(letter))).collect::<Vec<_>>())
}

/// The changes between two listings, checked both ways round.
fn between(base: &[(u32, &str)], other: &[(u32, &str)]) -> (Vec<(Kind, String, String)>, usize) {
    let (a, b) = (listing(base), listing(other));
    let (result, back) = (run(&a, &b), run(&b, &a));
    let mut mirrored: Vec<_> = listed(&back).into_iter().map(|(kind, x, y)| (kind, y, x)).collect();
    let mut forward = listed(&result);
    mirrored.sort_by_key(|c| format!("{c:?}"));
    forward.sort_by_key(|c| format!("{c:?}"));
    assert_eq!(forward, mirrored);
    assert_eq!(result.summary.computed, back.summary.computed);
    (listed(&result), result.summary.computed)
}

fn change(kind: Kind, base: &str, other: &str) -> (Kind, String, String) {
    (kind, base.to_owned(), other.to_owned())
}

#[test]
fn a_restart_is_listed_though_the_paragraph_the_list_began_with_changed() {
    // w:num 2 restarts the list w:num 1 counts in.
    let restarted = [(1, "a"), (1, "b"), (2, "c"), (2, "d")];
    let (changes, computed) = between(&restarted, &[(1, "x"), (1, "a"), (1, "b"), (1, "c"), (1, "d")]);
    assert_eq!(changes, [change(Kind::Paragraph, "", "제1조"), change(Kind::Numbering, "제1조", "제4조")]);
    assert_eq!(computed, 3);
    let (changes, computed) = between(&[(1, "a"), (1, "b"), (1, "c"), (1, "d")], &[(1, "b"), (2, "c"), (2, "d")]);
    assert_eq!(changes, [change(Kind::Paragraph, "제1조", ""), change(Kind::Numbering, "제3조", "제1조")]);
    assert_eq!(computed, 2);
    // The list begins with a blank paragraph, which is not compared.
    let (changes, computed) = between(&[(1, ""), (1, "c"), (1, "d")], &[(1, ""), (2, "c"), (2, "d")]);
    assert_eq!(changes, [change(Kind::Numbering, "제2조", "제1조")]);
    assert_eq!(computed, 1);
    // The blank paragraph itself restarts the list: the next one shows it.
    let (changes, _) = between(&[(1, "a"), (1, ""), (1, "c"), (1, "d")], &[(1, "a"), (2, ""), (1, "c"), (1, "d")]);
    assert_eq!(changes, [change(Kind::Numbering, "제3조", "제2조")]);
    // A restart used up by a paragraph put in before it is no edit.
    let (changes, _) = between(&[(1, "a"), (2, "b")], &[(2, "x"), (1, "a"), (2, "b")]);
    assert_eq!(changes, [change(Kind::Paragraph, "", "제1조")]);
}

#[test]
fn a_paragraph_put_in_another_list_is_listed_and_the_rest_are_computed() {
    // Two lists of one format.
    let base = [(1, "a"), (1, "b"), (4, "c"), (4, "d"), (4, "e")];
    let (changes, computed) = between(&base, &[(1, "a"), (1, "b"), (4, "c"), (1, "d"), (4, "e")]);
    assert_eq!(changes, [change(Kind::Numbering, "제2조", "제3조")]);
    assert_eq!(computed, 1);
    // The second list joined to the first: at its first paragraph.
    let (changes, computed) = between(&base, &[(1, "a"), (1, "b"), (1, "c"), (1, "d"), (1, "e")]);
    assert_eq!(changes, [change(Kind::Numbering, "제1조", "제3조")]);
    assert_eq!(computed, 2);
    // The first paragraph of the first list taken into the second, where it
    // is the first again: the next one shows it.
    let (changes, computed) = between(&base, &[(4, "a"), (1, "b"), (4, "c"), (4, "d"), (4, "e")]);
    assert_eq!(changes, [change(Kind::Numbering, "제2조", "제1조")]);
    assert_eq!(computed, 3);
}

#[test]
fn an_edit_that_changed_no_label_is_not_put_on_a_later_run_of_the_list() {
    // w:num 6 restarts the articles at 2, where they stand anyway; w:num 2
    // then restarts them at 1 in both files.
    let lists = clause_lists()
        + r#"<w:num w:numId="6"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="2"/></w:lvlOverride></w:num>"#;
    let doc = |all: &[(u32, usize)]| {
        let body: String = all.iter().map(|&(num, k)| numbered(num, 0, CLAUSES[k])).collect();
        read(&numbered_document(&body).numbering(&lists), View::Accept)
    };
    let base = doc(&[(1, 0), (6, 1), (2, 2), (2, 4)]);
    for (second, restarted) in [(1, "the restart of B"), (4, "B put in another list")] {
        // In the second case B begins that list at 1, and its label shows.
        let shown = usize::from(second == 4);
        let other = doc(&[(1, 0), (second, 1), (2, 2), (2, 3), (2, 4)]);
        for result in [run(&base, &other), run(&other, &base)] {
            let kinds = |kind| result.changes.iter().filter(|c| c.kind == kind).count();
            assert_eq!((kinds(Kind::Paragraph), kinds(Kind::Numbering)), (1, shown), "{restarted}");
            assert_eq!(result.summary.computed, 1);
        }
    }
    // Where no label differs, nothing is listed.
    assert!(run(&base, &doc(&[(1, 0), (1, 1), (2, 2), (2, 4)])).changes.is_empty());
    // In the same run, the next label to differ shows the restart.
    let result = run(&doc(&[(1, 0), (6, 1), (1, 2)]), &doc(&[(1, 0), (1, 1), (1, 3), (1, 2)]));
    let expected = [change(Kind::Paragraph, "", "제3조"), change(Kind::Numbering, "제3조", "제4조")];
    assert_eq!(listed(&result), expected);
}

#[test]
fn a_changed_counting_rule_is_listed_where_it_first_shows() {
    let blocks: String = [
        numbered(1, 0, "Loans of volumes"),
        numbered(1, 1, CLAUSES[0]),
        numbered(1, 1, CLAUSES[1]),
        numbered(1, 0, "Fees and taxes"),
        numbered(1, 1, CLAUSES[2]),
        numbered(1, 1, CLAUSES[3]),
    ]
    .concat();
    let with = |from: &str, to: &str| {
        let lists = clause_lists();
        assert!(lists.contains(from));
        read(&numbered_document(&blocks).numbering(&lists.replace(from, to)), View::Accept)
    };
    let base = with("", "");
    let level = list_level(1, "decimal", "%1.%2");
    let start = r#"<w:start w:val="1"/>"#;
    assert!(level.contains(start));
    let compared = |other: &Document| {
        let (result, back) = (run(&base, other), run(other, &base));
        assert_eq!(result.changes.len(), back.changes.len());
        assert_eq!(result.summary.computed, back.summary.computed);
        result
    };

    // Clauses go on counting through the articles.
    let other = with(&level, &level.replace(start, &format!(r#"{start}<w:lvlRestart w:val="0"/>"#)));
    let result = compared(&other);
    assert_eq!(listed(&result), [change(Kind::Numbering, "2.1", "2.3")]);
    assert_eq!(result.summary.computed, 1);
    assert!(result.changes[0].other.as_ref().unwrap().numbering.as_ref().unwrap().contains("never restarts"));

    // Clauses start at 5, in each article.
    let result = compared(&with(&level, &level.replace(start, r#"<w:start w:val="5"/>"#)));
    assert_eq!(listed(&result), [change(Kind::Numbering, "1.1", "1.5")]);
    assert_eq!(result.summary.computed, 3);

    // Articles start at 3, which the clauses only show.
    let article = list_level(0, "decimal", "제%1조");
    let result = compared(&with(&article, &article.replace(start, r#"<w:start w:val="3"/>"#)));
    assert_eq!(listed(&result), [change(Kind::Numbering, "제1조", "제3조")]);
    assert_eq!(result.summary.computed, 5);
}

#[test]
fn a_numbered_paragraph_made_a_line_of_another_is_listed() {
    let line = |p: &str| p.replace("BREAK", "</w:t><w:br/><w:t>");
    let apart = [numbered(1, 0, "First item"), numbered(1, 0, "Second item")].concat();
    let joined = line(&numbered(1, 0, "First itemBREAKSecond item"));
    let cell = |inside: &str| {
        agreement(&[format!(
            r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc>{inside}</w:tc></w:tr></w:tbl>"#
        )])
    };
    let boxed = |inside: &str| {
        let anchor = text_box_run("BOX").replace(&paragraph("BOX"), inside);
        agreement(&[paragraph(CLAUSES[0]).replace("</w:p>", &format!("{anchor}</w:p>"))])
    };
    for (base, other, id) in [
        (cell(&apart), cell(&joined), "body:t1:t1:r1-1c1-1:numbering"),
        (boxed(&apart), boxed(&joined), "body:p1:p1:x1-1:numbering"),
    ] {
        for result in [run(&base, &other), run(&other, &base)] {
            let ids: Vec<&str> = result.changes.iter().map(|c| c.id.as_str()).collect();
            assert_eq!(ids, [id]);
            assert_eq!(result.summary.computed, 0);
        }
    }
    // Two lines neither of which is numbered are a difference of no text.
    let plain = [paragraph("First item"), paragraph("Second item")].concat();
    assert!(run(&cell(&plain), &cell(&line(&paragraph("First itemBREAKSecond item")))).changes.is_empty());
}

/// A table of one cell holding `inside`.
fn one_cell(inside: &str) -> String {
    format!(r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc>{inside}</w:tc></w:tr></w:tbl>"#)
}

/// A paragraph anchoring a text box holding `inside`.
fn anchoring(inside: &str) -> String {
    let anchor = text_box_run("BOX").replace(&paragraph("BOX"), inside);
    paragraph(CLAUSES[0]).replace("</w:p>", &format!("{anchor}</w:p>"))
}

#[test]
fn a_cell_or_text_box_lists_a_format_and_counts_a_number_beside_it() {
    let (one, two, three) = ("First item", "Second item", "Third item");
    let base = [numbered(1, 0, one), numbered(1, 0, two), numbered(1, 0, three)].concat();
    for (other, text, computed) in [
        // The second in another format, so the third has another number.
        ([numbered(1, 0, one), numbered(3, 0, two), numbered(1, 0, three)].concat(), 0, 1),
        // One put in before it, so the lists are of different lengths.
        ([numbered(1, 0, one), paragraph("Plain"), numbered(3, 0, two), numbered(1, 0, three)].concat(), 1, 1),
        ([numbered(1, 0, one), paragraph("Plain"), numbered(1, 0, two), numbered(3, 0, three)].concat(), 1, 0),
    ] {
        for wrap in [one_cell, anchoring] {
            let (a, b) = (agreement(&[wrap(&base)]), agreement(&[wrap(&other)]));
            for result in [run(&a, &b), run(&b, &a)] {
                let numberings = result.changes.iter().filter(|c| c.kind == Kind::Numbering).count();
                assert_eq!((result.changes.len(), numberings), (text + 1, 1), "{:#?}", result.changes);
                assert_eq!(result.summary.computed, computed);
            }
        }
    }
    // One put in alone changes no other's numbering, but the numbers.
    let more = [numbered(1, 0, one), numbered(1, 0, "New item"), numbered(1, 0, two), numbered(1, 0, three)].concat();
    for wrap in [one_cell, anchoring] {
        let result = run(&agreement(&[wrap(&base)]), &agreement(&[wrap(&more)]));
        assert!(result.changes.iter().all(|c| c.kind != Kind::Numbering));
        assert_eq!((result.changes.len(), result.summary.computed), (1, 1));
    }
}

#[test]
fn labels_without_text_are_compared_in_headers_and_text_boxes() {
    let blank = |num: u32| numbered(num, 0, "");
    // In a text box.
    let (a, b) = (agreement(&[anchoring(&blank(1))]), agreement(&[anchoring(&blank(3))]));
    let result = run(&a, &b);
    assert_eq!(listed(&result), [change(Kind::Numbering, "", "")]);
    assert_eq!(
        numbering(&result.changes[0]),
        (
            Some(r#"제1조 (level 1, "제%1조" decimal, starts the list at 1)"#),
            Some(r#"가. (level 1, "%1." ganada, starts the list at 1)"#)
        )
    );
    // In a header, which shows nothing without the label.
    let header =
        |inside: &str| read(&numbered_document(&paragraph(CLAUSES[0])).header(Slot::Default, inside), View::Accept);
    let (none, first, other) = (header(&paragraph("")), header(&blank(1)), header(&blank(3)));
    let ids = |r: &Comparison| r.changes.iter().map(|c| (c.id.clone(), c.status)).collect::<Vec<_>>();
    let id = "header:s1.default:s1.default:numbering".to_owned();
    assert_eq!(ids(&run(&first, &other)), [(id, Status::Changed)]);
    let result = run(&none, &first);
    assert_eq!(ids(&result), [("header:-:s1.default:header".to_owned(), Status::OnlyOther)]);
    assert!(result.changes[0].other.as_ref().unwrap().numbering.as_ref().unwrap().starts_with("제1조 "));
    assert!(run(&first, &first).changes.is_empty());
}

#[test]
fn a_paragraph_of_computed_text_alone_has_its_numbering_compared() {
    // Such a paragraph pairs by position (by content it has nothing to pair
    // on). Here, it is the rest of a cross-reference begun in the one before.
    let by_position = |a: &Document, b: &Document| {
        compare(a, b, &CompareOptions { align: AlignMode::Position, ..Default::default() })
    };
    let doc = |before: String, num: u32, result: &str| {
        let field = field_runs(r"REF _Ref1 \h", "SPLIT");
        let (begin, end) = field.split_once("SPLIT").unwrap();
        let first = paragraph(CLAUSES[0]).replace("</w:p>", &format!("{begin}one</w:t></w:r></w:p>"));
        let (open, close) = (r#"<w:r><w:t xml:space="preserve">"#, "</w:p>");
        let second = numbered(num, 0, "").replace(close, &format!("{open}{result}{end}{close}"));
        agreement(&[before, first, second])
    };
    let base = doc(numbered(1, 0, CLAUSES[1]), 1, "two");
    let Block::Paragraph(last) = base.body.last().unwrap() else { panic!("a paragraph") };
    assert!(last.is_computed_only() && last.label() == "제2조", "{last:?}");
    let result = by_position(&base, &doc(numbered(1, 0, CLAUSES[1]), 3, "two"));
    assert_eq!(listed(&result), [change(Kind::Numbering, "제2조", "가.")]);
    assert_eq!((result.summary.computed, result.summary.blocks.changed), (0, 1));
    // Another number and another result count once.
    let result = by_position(&base, &doc(paragraph(CLAUSES[1]), 1, "three"));
    assert_eq!(listed(&result), [change(Kind::Numbering, "제1조", "")]);
    assert_eq!(result.summary.computed, 1);
}

#[test]
fn numbering_in_cells_notes_and_text_boxes_is_compared() {
    let cell = |p: &str| format!("<w:tc>{p}</w:tc>");
    let grid = |rows: &[(u32, &str, &str)]| -> String {
        let rows: String = rows
            .iter()
            .map(|(num, number, text)| {
                ["<w:tr>", &cell(&numbered(*num, 0, number)), &cell(&paragraph(text)), "</w:tr>"].concat()
            })
            .collect();
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl>"#
        )
    };
    // A first column of numbers alone, its cells empty.
    let base = agreement(&[grid(&[(3, "", CLAUSES[0]), (3, "", CLAUSES[1]), (3, "", CLAUSES[2])])]);
    let other = agreement(&[grid(&[(3, "", CLAUSES[0]), (3, "", CLAUSES[2])])]);
    let result = run(&base, &other);
    assert_eq!(rows(&result), [row("body:t1:t1:r2-", Kind::Table, Status::OnlyBase, Some("t1r2"), None)]);
    assert_eq!(result.summary.computed, 1);
    // The list goes on below the table, which loses the row it began with.
    let below = [numbered(3, 0, CLAUSES[3]), numbered(3, 0, CLAUSES[4])].concat();
    let result = run(
        &agreement(&[grid(&[(3, "", CLAUSES[0]), (3, "", CLAUSES[1])]), below.clone()]),
        &agreement(&[grid(&[(3, "", CLAUSES[1])]), below]),
    );
    assert_eq!(rows(&result), [row("body:t1:t1:r1-", Kind::Table, Status::OnlyBase, Some("t1r1"), None)]);
    assert_eq!(result.summary.computed, 3);
    let other = agreement(&[grid(&[(3, "", CLAUSES[0]), (1, "", CLAUSES[1]), (3, "", CLAUSES[2])])]);
    let result = run(&base, &other);
    assert_eq!(
        rows(&result),
        [row("body:t1:t1:r2-2c1-1:numbering", Kind::Numbering, Status::Changed, Some("t1r2c1"), Some("t1r2c1"))]
    );
    assert_eq!(
        (label(result.changes[0].base.as_ref()), label(result.changes[0].other.as_ref())),
        (Some("나."), Some("제1조"))
    );
    assert_eq!(result.summary.computed, 1);

    // A note's and a text box's paragraph, numbered on one side. Their
    // places carry the label of the paragraph they hang off.
    let holding = |note: &str, boxed: &str| {
        let anchor = text_box_run("BOX").replace(&paragraph("BOX"), boxed);
        let reference = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
        let body = numbered(1, 0, CLAUSES[0]).replace("</w:p>", &format!("{reference}{anchor}</w:p>"));
        let notes = docdif_fixtures::notes_xml("footnote", &[("1", "NOTE")]).replace(&paragraph("NOTE"), note);
        read(&numbered_document(&body).footnotes(&notes), View::Accept)
    };
    let (note, boxed) = ("Tax is charged apart.", "Use the north gate.");
    let base = holding(&paragraph(note), &paragraph(boxed));
    let result = run(&base, &holding(&numbered(1, 1, note), &numbered(3, 0, boxed)));
    let seen: Vec<_> = result.changes.iter().map(|c| (c.id.as_str(), numbering(c), label(c.other.as_ref()))).collect();
    assert_eq!(
        seen,
        [
            (
                "body:p1:p1:x1-1:numbering",
                (None, Some(r#"가. (level 1, "%1." ganada, starts the list at 1)"#)),
                Some("제1조")
            ),
            (
                "note:f1:f1:numbering",
                (None, Some(r#"1.1 (level 2, "%1.%2" decimal, decimal, starts the list at 1)"#)),
                Some("제1조")
            ),
        ]
    );
}

// Properties.

const WORDS: [&str; 12] =
    ["library", "bindery", "volume", "spine", "repair", "notice", "fee", "days", "shelf", "paste", "thread", "crate"];

#[derive(Debug, Clone)]
enum Gen {
    Paragraph(Vec<usize>),
    Heading(Vec<usize>),
    Table(Vec<Vec<Vec<usize>>>),
    /// A paragraph with a footnote holding the second words.
    Noted(Vec<usize>, Vec<usize>),
    /// A paragraph with a picture, one of `COLOURS`.
    Pictured(Vec<usize>, usize),
    /// A paragraph with a text box holding the second words.
    Boxed(Vec<usize>, Vec<usize>),
    /// A paragraph with a cross-reference whose cached result is the number.
    Fielded(Vec<usize>, usize),
    /// A paragraph in a list, by its place among `PLACES`.
    Numbered(Vec<usize>, usize),
    /// A blank one, which counts but is not compared.
    Blank(usize),
}

const COLOURS: [[u8; 3]; 3] = [[200, 40, 40], [40, 200, 40], [40, 40, 200]];

/// Lists of `gen_lists` and levels in them.
const PLACES: [(u32, u8); 9] = [(1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (3, 0), (4, 0), (5, 0), (5, 1)];

/// `clause_lists`, and one that restarts the first list's articles at 5 and
/// its clauses at 3.
fn gen_lists() -> String {
    let start = |level: u8, at: u32| {
        format!(r#"<w:lvlOverride w:ilvl="{level}"><w:startOverride w:val="{at}"/></w:lvlOverride>"#)
    };
    let num = format!(r#"<w:num w:numId="5"><w:abstractNumId w:val="0"/>{}{}</w:num>"#, start(0, 5), start(1, 3));
    clause_lists() + &num
}

fn gen_numbered(place: usize, text: &str) -> String {
    let (num, level) = PLACES[place % PLACES.len()];
    numbered(num, level, text)
}

fn words(ws: &[usize]) -> String {
    ws.iter().map(|&w| WORDS[w % WORDS.len()]).collect::<Vec<_>>().join(" ")
}

/// The body XML and the footnotes it references, numbered in order.
fn xml(blocks: &[Gen]) -> (String, Vec<String>) {
    let mut notes = Vec::new();
    let body = blocks
        .iter()
        .map(|b| match b {
            Gen::Paragraph(ws) => paragraph(&words(ws)),
            Gen::Noted(ws, note) => {
                notes.push(words(note));
                format!(
                    r#"<w:p>{}<w:r><w:footnoteReference w:id="{}"/></w:r></w:p>"#,
                    text_run(&words(ws)),
                    notes.len()
                )
            }
            Gen::Pictured(ws, colour) => {
                format!(
                    "<w:p>{}{}</w:p>",
                    text_run(&words(ws)),
                    picture_run(&format!("rIdImg{}", colour % COLOURS.len()))
                )
            }
            Gen::Boxed(ws, inner) => format!("<w:p>{}{}</w:p>", text_run(&words(ws)), text_box_run(&words(inner))),
            Gen::Fielded(ws, n) => {
                format!("<w:p>{}{}</w:p>", text_run(&words(ws)), field_runs(r"REF _Ref1 \h", &n.to_string()))
            }
            Gen::Numbered(ws, place) => gen_numbered(*place, &words(ws)),
            Gen::Blank(place) => gen_numbered(*place, ""),
            Gen::Heading(ws) => styled("Heading2", &format!("{} {}", ws.len(), words(ws))),
            Gen::Table(rows) => {
                let texts: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| words(c)).collect()).collect();
                let refs: Vec<Vec<&str>> = texts.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
                let slices: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
                table(&slices)
            }
        })
        .collect();
    (body, notes)
}

fn gen_words() -> impl Strategy<Value = Vec<usize>> {
    prop::collection::vec(0..WORDS.len(), 1..7)
}

fn gen_block() -> impl Strategy<Value = Gen> {
    prop_oneof![
        6 => gen_words().prop_map(Gen::Paragraph),
        2 => gen_words().prop_map(Gen::Heading),
        1 => (1..4usize, 1..5usize).prop_flat_map(|(cols, rows)| {
            prop::collection::vec(prop::collection::vec(gen_words(), cols), rows).prop_map(Gen::Table)
        }),
        1 => (gen_words(), gen_words()).prop_map(|(a, b)| Gen::Noted(a, b)),
        1 => (gen_words(), 0..COLOURS.len()).prop_map(|(a, c)| Gen::Pictured(a, c)),
        1 => (gen_words(), gen_words()).prop_map(|(a, b)| Gen::Boxed(a, b)),
        1 => (gen_words(), 0..4usize).prop_map(|(a, n)| Gen::Fielded(a, n)),
        4 => (gen_words(), 0..PLACES.len()).prop_map(|(a, n)| Gen::Numbered(a, n)),
        2 => (0..PLACES.len()).prop_map(Gen::Blank),
    ]
}

/// An edit to a generated document: delete, insert, change a word, or move
/// a block, at positions taken modulo the length.
#[derive(Debug, Clone)]
enum Edit {
    Delete(usize),
    Insert(usize, Gen),
    Word(usize, usize, usize),
    Move(usize, usize),
    /// Swaps two columns of a table.
    Columns(usize, usize, usize),
    /// Changes what hangs off a paragraph: a note's or text box's word,
    /// a picture's colour, a field's cached result, or a paragraph's place
    /// in a list.
    Object(usize, usize),
}

fn gen_edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        any::<usize>().prop_map(Edit::Delete),
        (any::<usize>(), gen_block()).prop_map(|(at, b)| Edit::Insert(at, b)),
        (any::<usize>(), any::<usize>(), 0..WORDS.len()).prop_map(|(at, k, w)| Edit::Word(at, k, w)),
        (any::<usize>(), any::<usize>()).prop_map(|(from, to)| Edit::Move(from, to)),
        (any::<usize>(), any::<usize>(), any::<usize>()).prop_map(|(at, x, y)| Edit::Columns(at, x, y)),
        (any::<usize>(), 0..WORDS.len()).prop_map(|(at, w)| Edit::Object(at, w)),
    ]
}

fn apply(blocks: &[Gen], edits: &[Edit]) -> Vec<Gen> {
    let mut out = blocks.to_vec();
    for edit in edits {
        let n = out.len();
        match edit {
            Edit::Delete(at) if n > 0 => {
                out.remove(at % n);
            }
            Edit::Insert(at, b) => out.insert(at % (n + 1), b.clone()),
            Edit::Word(at, k, w) if n > 0 => match &mut out[at % n] {
                Gen::Paragraph(ws)
                | Gen::Heading(ws)
                | Gen::Noted(ws, _)
                | Gen::Pictured(ws, _)
                | Gen::Boxed(ws, _)
                | Gen::Fielded(ws, _)
                | Gen::Numbered(ws, _) => {
                    let len = ws.len();
                    ws[k % len] = *w;
                }
                Gen::Blank(_) => {}
                Gen::Table(rows) => {
                    let cells: Vec<&mut Vec<usize>> = rows.iter_mut().flatten().collect();
                    let len = cells.len();
                    if let Some(cell) = cells.into_iter().nth(k % len) {
                        cell[0] = *w;
                    }
                }
            },
            Edit::Move(from, to) if n > 0 => {
                let b = out.remove(from % n);
                out.insert(to % n, b);
            }
            Edit::Columns(at, x, y) if n > 0 => {
                if let Gen::Table(rows) = &mut out[at % n] {
                    for row in rows {
                        let len = row.len();
                        row.swap(x % len, y % len);
                    }
                }
            }
            Edit::Object(at, w) if n > 0 => match &mut out[at % n] {
                Gen::Noted(_, inner) | Gen::Boxed(_, inner) => inner[0] = *w,
                Gen::Pictured(_, x) | Gen::Fielded(_, x) | Gen::Numbered(_, x) | Gen::Blank(x) => *x = *w,
                _ => {}
            },
            _ => {}
        }
    }
    out
}

/// What a generated document holds outside its body: its header's words
/// and whether its section is landscape.
#[derive(Debug, Clone)]
struct Outside {
    header: Vec<usize>,
    landscape: bool,
}

fn gen_outside() -> impl Strategy<Value = Outside> {
    (gen_words(), prop::bool::weighted(0.2)).prop_map(|(header, landscape)| Outside { header, landscape })
}

fn doc(blocks: &[Gen], outside: &Outside) -> Document {
    let (body, notes) = xml(blocks);
    let notes: Vec<(String, &str)> = notes.iter().enumerate().map(|(i, t)| ((i + 1).to_string(), t.as_str())).collect();
    let notes: Vec<(&str, &str)> = notes.iter().map(|(i, t)| (i.as_str(), *t)).collect();
    let page = if outside.landscape {
        r#"<w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/>"#.to_owned()
    } else {
        DEFAULT_PAGE.to_owned()
    };
    // Headings are numbered too.
    let mut d = numbered_document(&body)
        .numbering(&gen_lists())
        .section(&page)
        .footnotes(&docdif_fixtures::notes_xml("footnote", &notes))
        .header(Slot::Default, &paragraph(&words(&outside.header)));
    for (i, colour) in COLOURS.iter().enumerate() {
        d = d.image("document.xml", &format!("rIdImg{i}"), &format!("image{i}.png"), &png(*colour));
    }
    read(&d, View::Accept)
}

/// A change as the mirror test compares it: id, kind, status, the base
/// and other places, and the base and other marks.
type Seen = (String, Kind, Status, Option<Place>, Option<Place>, Option<(Vec<(u32, u32)>, Vec<(u32, u32)>)>);

fn seen(c: &Change) -> Seen {
    let marks = c.marks.as_ref().map(|m| (m.base.clone(), m.other.clone()));
    (c.id.clone(), c.kind, c.status, c.base.clone(), c.other.clone(), marks)
}

/// A change seen from the other side: places swapped, statuses turned,
/// and the id's two block references and any row or column pairs
/// swapped. The heading follows the other file, so it is left out.
fn mirrored(c: &Change) -> Seen {
    let status = match c.status {
        Status::OnlyBase => Status::OnlyOther,
        Status::OnlyOther => Status::OnlyBase,
        s => s,
    };
    let parts: Vec<&str> = c.id.split(':').collect();
    let swap = |s: &str| -> String {
        // r1-2c3-4, r1-, c-2, i1-2, x-1: each letter's two numbers change
        // places.
        let mut out = String::new();
        let mut rest = s;
        while let Some(letter) = rest.chars().next().filter(|l| ['r', 'c', 'i', 'x'].contains(l)) {
            let body = &rest[1..];
            let end = body.find(['r', 'c', 'i', 'x']).unwrap_or(body.len());
            let (pair, next) = body.split_at(end);
            let (x, y) = pair.split_once('-').expect("a row or column pair");
            write!(out, "{letter}{y}-{x}").unwrap();
            rest = next;
        }
        if rest.is_empty() { out } else { s.to_owned() }
    };
    let mut id = format!("{}:{}:{}:{}", parts[0], parts[2], parts[1], swap(parts[3]));
    // A cell's or text box's numbering.
    parts[4..].iter().for_each(|part| write!(id, ":{part}").unwrap());
    let marks = c.marks.as_ref().map(|m| (m.other.clone(), m.base.clone()));
    (id, c.kind, status, c.other.clone(), c.base.clone(), marks)
}

fn mirror_counts(s: &StatusCounts) -> StatusCounts {
    StatusCounts { only_base: s.only_other, only_other: s.only_base, ..s.clone() }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn a_document_against_itself_shows_nothing(
        blocks in prop::collection::vec(gen_block(), 0..12),
        outside in gen_outside(),
    ) {
        let d = doc(&blocks, &outside);
        let result = run(&d, &d);
        prop_assert!(result.changes.is_empty(), "{:#?}", result.changes);
        // Every block that is compared pairs with itself.
        let blank = blocks.iter().filter(|b| matches!(b, Gen::Blank(_))).count();
        prop_assert_eq!(result.summary.blocks.same, d.body.len() - blank);
        prop_assert_eq!(result.summary.computed, 0);
    }

    #[test]
    fn swapping_the_files_mirrors_the_result(
        blocks in prop::collection::vec(gen_block(), 0..12),
        edits in prop::collection::vec(gen_edit(), 0..5),
        outside in (gen_outside(), gen_outside()),
    ) {
        let (a, b) = (doc(&blocks, &outside.0), doc(&apply(&blocks, &edits), &outside.1));
        let (ab, ba) = (run(&a, &b), run(&b, &a));
        prop_assert_eq!(&ba.summary.blocks, &mirror_counts(&ab.summary.blocks));
        prop_assert_eq!(ba.summary.computed, ab.summary.computed);
        prop_assert_eq!(&ba.summary.changes, &ab.summary.changes);
        let mut forward: Vec<_> = ab.changes.iter().map(mirrored).collect();
        let mut backward: Vec<Seen> = ba.changes.iter().map(seen).collect();
        let key = |x: &Seen| x.0.clone();
        forward.sort_by_key(key);
        backward.sort_by_key(key);
        prop_assert_eq!(forward, backward);
    }
    #[test]
    fn paragraphs_added_and_removed_change_no_numbering(
        // Each with its place, and whether it is in both files, or one.
        all in prop::collection::vec((0..PLACES.len(), 0..6usize, any::<bool>()), 0..14),
    ) {
        let side = |without: usize| {
            let kept = all.iter().enumerate().filter(|(_, (_, fate, _))| *fate != without);
            let blocks = kept.filter_map(|(k, (place, fate, blank))| {
                // Blank ones are only removed: one put in for another that
                // is gone is that one, numbered otherwise.
                let text = match (blank, fate) {
                    (true, 0) => return None,
                    (true, _) => String::new(),
                    (false, _) => ["one", "two", "six"].map(|w| format!("{w}{k}")).join(" "),
                };
                Some(gen_numbered(*place, &text))
            });
            let body: String = blocks.collect();
            read(&numbered_document(&body).numbering(&gen_lists()), View::Accept)
        };
        // Fate 0 is only in the other file, 1 only in the base, else both.
        let result = run(&side(0), &side(1));
        let expected = all.iter().filter(|(_, fate, blank)| *fate < 2 && !blank).count();
        prop_assert!(result.changes.iter().all(|c| c.kind == Kind::Paragraph), "{:#?}", result.changes);
        prop_assert_eq!(result.changes.len(), expected);
    }
}
