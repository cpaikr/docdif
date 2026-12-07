//! The Word reader on synthetic documents: blocks, styles, and tracked
//! changes in both views.

use docdif::ErrorCode;
use docdif::docx::model::{Block, Document, Location, RevisionKind, View};
use docdif::docx::read_bytes;
use docdif_fixtures::{RawDocument, paragraph, styled, table};

const BY: &str = r#"w:id="1" w:author="Reviewer" w:date="2026-01-05T09:00:00Z""#;

fn read(doc: &RawDocument, view: View) -> Document {
    read_bytes(doc.to_bytes(), view).unwrap()
}

fn texts(doc: &Document) -> Vec<String> {
    doc.paragraphs().map(|p| p.text.clone()).collect()
}

#[test]
fn the_basic_fixture_reads_as_paragraphs_headings_and_a_table() {
    let doc = read(&docdif_fixtures::basic(), View::Accept);
    assert_eq!(doc.paragraphs().count(), 8);
    assert_eq!(doc.tables().count(), 1);
    let headings: Vec<(u8, &str)> = doc.paragraphs().filter_map(|p| p.outline.map(|l| (l, p.text.as_str()))).collect();
    assert_eq!(
        headings,
        [(0, "Service agreement"), (1, "Article 1 (Scope)"), (1, "Article 2 (Fees)"), (1, "제3조 (기간)")]
    );
    let table = doc.tables().next().unwrap();
    assert_eq!(table.texts(), [["Item", "Fee"], ["Rebinding", "120"], ["Cleaning", "40"]]);
    assert_eq!(doc.style_name(doc.paragraphs().nth(1).unwrap()), Some("Normal"));
    assert!(doc.revisions.is_empty());
    assert_eq!(doc.sections, 1);
}

#[test]
fn tabs_breaks_and_hyphens_become_characters() {
    let body = r#"<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>c</w:t><w:br w:type="page"/><w:noBreakHyphen/><w:t>d</w:t><w:cr/></w:r></w:p>"#;
    let doc = read(&RawDocument::new(body), View::Accept);
    assert_eq!(texts(&doc), ["a\tb\nc-d\n"]);
}

#[test]
fn hyperlinks_fields_and_content_controls_hold_text_but_field_codes_do_not() {
    let body = concat!(
        r#"<w:p><w:hyperlink r:id="rId9"><w:r><w:t>link</w:t></w:r></w:hyperlink>"#,
        r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t>7</w:t></w:r></w:fldSimple>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> REF x </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>2.1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        r#"<w:sdt><w:sdtPr><w:alias w:val="x"/></w:sdtPr><w:sdtContent><w:r><w:t>!</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:sdt><w:sdtContent><w:p><w:r><w:t>in a control</w:t></w:r></w:p></w:sdtContent></w:sdt>"#,
    );
    let doc = read(&RawDocument::new(body), View::Accept);
    assert_eq!(texts(&doc), ["link72.1!", "in a control"]);
}

#[test]
fn inserted_and_deleted_text_follow_the_view() {
    let body = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">pay </w:t></w:r><w:ins {BY}><w:r><w:t xml:space="preserve">all </w:t></w:r></w:ins><w:del {BY}><w:r><w:delText xml:space="preserve">the </w:delText></w:r></w:del><w:r><w:t>fees</w:t></w:r></w:p>"#
    );
    let doc = RawDocument::new(&body);
    assert_eq!(texts(&read(&doc, View::Accept)), ["pay all fees"]);
    assert_eq!(texts(&read(&doc, View::Reject)), ["pay the fees"]);
    let revisions = read(&doc, View::Accept).revisions;
    let kinds: Vec<(RevisionKind, &str)> = revisions.iter().map(|r| (r.kind, r.text.as_str())).collect();
    assert_eq!(kinds, [(RevisionKind::Insert, "all "), (RevisionKind::Delete, "the ")]);
    assert_eq!(revisions[0].author.as_deref(), Some("Reviewer"));
    assert_eq!(revisions[0].at, Location::Paragraph { paragraph: 1 });
}

#[test]
fn a_deleted_inserted_run_is_gone_in_both_views() {
    let body = format!(
        r"<w:p><w:r><w:t>a</w:t></w:r><w:ins {BY}><w:del {BY}><w:r><w:delText>b</w:delText></w:r></w:del></w:ins></w:p>"
    );
    let doc = RawDocument::new(&body);
    assert_eq!(texts(&read(&doc, View::Accept)), ["a"]);
    assert_eq!(texts(&read(&doc, View::Reject)), ["a"]);
}

#[test]
fn a_removed_paragraph_mark_joins_the_paragraph_to_the_next() {
    let body = format!(
        r"<w:p><w:pPr><w:rPr><w:del {BY}/></w:rPr></w:pPr><w:r><w:t>one </w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p><w:p><w:pPr><w:rPr><w:ins {BY}/></w:rPr></w:pPr><w:r><w:t>three </w:t></w:r></w:p><w:p><w:r><w:t>four</w:t></w:r></w:p>"
    );
    let doc = RawDocument::new(&body);
    assert_eq!(texts(&read(&doc, View::Accept)), ["one two", "three ", "four"]);
    assert_eq!(texts(&read(&doc, View::Reject)), ["one ", "two", "three four"]);
}

#[test]
fn a_paragraph_does_not_run_on_into_a_table() {
    let body = format!(
        r"<w:p><w:pPr><w:rPr><w:del {BY}/></w:rPr></w:pPr><w:r><w:t>before</w:t></w:r></w:p>{}",
        table(&[&["x"]])
    );
    let doc = read(&RawDocument::new(&body), View::Accept);
    assert_eq!(texts(&doc), ["before"]);
    assert!(matches!(doc.body[1], Block::Table(_)));
}

#[test]
fn moved_text_is_at_its_destination_when_accepted_and_its_source_when_rejected() {
    let body = format!(
        r"<w:p><w:moveTo {BY}><w:r><w:t>moved</w:t></w:r></w:moveTo></w:p><w:p><w:r><w:t>stay</w:t></w:r></w:p><w:p><w:moveFrom {BY}><w:r><w:t>moved</w:t></w:r></w:moveFrom></w:p>"
    );
    let doc = RawDocument::new(&body);
    assert_eq!(texts(&read(&doc, View::Accept)), ["moved", "stay", ""]);
    assert_eq!(texts(&read(&doc, View::Reject)), ["", "stay", "moved"]);
}

#[test]
fn inserted_and_deleted_rows_follow_the_view() {
    let row = |mark: &str, text: &str| format!(r"<w:tr><w:trPr>{mark}</w:trPr><w:tc>{}</w:tc></w:tr>", paragraph(text));
    let body = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{}{}{}</w:tbl>"#,
        row("", "kept"),
        row(&format!("<w:ins {BY}/>"), "new"),
        row(&format!("<w:del {BY}/>"), "old"),
    );
    let doc = RawDocument::new(&body);
    let rows = |view| read(&doc, view).tables().next().unwrap().texts();
    assert_eq!(rows(View::Accept), [["kept"], ["new"]]);
    assert_eq!(rows(View::Reject), [["kept"], ["old"]]);
    let revisions = read(&doc, View::Accept).revisions;
    assert_eq!(revisions[0].kind, RevisionKind::RowInsert);
    assert_eq!(revisions[0].at, Location::Table { table: 1, row: 2, column: None });
}

#[test]
fn spans_and_vertical_merges_are_read() {
    let body = concat!(
        r#"<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>wide</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>tall</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let doc = read(&RawDocument::new(body), View::Accept);
    let t = doc.tables().next().unwrap();
    assert_eq!(t.rows[0].cells[0].span, 2);
    assert!(!t.rows[1].cells[0].merged_up);
    assert!(t.rows[2].cells[0].merged_up);
}

#[test]
fn formatting_changes_are_counted_and_their_old_properties_ignored() {
    let body = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:pPrChange {BY}><w:pPr><w:pStyle w:val="Normal"/></w:pPr></w:pPrChange></w:pPr><w:r><w:rPr><w:b/><w:rPrChange {BY}><w:rPr/></w:rPrChange></w:rPr><w:t>Title</w:t></w:r></w:p>"#
    );
    let doc = read(&RawDocument::new(&body).styles(&basic_styles()), View::Accept);
    assert_eq!(doc.paragraphs().next().unwrap().style.as_deref(), Some("Heading1"));
    assert_eq!(doc.paragraphs().next().unwrap().outline, Some(0));
    assert_eq!(doc.revisions.iter().filter(|r| r.kind == RevisionKind::Format).count(), 2);
}

fn basic_styles() -> String {
    concat!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="Clause"><w:name w:val="Clause"/><w:basedOn w:val="Heading1"/></w:style>"#,
    )
    .to_owned()
}

#[test]
fn outline_levels_come_from_the_paragraph_or_its_style_chain() {
    let body = [
        styled("Clause", "Inherited"),
        r#"<w:p><w:pPr><w:outlineLvl w:val="2"/></w:pPr><w:r><w:t>Own</w:t></w:r></w:p>"#.to_owned(),
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:outlineLvl w:val="9"/></w:pPr><w:r><w:t>Body</w:t></w:r></w:p>"#
            .to_owned(),
        paragraph("Plain"),
    ]
    .concat();
    let doc = read(&RawDocument::new(&body).styles(&basic_styles()), View::Accept);
    let levels: Vec<Option<u8>> = doc.paragraphs().map(|p| p.outline).collect();
    // A paragraph's own body-text level (9) overrides its style's.
    assert_eq!(levels, [Some(0), Some(2), None, None]);
}

#[test]
fn objects_are_counted_and_their_text_is_not_read() {
    let body = concat!(
        r#"<w:p><w:r><w:t>see </w:t></w:r><w:r><w:drawing><wp:inline xmlns:wp="x"><a:graphic xmlns:a="y"><a:graphicData><pic:pic xmlns:pic="z"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#,
        r#"<w:r><mc:AlternateContent xmlns:mc="m"><mc:Choice Requires="wps"><w:drawing><wps:txbx xmlns:wps="w"><w:txbxContent><w:p><w:r><w:t>boxed</w:t></w:r></w:p></w:txbxContent></wps:txbx></w:drawing></mc:Choice>"#,
        r#"<mc:Fallback><w:pict><v:textbox xmlns:v="v"><w:txbxContent><w:p><w:r><w:t>boxed</w:t></w:r></w:p></w:txbxContent></v:textbox></w:pict></mc:Fallback></mc:AlternateContent></w:r>"#,
        r#"<w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#,
    );
    let doc = read(&RawDocument::new(body).footnotes(r#"<w:footnote w:id="1"><w:p/></w:footnote>"#), View::Accept);
    assert_eq!(texts(&doc), ["see "]);
    assert_eq!(doc.pictures, 1);
    assert_eq!(doc.footnotes, 1);
    let names: Vec<&str> = doc.not_compared.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, ["footnotes", "pictures", "text boxes"]);
    let warnings = doc.warnings("a.docx");
    assert_eq!(warnings[0].code, "not_compared");
    assert!(warnings[0].message.contains("text boxes (1)"), "{}", warnings[0].message);
}

#[test]
fn notes_headers_and_footers_are_counted() {
    let doc = read(&docdif_fixtures::notes(), View::Accept);
    assert_eq!((doc.footnotes, doc.endnotes), (1, 0));
    assert!(doc.not_compared.contains(&("headers and footers", 2)));
}

#[test]
fn a_tracked_document_warns_with_its_count_and_view() {
    let doc = read(&docdif_fixtures::tracked(), View::Reject);
    let w = doc.warnings("t.docx");
    assert_eq!(w[0].code, "tracked_changes");
    assert_eq!(w[0].message, "t.docx has 3 tracked changes; read with all of them rejected");
}

#[test]
fn macro_documents_are_read() {
    let doc = read(&docdif_fixtures::basic().macro_enabled(), View::Accept);
    assert!(doc.macros);
    assert_eq!(doc.paragraphs().count(), 8);
}

#[test]
fn other_formats_are_refused_with_their_codes() {
    let err = read_bytes(b"not a zip at all".to_vec(), View::Accept).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArchive);
    let mut ole = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    ole.extend([0; 64]);
    assert_eq!(read_bytes(ole, View::Accept).unwrap_err().code, ErrorCode::UnsupportedFormat);
}

#[test]
fn a_record_limit_fails_instead_of_exhausting_memory() {
    let body = paragraph("x").repeat(50);
    let limits = docdif::Limits { max_records: 20, ..docdif::Limits::default() };
    let err = docdif::docx::read_bytes_with(RawDocument::new(&body).to_bytes(), View::Accept, &limits).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArchive);
}

fn cell(tc_pr: &str, text: &str) -> String {
    format!("<w:tc><w:tcPr>{tc_pr}</w:tcPr>{}</w:tc>", paragraph(text))
}

#[test]
fn a_huge_grid_span_is_clamped_to_the_grid_or_words_maximum() {
    let huge = r#"<w:gridSpan w:val="2000000000"/>"#;
    let grid = r#"<w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>"#;
    let body = format!(
        "<w:tbl>{grid}<w:tr>{}{}</w:tr></w:tbl><w:tbl><w:tr>{}</w:tr></w:tbl>",
        cell("", "first"),
        cell(huge, "rest"),
        cell(huge, "alone"),
    );
    let doc = read(&RawDocument::new(&body), View::Accept);
    let spans: Vec<Vec<u32>> = doc.tables().map(|t| t.rows[0].cells.iter().map(|c| c.span).collect()).collect();
    assert_eq!(spans, [vec![1, 2], vec![63]]);
    // The comparison bounds a span it is handed whatever the reader did.
    let mut wide = doc.clone();
    let Block::Table(t) = &mut wide.body[0] else { panic!("a table") };
    t.rows[0].cells[1].span = u32::MAX;
    t.rows[0].before = u32::MAX;
    let c = docdif::docx::diff::compare(&doc, &wide, &docdif::docx::diff::CompareOptions::default());
    assert!(c.summary.blocks.same + c.summary.blocks.changed >= 1);
}

#[test]
fn grid_before_starts_a_rows_cells_further_along() {
    let row = |before: &str, cells: &[&str]| {
        let cells: String = cells.iter().map(|t| cell("", t)).collect();
        format!("<w:tr><w:trPr>{before}</w:trPr>{cells}</w:tr>")
    };
    let table = |fee: &str| {
        format!(
            r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{}{}</w:tbl>"#,
            row("", &["Item", "Status", "Fee"]),
            row(r#"<w:gridBefore w:val="1"/>"#, &["paid", fee]),
        )
    };
    let (base, other) =
        (read(&RawDocument::new(&table("120")), View::Accept), read(&RawDocument::new(&table("140")), View::Accept));
    assert_eq!(base.tables().next().unwrap().rows[1].before, 1);
    let c = docdif::docx::diff::compare(&base, &other, &docdif::docx::diff::CompareOptions::default());
    let cells: Vec<(Option<usize>, Option<usize>)> =
        c.changes.iter().map(|c| c.base.as_ref().map_or((None, None), |p| (p.row, p.column))).collect();
    // The fee sits under "Fee", in the third grid column.
    assert_eq!(cells, [(Some(2), Some(3))]);
}

#[test]
fn a_table_whose_rows_are_all_removed_is_gone() {
    let row = |mark: &str, text: &str| format!("<w:tr><w:trPr>{mark}</w:trPr>{}</w:tr>", cell("", text));
    let inserted = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{}{}</w:tbl>"#,
        row(&format!("<w:ins {BY}/>"), "new"),
        row(&format!("<w:ins {BY}/>"), "newer"),
    );
    let body = format!(
        "{}{inserted}{}<w:tbl><w:tr><w:tc>{inserted}<w:p/></w:tc></w:tr></w:tbl>",
        paragraph("a"),
        paragraph("b")
    );
    let doc = RawDocument::new(&body);
    let accepted = read(&doc, View::Accept);
    assert_eq!(accepted.tables().count(), 2);
    let rejected = read(&doc, View::Reject);
    let blocks: Vec<&str> =
        rejected.body.iter().map(|b| if matches!(b, Block::Table(_)) { "table" } else { "p" }).collect();
    assert_eq!(blocks, ["p", "p", "table"]);
    let outer = rejected.tables().next().unwrap();
    assert!(outer.rows[0].cells[0].blocks.iter().all(|b| matches!(b, Block::Paragraph(_))));
}

#[test]
fn a_paragraph_mark_both_inserted_and_deleted_is_gone_in_both_views() {
    let body = format!(
        r"<w:p><w:pPr><w:rPr><w:ins {BY}/><w:del {BY}/></w:rPr></w:pPr><w:r><w:t>one </w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p>"
    );
    let doc = RawDocument::new(&body);
    assert_eq!(texts(&read(&doc, View::Accept)), ["one two"]);
    assert_eq!(texts(&read(&doc, View::Reject)), ["one two"]);
}

#[test]
fn a_removed_paragraph_with_nothing_to_join_is_dropped_when_empty() {
    let gone = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:rPr><w:del {BY}/></w:rPr></w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
        )
    };
    // Before a table, and at the end of a cell.
    let cells = format!(
        "<w:tbl><w:tr><w:tc>{}{}</w:tc><w:tc>{}{}</w:tc></w:tr></w:tbl>",
        paragraph("kept"),
        gone(""),
        paragraph("kept"),
        gone("tail")
    );
    let body = format!("{}{}{cells}", gone(""), table(&[&["x"]]));
    let doc = read(&RawDocument::new(&body), View::Accept);
    assert!(matches!(doc.body[0], Block::Table(_)));
    let t = doc.tables().nth(1).unwrap();
    assert_eq!(t.texts(), [["kept", "kept\ntail"]]);
}

#[test]
fn nested_revision_containers_record_their_text_once() {
    let run = "x".repeat(1000);
    let depth = 200;
    let body = format!(
        "<w:p>{}<w:r><w:t>{run}</w:t></w:r>{}</w:p>",
        format!("<w:ins {BY}>").repeat(depth),
        "</w:ins>".repeat(depth)
    );
    let doc = read(&RawDocument::new(&body), View::Accept);
    assert_eq!(texts(&doc), std::slice::from_ref(&run));
    let recorded: Vec<(RevisionKind, usize)> = doc.revisions.iter().map(|r| (r.kind, r.text.len())).collect();
    assert_eq!(recorded, [(RevisionKind::Insert, 1000)]);

    // A container of another kind inside still records its own change,
    // after the one around it: revisions are in document order.
    let body = format!(r"<w:p><w:ins {BY}><w:del {BY}><w:r><w:delText>b</w:delText></w:r></w:del></w:ins></w:p>");
    let doc = read(&RawDocument::new(&body), View::Accept);
    let recorded: Vec<(RevisionKind, &str)> = doc.revisions.iter().map(|r| (r.kind, r.text.as_str())).collect();
    assert_eq!(recorded, [(RevisionKind::Insert, "b"), (RevisionKind::Delete, "b")]);
}

fn limited(doc: &RawDocument, max_records: usize) -> Result<Document, docdif::Error> {
    let limits = docdif::Limits { max_records, ..docdif::Limits::default() };
    docdif::docx::read_bytes_with(doc.to_bytes(), View::Accept, &limits)
}

#[test]
fn kept_styles_count_against_the_record_limit() {
    let style =
        |n: u8| format!(r#"<w:style w:type="paragraph" w:styleId="S{n}"><w:name w:val="Style {n}"/></w:style>"#);
    let styles = [style(1), style(2), style(3)].concat();
    // One paragraph and one run: two records, and three styles.
    let doc = RawDocument::new(&paragraph("x")).styles(&styles);
    assert_eq!(limited(&doc, 2).unwrap_err().code, ErrorCode::InvalidArchive);
    assert_eq!(limited(&doc, 4).unwrap_err().code, ErrorCode::InvalidArchive);
    assert!(limited(&doc, 5).is_ok());
}

#[test]
fn tables_and_rows_count_against_the_record_limit() {
    let empty_tables = RawDocument::new("<w:tbl></w:tbl><w:tbl></w:tbl>");
    assert_eq!(limited(&empty_tables, 1).unwrap_err().code, ErrorCode::InvalidArchive);
    assert_eq!(limited(&empty_tables, 2).unwrap().tables().count(), 2);
    let empty_rows = RawDocument::new("<w:tbl><w:tr></w:tr><w:tr></w:tr></w:tbl>");
    assert_eq!(limited(&empty_rows, 2).unwrap_err().code, ErrorCode::InvalidArchive);
    assert_eq!(limited(&empty_rows, 3).unwrap().tables().next().unwrap().rows.len(), 2);
}

#[test]
fn a_long_run_of_removed_marks_joins_in_one_pass() {
    // Each paragraph's mark is deleted, so accepting joins all of them.
    // Copying the text joined so far at every join would move about 10^11
    // bytes here.
    let text = "y".repeat(200);
    let gone = format!(
        r#"<w:p><w:pPr><w:rPr><w:del {BY}/></w:rPr></w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    );
    let n = 50_000;
    let body = format!("{}{}", gone.repeat(n), paragraph("end"));
    let doc = read(&RawDocument::new(&body), View::Accept);
    let joined = texts(&doc);
    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].len(), n * text.len() + 3);
    assert!(joined[0].starts_with("yyy") && joined[0].ends_with("yend"));
}

#[test]
fn revisions_are_placed_at_the_structure_they_change() {
    let change = |name: &str| format!("<w:{name} {BY}/>");
    let body = format!(
        "{}<w:ins {BY}>{}</w:ins><w:tbl><w:tblPr>{}</w:tblPr><w:tr><w:tc>{}</w:tc></w:tr><w:tr><w:trPr>{}</w:trPr><w:tc>{}</w:tc></w:tr></w:tbl>",
        paragraph("before"),
        paragraph("inserted"),
        change("tblPrChange"),
        paragraph("one"),
        change("trPrChange"),
        paragraph("two"),
    );
    let doc = RawDocument::new(&body).section(&change("sectPrChange"));
    let at: Vec<(RevisionKind, Location)> = read(&doc, View::Accept).revisions.iter().map(|r| (r.kind, r.at)).collect();
    assert_eq!(
        at,
        [
            // Around a whole paragraph: at that paragraph, not the one before.
            (RevisionKind::Insert, Location::Paragraph { paragraph: 2 }),
            (RevisionKind::Format, Location::WholeTable { table: 1 }),
            (RevisionKind::Format, Location::Table { table: 1, row: 2, column: None }),
            (RevisionKind::Format, Location::Section { section: 1 }),
        ]
    );
}

#[test]
fn tracked_changes_count_against_the_record_limit() {
    let change = format!("<w:rPrChange {BY}><w:rPr/></w:rPrChange>");
    let body = format!("<w:p><w:r><w:rPr>{}</w:rPr><w:t>x</w:t></w:r></w:p>", change.repeat(50));
    let limits = docdif::Limits { max_records: 20, ..docdif::Limits::default() };
    let err = docdif::docx::read_bytes_with(RawDocument::new(&body).to_bytes(), View::Accept, &limits).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArchive);
}

#[test]
fn block_level_alternate_content_reads_only_its_first_choice() {
    let body = format!(
        r#"<mc:AlternateContent xmlns:mc="m"><mc:Choice Requires="a">{}</mc:Choice><mc:Choice Requires="b">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        paragraph("first"),
        paragraph("second"),
        paragraph("fallback"),
    );
    let doc = read(&RawDocument::new(&body), View::Accept);
    assert_eq!(texts(&doc), ["first"]);
    let in_cell = format!("<w:tbl><w:tr><w:tc>{body}</w:tc></w:tr></w:tbl>");
    let doc = read(&RawDocument::new(&in_cell), View::Accept);
    assert_eq!(doc.tables().next().unwrap().texts(), [["first"]]);
}

#[test]
fn block_level_revision_containers_follow_the_view() {
    // Unverified in a Word-saved document (TODO.md "Verification").
    let blocks = format!(
        "{}<w:ins {BY}>{}{}</w:ins><w:del {BY}>{}</w:del>",
        paragraph("kept"),
        paragraph("added"),
        table(&[&["new cell"]]),
        paragraph("removed")
    );
    let doc = RawDocument::new(&format!("{blocks}<w:tbl><w:tr><w:tc>{blocks}</w:tc></w:tr></w:tbl>"));
    let accepted = read(&doc, View::Accept);
    assert_eq!(texts(&accepted), ["kept", "added"]);
    assert_eq!(accepted.tables().count(), 2);
    assert_eq!(accepted.tables().nth(1).unwrap().texts(), [["kept\nadded\nnew cell"]]);
    let rejected = read(&doc, View::Reject);
    assert_eq!(texts(&rejected), ["kept", "removed"]);
    assert_eq!(rejected.tables().count(), 1);
    assert_eq!(rejected.tables().next().unwrap().texts(), [["kept\nremoved"]]);
    let kinds: Vec<RevisionKind> = rejected.revisions.iter().map(|r| r.kind).take(2).collect();
    assert_eq!(kinds, [RevisionKind::Insert, RevisionKind::Delete]);
}

#[test]
fn a_style_set_to_body_text_is_not_a_heading_whatever_its_name() {
    let styles = concat!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="Plain2"><w:name w:val="heading 2"/><w:pPr><w:outlineLvl w:val="9"/></w:pPr></w:style>"#,
    );
    let doc = read(&RawDocument::new(&styled("Plain2", "Not a heading")).styles(styles), View::Accept);
    assert_eq!(doc.paragraphs().next().unwrap().outline, None);
}
