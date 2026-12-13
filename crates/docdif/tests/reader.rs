//! The Word reader on synthetic documents: blocks, styles, and tracked
//! changes in both views.

use docdif::ErrorCode;
use docdif::docx::model::{
    Block, Document, Emphasis, HeaderType, Image, Location, Look, NoteKind, NoteRef, RevisionKind, Slots, View,
    all_paragraphs,
};
use docdif::docx::read_bytes;
use docdif_fixtures::{
    HeaderType as Slot, RawDocument, field_runs, notes_xml, paragraph, picture_run, png, run, styled, table,
    text_box_run,
};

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
    assert_eq!(doc.sections.len(), 1);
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
fn pictures_and_text_boxes_hang_off_their_paragraph_and_other_objects_are_counted() {
    let chart = r#"<w:r><w:drawing><wp:inline><a:graphic><a:graphicData><c:chart xmlns:c="c" r:id="rIdC"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;
    let line = r#"<w:r><w:pict><v:line from="0,0" to="10,10"/></w:pict></w:r>"#;
    let body = format!(
        "<w:p>{}{}{}{}{chart}{line}</w:p>",
        run("see "),
        picture_run("rIdImg1"),
        text_box_run("boxed"),
        r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#,
    );
    let doc = RawDocument::new(&body).footnotes(&notes_xml("footnote", &[("1", "A note.")])).image(
        "document.xml",
        "rIdImg1",
        "image1.png",
        &png([1, 2, 3]),
    );
    let doc = read(&doc, View::Accept);
    // A text box's text is not its paragraph's.
    assert_eq!(texts(&doc), ["see "]);
    let p = doc.paragraphs().next().unwrap();
    assert_eq!(p.pictures.len(), 1);
    assert!(matches!(p.pictures[0], Image::Embedded(_)));
    // The text box is read from the choice alone, not again from the
    // fallback.
    assert_eq!(p.text_boxes.len(), 1);
    assert_eq!(all_paragraphs(&p.text_boxes[0].blocks).iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["boxed"]);
    assert_eq!(p.notes, [NoteRef { kind: NoteKind::Footnote, id: "1".to_owned() }]);
    assert_eq!((doc.body_pictures(), doc.body_text_boxes()), (1, 1));
    assert_eq!(doc.not_compared, [("charts", 1), ("shapes", 1)]);
    let warnings = doc.warnings("a.docx");
    assert_eq!(warnings[0].code, "not_compared");
    assert_eq!(warnings[0].message, "a.docx: not compared: charts (1), shapes (1)");
}

#[test]
fn a_picture_is_its_image_bytes_and_a_linked_one_its_target() {
    let body =
        format!("<w:p>{}{}{}{}</w:p>", picture_run("a"), picture_run("b"), picture_run("c"), picture_run("gone"));
    let doc = RawDocument::new(&body)
        .image("document.xml", "a", "one.png", &png([9, 9, 9]))
        .image("document.xml", "b", "one.png", &png([9, 9, 9]))
        .linked_image("document.xml", "c", "file:///pictures/map.png");
    let p = read(&doc, View::Accept).paragraphs().next().unwrap().clone();
    // Two relationships to one part are one image.
    assert_eq!(p.pictures[0], p.pictures[1]);
    assert_eq!(p.pictures[2], Image::Linked("file:///pictures/map.png".to_owned()));
    assert_eq!(p.pictures[3], Image::Missing);
    assert!(p.pictures[0].id().starts_with("fnv1a64:"));
    // A VML picture names its image with r:id.
    let vml = r#"<w:p><w:r><w:pict><v:shape><v:imagedata r:id="a"/></v:shape></w:pict></w:r></w:p>"#;
    let doc = RawDocument::new(vml).image("document.xml", "a", "one.png", &png([9, 9, 9]));
    assert_eq!(read(&doc, View::Accept).paragraphs().next().unwrap().pictures, [p.pictures[0].clone()]);
}

#[test]
fn a_text_box_with_only_a_vml_fallback_is_read_from_it() {
    let body = concat!(
        r#"<w:p><w:r><mc:AlternateContent><mc:Fallback><w:pict><v:shape><v:textbox><w:txbxContent>"#,
        r#"<w:p><w:r><w:t>old style</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p>"#,
        r#"<w:p><w:r><w:pict><v:shape><v:textbox><w:txbxContent><w:p><w:r><w:t>bare VML</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#,
    );
    let doc = read(&RawDocument::new(body), View::Accept);
    let boxed: Vec<String> = doc
        .paragraphs()
        .flat_map(|p| &p.text_boxes)
        .map(|t| all_paragraphs(&t.blocks).iter().map(|p| p.text.clone()).collect::<String>())
        .collect();
    assert_eq!(boxed, ["old style", "bare VML"]);
}

#[test]
fn tracked_changes_in_a_text_box_follow_the_view_and_are_placed_at_its_paragraph() {
    let inner = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">route </w:t></w:r><w:ins {BY}><w:r><w:t>north</w:t></w:r></w:ins></w:p>"#
    );
    let body = format!(
        "{}<w:p><w:r><w:drawing><wp:anchor><a:graphic><a:graphicData><wps:wsp><wps:txbx><w:txbxContent>{inner}</w:txbxContent></wps:txbx></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>",
        paragraph("first")
    );
    let doc = RawDocument::new(&body);
    let boxed = |view| {
        let d = read(&doc, view);
        let p = d.paragraphs().nth(1).unwrap().clone();
        (all_paragraphs(&p.text_boxes[0].blocks)[0].text.clone(), d.revisions)
    };
    let (accepted, revisions) = boxed(View::Accept);
    assert_eq!(accepted, "route north");
    assert_eq!(boxed(View::Reject).0, "route ");
    assert_eq!(revisions.len(), 1);
    assert_eq!(revisions[0].at, Location::Paragraph { paragraph: 2 });
}

#[test]
fn notes_headers_and_footers_are_read_with_their_revisions_placed_there() {
    let doc = read(&docdif_fixtures::notes(), View::Accept);
    assert_eq!((doc.footnotes.len(), doc.endnotes.len()), (1, 0));
    assert_eq!(doc.footnotes[0].id, "1");
    assert_eq!(texts_of(&doc.footnotes[0].blocks), ["Tax is charged at the rate in force on the invoice date."]);
    assert_eq!(texts_of(&doc.headers[0].blocks), ["Harbour Library"]);
    assert_eq!(texts_of(&doc.footers[0].blocks), ["Draft for discussion"]);
    assert_eq!(doc.sections[0].headers, Slots { default: Some(0), ..Slots::default() });
    assert_eq!(doc.paragraphs().next().unwrap().notes[0].id, "1");
    assert!(doc.not_compared.is_empty());

    let ins = format!(r"<w:p><w:ins {BY}><w:r><w:t>added</w:t></w:r></w:ins></w:p>");
    let doc = RawDocument::new(r#"<w:p><w:r><w:t>body</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#)
        .footnotes(&format!(
            r#"<w:footnote w:type="separator" w:id="0"><w:p/></w:footnote><w:footnote w:id="2">{ins}</w:footnote>"#
        ))
        .header(Slot::First, &ins)
        .footer(Slot::Default, &ins);
    let accepted = read(&doc, View::Accept);
    assert_eq!(texts_of(&accepted.footnotes[0].blocks), ["added"]);
    assert_eq!(texts_of(&read(&doc, View::Reject).headers[0].blocks), [""]);
    let at: Vec<Location> = accepted.revisions.iter().map(|r| r.at).collect();
    assert_eq!(
        at,
        [
            Location::Header { section: 1, slot: HeaderType::First },
            Location::Footer { section: 1, slot: HeaderType::Default },
            Location::Footnote { footnote: 1 },
        ]
    );
}

#[test]
fn sections_read_their_page_setup_and_headers() {
    let first = r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdH1"/><w:type w:val="continuous"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1800" w:bottom="1440" w:left="1800" w:header="720" w:footer="720" w:gutter="0"/><w:cols w:num="2" w:space="425"/><w:titlePg/></w:sectPr>"#;
    let body = format!(r"<w:p><w:pPr>{first}</w:pPr><w:r><w:t>one</w:t></w:r></w:p>{}", paragraph("two"));
    let doc = RawDocument::new(&body)
        .section(r#"<w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/>"#)
        .header_part("rIdH1", &paragraph("Header"));
    let doc = read(&doc, View::Accept);
    assert_eq!(doc.sections.len(), 2);
    let s = &doc.sections[0];
    assert_eq!(
        (s.page, s.landscape, s.columns, s.column_space, s.title_page),
        (Some((11906, 16838)), false, 2, Some(425), true)
    );
    assert_eq!(s.margins, Some([1440, 1800, 1440, 1800, 720, 720, 0]));
    assert_eq!(s.start.as_deref(), Some("continuous"));
    assert_eq!(
        s.describe(),
        "portrait 595.3 x 841.9 pt; margins top 72, right 90, bottom 72, left 90, header 36, footer 36, gutter 0 pt; 2 columns 21.25 pt apart; different first page; starts continuous"
    );
    assert_eq!(doc.sections[1].describe(), "landscape 841.9 x 595.3 pt; 1 column; starts nextPage");
    // The second section names no header and takes the first's; the
    // first-page slot is in use only in the first section.
    assert_eq!(doc.header_in(false, 1, HeaderType::Default), Some(0));
    assert_eq!(doc.header_in(false, 0, HeaderType::First), None);
    assert_eq!(doc.header_in(false, 1, HeaderType::First), None);
    assert_eq!(doc.header_in(true, 1, HeaderType::Default), None);
}

#[test]
fn even_page_headers_are_in_use_only_with_the_setting() {
    let doc = RawDocument::new(&paragraph("body")).header(Slot::Even, &paragraph("Even"));
    assert_eq!(read(&doc, View::Accept).header_in(false, 0, HeaderType::Even), None);
    let doc = doc.settings("<w:evenAndOddHeaders/>");
    let doc = read(&doc, View::Accept);
    assert!(doc.even_and_odd);
    assert_eq!(doc.header_in(false, 0, HeaderType::Even), Some(0));
}

#[test]
fn computed_field_results_are_recorded_and_compared_by_their_instruction() {
    let body = format!(
        "<w:p>{}{}{}{}</w:p>",
        run("Page "),
        field_runs(r"PAGE \* MERGEFORMAT", "3"),
        run(" of "),
        r#"<w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>9</w:t></w:r></w:fldSimple>"#
    );
    let doc = read(&RawDocument::new(&body), View::Accept);
    let p = doc.paragraphs().next().unwrap();
    assert_eq!(p.text, "Page 3 of 9");
    assert_eq!(p.computed, [5..6, 10..11]);
    let instructions: Vec<(&str, bool, usize)> =
        p.fields.iter().map(|f| (f.instruction.as_str(), f.computed, f.at)).collect();
    assert_eq!(instructions, [(r"PAGE \* MERGEFORMAT", true, 5), ("NUMPAGES", true, 10)]);
    assert_eq!(p.content(), "Page \u{FFFC}PAGE \\* MERGEFORMAT\u{FFFC} of \u{FFFC}NUMPAGES\u{FFFC}");

    // Other fields' results are content; hidden bookmark names are cut to
    // their prefix.
    let body =
        format!("<w:p>{}{}</w:p>", field_runs("MERGEFIELD Client", "Harbour"), field_runs(r"REF _Ref123456 \h", "2.1"));
    let p = read(&RawDocument::new(&body), View::Accept).paragraphs().next().unwrap().clone();
    assert_eq!(p.computed, vec![7..10]);
    assert!(!p.fields[0].computed);
    assert_eq!(p.fields[1].instruction, r"REF _Ref \h");
    assert_eq!(p.content(), "Harbour\u{FFFC}REF _Ref \\h\u{FFFC}");
}

#[test]
fn a_table_of_contents_spans_paragraphs_and_its_page_references_are_inside_it() {
    let entry =
        |text: &str, page: &str| format!("{}{}", run(&format!("{text}\t")), field_runs(r"PAGEREF _Toc111 \h", page));
    let body = format!(
        "<w:p>{}{}{}</w:p><w:p>{}</w:p><w:p>{}</w:p>{}",
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> TOC \o "1-3" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        entry("Scope", "1"),
        "",
        entry("Fees", "2"),
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        paragraph("After"),
    );
    let doc = read(&RawDocument::new(&body), View::Accept);
    let ps: Vec<&docdif::docx::model::Paragraph> = doc.paragraphs().collect();
    assert_eq!(ps[0].text, "Scope\t1");
    assert_eq!(ps[0].fields.len(), 1, "PAGEREF inside the table of contents is not recorded");
    assert_eq!(ps[0].content(), "\u{FFFC}TOC \\o \"1-3\"\u{FFFC}");
    assert!(ps[1].is_computed_only());
    assert!(ps[2].text.is_empty() && ps[2].is_blank());
    assert_eq!(ps[3].content(), "After");
}

fn texts_of(blocks: &[Block]) -> Vec<String> {
    all_paragraphs(blocks).iter().map(|p| p.text.clone()).collect()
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
    // Each one written counts, though an id keeps one.
    let styles = style(1).replace(r#""paragraph""#, r#""character""#).repeat(3);
    let doc = RawDocument::new(&paragraph("x")).styles(&styles);
    assert_eq!(limited(&doc, 4).unwrap_err().code, ErrorCode::InvalidArchive);
    assert!(limited(&doc, 5).is_ok());
}

#[test]
fn styles_and_lists_count_against_one_record_limit() {
    // A list and its levels: one of ten records.
    let numbering = r#"<w:abstractNum w:abstractNumId="0"/><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;
    let style = r#"<w:style w:type="paragraph" w:styleId="S"><w:name w:val="S"/></w:style>"#;
    // No block to read, so nothing is counted after them.
    let doc = RawDocument::new("").styles(&style.repeat(10)).numbering(numbering);
    assert_eq!(limited(&doc, 19).unwrap_err().code, ErrorCode::InvalidArchive);
    assert!(limited(&doc, 20).is_ok());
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

const BEGIN: &str = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#;
const SEPARATE: &str = r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;

fn instr(code: &str) -> String {
    format!(r#"<w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r>"#)
}

/// A paragraph's text, computed ranges as `(start, end)`, and fields as
/// `(instruction, computed)`.
type Fields = (String, Vec<(usize, usize)>, Vec<(String, bool)>);

fn fields_of(doc: &Document) -> Vec<Fields> {
    doc.paragraphs()
        .map(|p| {
            let ranges = p.computed.iter().map(|r| (r.start, r.end)).collect();
            (p.text.clone(), ranges, p.fields.iter().map(|f| (f.instruction.clone(), f.computed)).collect())
        })
        .collect()
}

#[test]
fn a_field_that_never_ends_hides_and_computes_nothing_after_it() {
    // A computed field with no end, and one with no separate or end: what
    // follows is plain text, in the body and in a footnote.
    for open in [format!("{BEGIN}{}{SEPARATE}{}", instr("PAGE"), run("3")), format!("{BEGIN}{}", instr("PAGE"))] {
        let note = format!("<w:p>{open}{}</w:p>", run("note text"));
        let body = format!(
            r#"<w:p>{open}{}<w:r><w:footnoteReference w:id="1"/></w:r></w:p><w:p>{}{}</w:p>"#,
            run(" later"),
            run("Page "),
            field_runs("PAGE", "2")
        );
        let doc = RawDocument::new(&body).footnotes(&format!(r#"<w:footnote w:id="1">{note}</w:footnote>"#));
        for view in [View::Accept, View::Reject] {
            let doc = read(&doc, view);
            let got = fields_of(&doc);
            assert!(got[0].0.ends_with(" later") && got[0].1.is_empty(), "{got:?}");
            assert!(got[0].2.is_empty(), "the field that never ends is not a field: {got:?}");
            // A complete field after it is still computed.
            assert_eq!(got[1], ("Page 2".to_owned(), vec![(5, 6)], vec![("PAGE".to_owned(), true)]));
            let p = all_paragraphs(&doc.footnotes[0].blocks)[0];
            assert!(p.text.ends_with("note text") && p.computed.is_empty(), "{:?}", p.text);
        }
    }
}

#[test]
fn a_field_end_dropped_in_the_view_still_ends_the_field() {
    for (wrap, view) in [("del", View::Accept), ("ins", View::Reject)] {
        let body = format!(
            "<w:p>{}{BEGIN}{}{SEPARATE}{}<w:{wrap} {BY}>{END}</w:{wrap}>{}</w:p>",
            run("Page "),
            instr("PAGE"),
            run("3"),
            run(" after")
        );
        let doc = RawDocument::new(&body);
        // The end is dropped in `view` and kept in the other: the field
        // ends there in both.
        for view in [view, if view == View::Accept { View::Reject } else { View::Accept }] {
            let got = fields_of(&read(&doc, view));
            assert_eq!(got, [("Page 3 after".to_owned(), vec![(5, 6)], vec![("PAGE".to_owned(), true)])], "{view:?}");
        }
    }
    // A field deleted whole is gone in the accepted view and there in the
    // rejected one.
    let body =
        format!("<w:p>{}<w:del {BY}>{BEGIN}{}{SEPARATE}{}{END}</w:del></w:p>", run("Page "), instr("PAGE"), run("3"));
    let doc = RawDocument::new(&body);
    assert_eq!(fields_of(&read(&doc, View::Accept)), [("Page ".to_owned(), vec![], vec![])]);
    assert_eq!(
        fields_of(&read(&doc, View::Reject)),
        [("Page 3".to_owned(), vec![(5, 6)], vec![("PAGE".to_owned(), true)])]
    );
}

#[test]
fn a_field_in_another_fields_instruction_is_part_of_that_instruction() {
    // { = { NUMPAGES } - 1 }: the inner result is not text, and the outer
    // field holds a computed field, so it is computed.
    let nested = |outer: &str, inner: &str, inner_result: &str, rest: &str, result: &str| {
        format!(
            "{BEGIN}{}{BEGIN}{}{SEPARATE}{}{END}{}{SEPARATE}{}{END}",
            instr(outer),
            instr(inner),
            run(inner_result),
            instr(rest),
            run(result)
        )
    };
    let body = format!(
        "<w:p>{}{}</w:p><w:p>{}</w:p><w:p>{}</w:p>",
        run("Pages: "),
        nested("=", "NUMPAGES", "9", "- 1", "8"),
        nested("IF", "MERGEFIELD Kind", "Gold", r#"= "Gold" "Priority" "Standard""#, "Priority"),
        nested("HYPERLINK \\l", "REF _Ref42 \\h", "2.1", "", "see 2.1"),
    );
    let got = fields_of(&read(&RawDocument::new(&body), View::Accept));
    assert_eq!(
        got,
        [
            ("Pages: 8".to_owned(), vec![(7, 8)], vec![("= { NUMPAGES } - 1".to_owned(), true)]),
            (
                "Priority".to_owned(),
                vec![],
                vec![(r#"IF { MERGEFIELD Kind } = "Gold" "Priority" "Standard""#.to_owned(), false)]
            ),
            ("see 2.1".to_owned(), vec![(0, 7)], vec![(r"HYPERLINK \l { REF _Ref \h }".to_owned(), true)]),
        ]
    );
}

#[test]
fn notes_whose_reference_is_gone_in_the_view_are_gone() {
    let reference = |id: &str| format!(r#"<w:r><w:footnoteReference w:id="{id}"/></w:r>"#);
    let body = format!(
        "<w:p>{}{}<w:del {BY}>{}</w:del><w:ins {BY}>{}</w:ins></w:p>{}",
        run("Clause."),
        reference("1"),
        reference("2"),
        reference("3"),
        table(&[&["cell"]]).replace("</w:t></w:r>", &format!("</w:t></w:r>{}", reference("4"))),
    );
    // Note 4 is referenced from a table cell, note 5 from note 4, note 6
    // from nowhere.
    let notes = format!(
        r#"{}<w:footnote w:id="4"><w:p>{}{}</w:p></w:footnote><w:footnote w:id="5">{}</w:footnote><w:footnote w:id="6">{}</w:footnote>"#,
        notes_xml("footnote", &[("1", "Kept."), ("2", "Deleted reference."), ("3", "Inserted reference.")]),
        run("In a cell."),
        reference("5"),
        paragraph("Named by a note."),
        paragraph("Named by none.")
    );
    let doc = RawDocument::new(&body).footnotes(&notes);
    let ids = |view| read(&doc, view).footnotes.iter().map(|n| n.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(View::Accept), ["1", "3", "4", "5"]);
    assert_eq!(ids(View::Reject), ["1", "2", "4", "5"]);
}

#[test]
fn a_section_break_on_a_removed_paragraph_mark_is_gone_with_it() {
    // Unverified in a Word-saved document (TODO.md "Verification").
    let landscape = r#"<w:sectPr><w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/></w:sectPr>"#;
    let marked = |change: &str| {
        format!(r"<w:p><w:pPr><w:rPr><w:{change} {BY}/></w:rPr>{landscape}</w:pPr><w:r><w:t>one </w:t></w:r></w:p>")
    };
    for (change, gone_in) in [("del", View::Accept), ("ins", View::Reject)] {
        let doc = RawDocument::new(&format!("{}{}", marked(change), paragraph("two")));
        for view in [View::Accept, View::Reject] {
            let doc = read(&doc, view);
            let landscape: Vec<bool> = doc.sections.iter().map(|s| s.landscape).collect();
            // Gone: one section, the final one's; kept: the landscape one
            // first.
            let expected: &[bool] = if view == gone_in { &[false] } else { &[true, false] };
            assert_eq!(landscape, expected, "{change} {view:?}");
        }
    }
    // A section break in a block-level container dropped in the view.
    let doc = RawDocument::new(&format!(
        "<w:ins {BY}><w:p><w:pPr>{landscape}</w:pPr><w:r><w:t>added</w:t></w:r></w:p></w:ins>{}",
        paragraph("two")
    ));
    assert_eq!(read(&doc, View::Accept).sections.len(), 2);
    assert_eq!(read(&doc, View::Reject).sections.len(), 1);
}

#[test]
fn a_body_without_its_own_section_properties_still_ends_a_section() {
    let landscape = r#"<w:sectPr><w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/></w:sectPr>"#;
    let body = format!(r"<w:p><w:pPr>{landscape}</w:pPr><w:r><w:t>one</w:t></w:r></w:p>{}", paragraph("two"));
    let doc = read(&RawDocument::new(&body).no_final_section(), View::Accept);
    let landscape: Vec<bool> = doc.sections.iter().map(|s| s.landscape).collect();
    assert_eq!(landscape, [true, false]);
    // With its own, the body's section is that one, not an extra.
    assert_eq!(read(&RawDocument::new(&body), View::Accept).sections.len(), 2);
    assert_eq!(read(&RawDocument::new(&paragraph("one")).no_final_section(), View::Accept).sections.len(), 1);
}

#[test]
fn a_section_revision_is_at_the_section_as_written_in_both_views() {
    // The first section break goes with a deleted paragraph mark when
    // accepting; the final section's change is in section 2 as written.
    let landscape = r#"<w:sectPr><w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/></w:sectPr>"#;
    let body = format!(
        r"<w:p><w:pPr><w:rPr><w:del {BY}/></w:rPr>{landscape}</w:pPr><w:r><w:t>one </w:t></w:r></w:p>{}",
        paragraph("two")
    );
    let changed = format!(r#"<w:pgSz w:w="11906" w:h="16838"/><w:sectPrChange {BY}><w:sectPr/></w:sectPrChange>"#);
    let doc = RawDocument::new(&body).section(&changed);
    for view in [View::Accept, View::Reject] {
        let at: Vec<Location> =
            read(&doc, view).revisions.iter().filter(|r| r.kind == RevisionKind::Format).map(|r| r.at).collect();
        assert_eq!(at, [Location::Section { section: 2 }], "{view:?}");
    }
}

#[test]
fn a_field_begun_in_a_block_gone_in_the_view_marks_nothing_computed() {
    // Unverified in a Word-saved document (TODO.md "Verification").
    let body = format!(
        "<w:ins {BY}><w:p>{BEGIN}{}{SEPARATE}{}</w:p></w:ins><w:p>{}{END}</w:p>{}",
        instr(r#"TOC \o "1-3""#),
        run("Scope\t1"),
        run("Fees\t2"),
        paragraph("After")
    );
    let doc = RawDocument::new(&body);
    assert_eq!(
        fields_of(&read(&doc, View::Reject)),
        [("Fees\t2".to_owned(), vec![], vec![]), ("After".to_owned(), vec![], vec![])]
    );
    let accepted = fields_of(&read(&doc, View::Accept));
    assert_eq!(accepted[1], ("Fees\t2".to_owned(), vec![(0, 6)], vec![]));
}

#[test]
fn a_complex_field_left_open_in_a_simple_field_hides_nothing() {
    let body = format!(
        r#"<w:p><w:fldSimple w:instr=" MERGEFIELD Name ">{BEGIN}{}</w:fldSimple>{}</w:p>"#,
        run("Quill Bindery"),
        run(" signs.")
    );
    for view in [View::Accept, View::Reject] {
        let got = fields_of(&read(&RawDocument::new(&body), view));
        assert_eq!(got, [("Quill Bindery signs.".to_owned(), vec![], vec![("MERGEFIELD Name".to_owned(), false)])]);
    }
}

#[test]
fn an_image_part_is_read_only_for_a_picture_kept() {
    let big = vec![7u8; 64 * 1024];
    let limits = docdif::Limits { max_member_bytes: 32 * 1024, ..docdif::Limits::default() };
    let read_with = |body: &str| {
        let doc = RawDocument::new(body).image("document.xml", "rIdImg1", "big.png", &big);
        docdif::docx::read_bytes_with(doc.to_bytes(), View::Accept, &limits)
    };
    // A relationship nothing uses, and a picture deleted in this view.
    assert!(read_with(&paragraph("Text only.")).is_ok());
    assert!(read_with(&format!("<w:p><w:del {BY}>{}</w:del></w:p>", picture_run("rIdImg1"))).is_ok());
    // A picture kept still reads its image within the limits.
    let err = read_with(&format!("<w:p>{}</w:p>", picture_run("rIdImg1"))).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArchive);
}

#[test]
fn direct_bold_italic_underline_and_indent_are_kept_for_the_report() {
    let run = |props: &str, text: &str| format!("<w:r><w:rPr>{props}</w:rPr><w:t>{text}</w:t></w:r>");
    let body = format!(
        r#"<w:p><w:pPr><w:ind w:left="567"/><w:rPr><w:b/></w:rPr></w:pPr>{}{}{}{}{}</w:p>"#,
        run("", "가나"),
        run("<w:b/>", "다"),
        run("<w:b/>", "라"),
        run(r#"<w:b w:val="0"/><w:i/><w:u w:val="single"/>"#, "마"),
        run(r#"<w:u w:val="none"/>"#, "바"),
    );
    let doc = read(&RawDocument::new(&body), View::Accept);
    let p = doc.paragraphs().next().unwrap();
    assert_eq!(p.indent, 567);
    let (bold, rest) =
        (Look { bold: true, ..Look::default() }, Look { italic: true, underline: true, ..Look::default() });
    assert_eq!(p.emphasis, [Emphasis { range: 6..12, look: bold }, Emphasis { range: 12..15, look: rest }]);
}

#[test]
fn an_image_is_kept_only_as_a_raster_type_a_browser_draws() {
    let part = |bytes: &[u8]| {
        let body = format!("<w:p>{}</w:p>", picture_run("rIdImg1"));
        let doc = read(&RawDocument::new(&body).image("document.xml", "rIdImg1", "a.png", bytes), View::Accept);
        doc.images.values().next().unwrap().clone()
    };
    let image = part(&png([1, 2, 3]));
    let raster = image.raster.unwrap();
    assert_eq!((raster.media, raster.width, raster.height), ("image/png", 1, 1));
    assert_eq!(image.data.as_deref(), Some(&png([1, 2, 3])[..]));
    // The name says PNG; the bytes decide.
    let svg = part(b"<svg xmlns='http://www.w3.org/2000/svg'/>");
    assert!(svg.raster.is_none() && svg.data.is_none());
    let large = part(&[png([1, 2, 3]), vec![0; 2 << 20]].concat());
    assert!(large.raster.is_some() && large.data.is_none());
}

#[test]
fn pictures_in_rows_and_cells_gone_in_a_view_leave_room_for_the_rest() {
    let big = |n: u8| [png([n, 0, 0]), vec![0; (1 << 20) - 200]].concat();
    for (row, cell) in [
        (format!("<w:trPr><w:del {BY}/></w:trPr>"), String::new()),
        (String::new(), format!("<w:tcPr><w:cellDel {BY}/></w:tcPr>")),
    ] {
        let gone: String = (0..17).map(|n| picture_run(&format!("rIdB{n}"))).collect();
        let stays = format!("<w:p>{}</w:p>", picture_run("rIdSmall"));
        // One of them also stands in what stays.
        let shared = format!("<w:p>{}</w:p>", picture_run("rIdB0"));
        let body = format!(
            "<w:tbl><w:tblPr/><w:tblGrid/><w:tr>{row}<w:tc>{cell}<w:p>{gone}</w:p></w:tc></w:tr></w:tbl>{stays}{shared}"
        );
        let doc = (0..17).fold(RawDocument::new(&body), |doc, n| {
            doc.image("document.xml", &format!("rIdB{n}"), &format!("big{n}.png"), &big(n))
        });
        let doc = read(&doc.image("document.xml", "rIdSmall", "small.png", &png([9, 9, 9])), View::Accept);
        assert_eq!(doc.images.len(), 2);
        assert!(doc.images.values().all(|image| image.data.is_some()));
    }
}

#[test]
fn many_fields_open_at_once_read_in_linear_time() {
    // Field markers are sibling runs: nesting them costs no XML depth.
    // About 4 s in a debug build; the quadratic rescan it replaced took 23 s.
    let n = 50_000;
    let open = format!("{BEGIN}{}{SEPARATE}{}", instr("QUOTE x"), run("x"));
    let body = format!("<w:p>{}{}</w:p>", open.repeat(n), END.repeat(n));
    let start = std::time::Instant::now();
    let doc = read(&RawDocument::new(&body), View::Accept);
    assert_eq!(doc.paragraphs().next().unwrap().text.len(), n);
    assert!(start.elapsed() < std::time::Duration::from_secs(15), "{:?}", start.elapsed());
}
