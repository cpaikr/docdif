//! Synthetic Word documents for docdif tests, assembled from hand-written
//! XML parts. The body, styles, numbering, notes, comments, headers, and
//! footers are given as XML, so tests control exactly what the reader sees,
//! including tracked-change shapes no writer library produces.
//!
//! The parts are the minimum a reader needs, not everything Word writes:
//! Word-saved fixtures live in `fixtures/word/`.

// Fixture XML is built for clarity, not speed.
#![allow(clippy::format_collect, clippy::format_push_string)]

use std::io::{Cursor, Write as _};

use zip::write::SimpleFileOptions;

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const WML: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
pub const DOCUMENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
pub const MACRO_DOCUMENT_TYPE: &str = "application/vnd.ms-word.document.macroEnabled.main+xml";

/// The namespace declarations every part's root element carries (`w:`,
/// `r:`), so fragments may use those prefixes.
pub const NAMESPACES: &str = concat!(
    r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#
);

/// A header or footer slot in a section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderType {
    Default,
    First,
    Even,
}

impl HeaderType {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::First => "first",
            Self::Even => "even",
        }
    }
}

/// One part beside `document.xml`: its file name under `word/`, root
/// element, relationship type, and content type suffix.
struct Part {
    file: String,
    root: &'static str,
    rel: &'static str,
    content_type: &'static str,
    xml: String,
}

/// A document under construction. Every part is optional except the body.
#[derive(Debug, Clone, Default)]
pub struct RawDocument {
    body: String,
    section: Option<String>,
    styles: Option<String>,
    numbering: Option<String>,
    footnotes: Option<String>,
    endnotes: Option<String>,
    comments: Option<String>,
    headers: Vec<(bool, HeaderType, String)>,
    macro_enabled: bool,
}

impl RawDocument {
    /// A document whose `w:body` holds `blocks_xml` (paragraphs and tables)
    /// followed by a default section.
    pub fn new(blocks_xml: &str) -> Self {
        Self { body: blocks_xml.to_owned(), ..Self::default() }
    }

    /// Replaces the default final `w:sectPr`'s children (page size and
    /// margins). Header and footer references are written before them,
    /// and `w:titlePg` after them when there is a first-page header or footer.
    #[must_use]
    pub fn section(mut self, children_xml: &str) -> Self {
        self.section = Some(children_xml.to_owned());
        self
    }

    /// `word/styles.xml` holding `styles_xml` inside `w:styles`.
    #[must_use]
    pub fn styles(mut self, styles_xml: &str) -> Self {
        self.styles = Some(styles_xml.to_owned());
        self
    }

    /// `word/numbering.xml` holding `numbering_xml` inside `w:numbering`.
    #[must_use]
    pub fn numbering(mut self, numbering_xml: &str) -> Self {
        self.numbering = Some(numbering_xml.to_owned());
        self
    }

    /// `word/footnotes.xml` holding `notes_xml` (`w:footnote` elements).
    #[must_use]
    pub fn footnotes(mut self, notes_xml: &str) -> Self {
        self.footnotes = Some(notes_xml.to_owned());
        self
    }

    /// `word/endnotes.xml` holding `notes_xml` (`w:endnote` elements).
    #[must_use]
    pub fn endnotes(mut self, notes_xml: &str) -> Self {
        self.endnotes = Some(notes_xml.to_owned());
        self
    }

    /// `word/comments.xml` holding `comments_xml` (`w:comment` elements).
    #[must_use]
    pub fn comments(mut self, comments_xml: &str) -> Self {
        self.comments = Some(comments_xml.to_owned());
        self
    }

    /// A header of `kind` for the final section, whose `w:hdr` holds
    /// `blocks_xml`. One header per kind.
    #[must_use]
    pub fn header(mut self, kind: HeaderType, blocks_xml: &str) -> Self {
        assert!(!self.headers.iter().any(|h| h.0 && h.1 == kind), "a second {kind:?} header");
        self.headers.push((true, kind, blocks_xml.to_owned()));
        self
    }

    /// A footer of `kind` for the final section, whose `w:ftr` holds
    /// `blocks_xml`. One footer per kind.
    #[must_use]
    pub fn footer(mut self, kind: HeaderType, blocks_xml: &str) -> Self {
        assert!(!self.headers.iter().any(|h| !h.0 && h.1 == kind), "a second {kind:?} footer");
        self.headers.push((false, kind, blocks_xml.to_owned()));
        self
    }

    /// Saved as a macro-enabled document (`.docm`). No VBA part is written.
    #[must_use]
    pub fn macro_enabled(mut self) -> Self {
        self.macro_enabled = true;
        self
    }

    fn parts(&self) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut single = |file: &str, root, rel, content_type, xml: &Option<String>| {
            if let Some(xml) = xml {
                parts.push(Part { file: file.to_owned(), root, rel, content_type, xml: xml.clone() });
            }
        };
        single("styles.xml", "styles", "styles", ".styles+xml", &self.styles);
        single("numbering.xml", "numbering", "numbering", ".numbering+xml", &self.numbering);
        single("footnotes.xml", "footnotes", "footnotes", ".footnotes+xml", &self.footnotes);
        single("endnotes.xml", "endnotes", "endnotes", ".endnotes+xml", &self.endnotes);
        single("comments.xml", "comments", "comments", ".comments+xml", &self.comments);
        let (mut headers, mut footers) = (0, 0);
        for (is_header, _, xml) in &self.headers {
            let part = if *is_header {
                headers += 1;
                Part {
                    file: format!("header{headers}.xml"),
                    root: "hdr",
                    rel: "header",
                    content_type: ".header+xml",
                    xml: xml.clone(),
                }
            } else {
                footers += 1;
                Part {
                    file: format!("footer{footers}.xml"),
                    root: "ftr",
                    rel: "footer",
                    content_type: ".footer+xml",
                    xml: xml.clone(),
                }
            };
            parts.push(part);
        }
        parts
    }

    /// The document as `.docx` (or `.docm`) bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let parts = self.parts();
        let main_type = if self.macro_enabled { MACRO_DOCUMENT_TYPE } else { DOCUMENT_TYPE };

        let mut types = String::from(concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
            r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
            r#"<Default Extension="xml" ContentType="application/xml"/>"#,
        ));
        types.push_str(&format!(r#"<Override PartName="/word/document.xml" ContentType="{main_type}"/>"#));
        for p in &parts {
            types
                .push_str(&format!(r#"<Override PartName="/word/{}" ContentType="{WML}{}"/>"#, p.file, p.content_type));
        }
        types.push_str("</Types>");

        let root_rels = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PKG_REL}"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
        );

        let mut doc_rels =
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PKG_REL}">"#);
        let mut references = String::new();
        let mut kinds = self.headers.iter().map(|(_, kind, _)| *kind);
        for (i, p) in parts.iter().enumerate() {
            let id = format!("rId{}", i + 1);
            doc_rels.push_str(&format!(r#"<Relationship Id="{id}" Type="{REL}/{}" Target="{}"/>"#, p.rel, p.file));
            if p.rel == "header" || p.rel == "footer" {
                let kind = kinds.next().expect("one kind per header or footer");
                references.push_str(&format!(r#"<w:{}Reference w:type="{}" r:id="{id}"/>"#, p.rel, kind.as_str()));
            }
        }
        doc_rels.push_str("</Relationships>");

        // A4 portrait with 2.5 cm margins, in twentieths of a point.
        // Word shows first-page headers only in a section marked so. Even
        // headers also need `w:evenAndOddHeaders` in settings.xml, which is
        // not written: a reader still sees them.
        let title_page =
            if self.headers.iter().any(|(_, kind, _)| *kind == HeaderType::First) { "<w:titlePg/>" } else { "" };
        let section = self.section.as_deref().unwrap_or(concat!(
            r#"<w:pgSz w:w="11906" w:h="16838"/>"#,
            r#"<w:pgMar w:top="1418" w:right="1418" w:bottom="1418" w:left="1418" w:header="851" w:footer="851" w:gutter="0"/>"#,
        ));
        let document = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {NAMESPACES}><w:body>{}<w:sectPr>{references}{section}{title_page}</w:sectPr></w:body></w:document>"#,
            self.body
        );

        let mut files: Vec<(String, String)> = vec![
            ("[Content_Types].xml".to_owned(), types),
            ("_rels/.rels".to_owned(), root_rels),
            ("word/document.xml".to_owned(), document),
            ("word/_rels/document.xml.rels".to_owned(), doc_rels),
        ];
        for p in parts {
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{root} {NAMESPACES}>{}</w:{root}>"#,
                p.xml,
                root = p.root
            );
            files.push((format!("word/{}", p.file), xml));
        }

        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, text) in files {
            zip.start_file(name, options).expect("writing to memory");
            zip.write_all(text.as_bytes()).expect("writing to memory");
        }
        zip.finish().expect("writing to memory").into_inner()
    }
}

/// A paragraph of one plain run.
pub fn paragraph(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#, escape(text))
}

/// A paragraph in style `style` (a style id, such as `Heading1`).
pub fn styled(style: &str, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
        escape(style),
        escape(text)
    )
}

/// A table of plain-text cells, one inner slice per row.
pub fn table(rows: &[&[&str]]) -> String {
    let columns = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let grid: String = (0..columns).map(|_| r#"<w:gridCol w:w="2000"/>"#).collect();
    let body: String = rows
        .iter()
        .map(|row| {
            let cells: String = row.iter().map(|text| format!("<w:tc>{}</w:tc>", paragraph(text))).collect();
            format!("<w:tr>{cells}</w:tr>")
        })
        .collect();
    format!(r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{body}</w:tbl>"#)
}

/// Escapes text for an XML element or attribute.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The invented service agreement most fixtures start from: two headings,
/// clauses, and a fee table.
pub fn basic() -> RawDocument {
    let blocks = [
        styled("Heading1", "Service agreement"),
        paragraph("This agreement is between the Harbour Library and the Lantern Bindery."),
        styled("Heading2", "Article 1 (Scope)"),
        paragraph("The bindery repairs the bindings of the library's reference collection."),
        styled("Heading2", "Article 2 (Fees)"),
        paragraph("The library pays the fees below within thirty days of each invoice."),
        table(&[&["Item", "Fee"], &["Rebinding", "120"], &["Cleaning", "40"]]),
        styled("Heading2", "제3조 (기간)"),
        paragraph("이 계약의 기간은 서명한 날부터 1년으로 한다."),
    ]
    .concat();
    RawDocument::new(&blocks).styles(&basic_styles())
}

/// A document holding `blocks_xml` with the basic fixture's styles: `Normal`,
/// and `Heading1` and `Heading2` at outline levels 0 and 1.
pub fn with_headings(blocks_xml: &str) -> RawDocument {
    RawDocument::new(blocks_xml).styles(&basic_styles())
}

fn basic_styles() -> String {
    let heading = |id: &str, level: u8| {
        format!(
            r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="heading {n}"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="{level}"/></w:pPr></w:style>"#,
            n = level + 1
        )
    };
    [
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#.to_owned(),
        heading("Heading1", 0),
        heading("Heading2", 1),
    ]
    .concat()
}

/// A short agreement with tracked changes: an inserted word, a deleted sentence,
/// and a deleted paragraph mark that joins two paragraphs when accepted.
pub fn tracked() -> RawDocument {
    let by = r#"w:author="Reviewer" w:date="2026-01-05T09:00:00Z""#;
    let blocks = [
        styled("Heading1", "Service agreement"),
        format!(
            r#"<w:p><w:r><w:t xml:space="preserve">The bindery repairs the </w:t></w:r><w:ins w:id="1" {by}><w:r><w:t xml:space="preserve">damaged </w:t></w:r></w:ins><w:r><w:t>bindings.</w:t></w:r><w:del w:id="2" {by}><w:r><w:delText xml:space="preserve"> Cleaning is included.</w:delText></w:r></w:del></w:p>"#
        ),
        format!(
            r#"<w:p><w:pPr><w:rPr><w:del w:id="3" {by}/></w:rPr></w:pPr><w:r><w:t xml:space="preserve">Fees are due within thirty days</w:t></w:r></w:p>"#
        ),
        paragraph(" of each invoice."),
    ]
    .concat();
    RawDocument::new(&blocks).styles(&basic_styles())
}

/// A document with a footnote, a default header, and a default footer.
pub fn notes() -> RawDocument {
    let blocks = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">The fees exclude tax.</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>{}"#,
        paragraph("The bindery returns each volume within a week.")
    );
    let footnotes = format!(
        r#"<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote><w:footnote w:id="1">{}</w:footnote>"#,
        paragraph("Tax is charged at the rate in force on the invoice date.")
    );
    RawDocument::new(&blocks)
        .footnotes(&footnotes)
        .header(HeaderType::Default, &paragraph("Harbour Library"))
        .footer(HeaderType::Default, &paragraph("Draft for discussion"))
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::{HeaderType, MACRO_DOCUMENT_TYPE, RawDocument, basic, notes, tracked};

    fn members(bytes: Vec<u8>) -> Vec<(String, String)> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        (0..zip.len())
            .map(|i| {
                let mut f = zip.by_index(i).unwrap();
                let mut text = String::new();
                f.read_to_string(&mut text).unwrap();
                (f.name().unwrap().into_owned(), text)
            })
            .collect()
    }

    fn member(members: &[(String, String)], name: &str) -> String {
        members.iter().find(|(n, _)| n == name).map_or_else(|| panic!("no {name}"), |(_, t)| t.clone())
    }

    #[test]
    fn a_minimal_document_has_the_four_required_members() {
        let m = members(RawDocument::new(&super::paragraph("Hello")).to_bytes());
        let names: Vec<_> = m.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["[Content_Types].xml", "_rels/.rels", "word/document.xml", "word/_rels/document.xml.rels"]);
        assert!(member(&m, "word/document.xml").contains("<w:t xml:space=\"preserve\">Hello</w:t>"));
    }

    #[test]
    fn every_part_has_a_content_type_and_a_relationship() {
        for doc in [basic(), tracked(), notes()] {
            let m = members(doc.to_bytes());
            let types = member(&m, "[Content_Types].xml");
            let rels = member(&m, "word/_rels/document.xml.rels");
            for (name, _) in m.iter().filter(|(n, _)| n.starts_with("word/") && !n.contains("_rels")) {
                assert!(types.contains(&format!("PartName=\"/{name}\"")), "{name} has no content type");
                if name != "word/document.xml" {
                    let file = name.trim_start_matches("word/");
                    assert!(rels.contains(&format!("Target=\"{file}\"")), "{name} has no relationship");
                }
            }
        }
    }

    #[test]
    fn headers_and_footers_are_referenced_from_the_section_by_type() {
        let doc = RawDocument::new(&super::paragraph("Body"))
            .header(HeaderType::First, &super::paragraph("H"))
            .footer(HeaderType::Even, &super::paragraph("F"));
        let m = members(doc.to_bytes());
        let body = member(&m, "word/document.xml");
        let rels = member(&m, "word/_rels/document.xml.rels");
        assert!(body.contains(r#"<w:headerReference w:type="first" r:id="rId1"/>"#), "{body}");
        assert!(body.contains(r#"<w:footerReference w:type="even" r:id="rId2"/>"#), "{body}");
        assert!(rels.contains(r#"Id="rId1""#) && rels.contains(r#"Target="header1.xml""#));
        assert!(member(&m, "word/footer1.xml").starts_with("<?xml"));
        assert!(body.contains("<w:titlePg/></w:sectPr>"), "{body}");
    }

    #[test]
    fn a_macro_enabled_document_says_so_in_its_content_type() {
        let m = members(basic().macro_enabled().to_bytes());
        assert!(member(&m, "[Content_Types].xml").contains(MACRO_DOCUMENT_TYPE));
    }

    #[test]
    fn text_is_escaped() {
        let m = members(RawDocument::new(&super::paragraph("A & B <C>")).to_bytes());
        assert!(member(&m, "word/document.xml").contains("A &amp; B &lt;C&gt;"));
        let m = members(RawDocument::new(&super::styled("A&B", "x")).to_bytes());
        assert!(member(&m, "word/document.xml").contains(r#"w:val="A&amp;B""#));
    }
}
