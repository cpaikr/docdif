//! Synthetic Word documents for docdif tests, assembled from hand-written
//! XML parts. The body, styles, numbering, notes, comments, headers,
//! footers, settings, and relationships are given as XML or bytes, so tests
//! control exactly what the reader sees, including tracked-change shapes no
//! writer library produces.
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
/// `r:`, and those drawings and markup compatibility use), so fragments
/// may use those prefixes.
pub const NAMESPACES: &str = concat!(
    r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#,
    r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" "#,
    r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
    r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
    r#"xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" "#,
    r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" "#,
    r#"xmlns:v="urn:schemas-microsoft-com:vml" "#,
    r#"mc:Ignorable="wps""#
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
/// element, relationship type and id, and content type suffix.
struct Part {
    file: String,
    root: &'static str,
    rel: &'static str,
    /// A relationship id given by the test; otherwise `rId<n>`.
    id: Option<String>,
    content_type: &'static str,
    xml: String,
}

/// A relationship a test adds: from the part `source` (a file under
/// `word/`, such as `document.xml`), of `kind` (the type's last segment,
/// such as `image`), to `target`.
#[derive(Debug, Clone)]
struct Extra {
    source: String,
    id: String,
    kind: String,
    target: String,
    external: bool,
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
    settings: Option<String>,
    headers: Vec<(bool, HeaderType, String)>,
    /// Header (`true`) and footer parts with a relationship id the test
    /// names in its own section properties.
    named_headers: Vec<(bool, String, String)>,
    relationships: Vec<Extra>,
    media: Vec<(String, Vec<u8>)>,
    macro_enabled: bool,
    /// No `w:sectPr` of the body's own.
    no_final_section: bool,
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

    /// `word/settings.xml` holding `settings_xml` inside `w:settings`.
    #[must_use]
    pub fn settings(mut self, settings_xml: &str) -> Self {
        self.settings = Some(settings_xml.to_owned());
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

    /// A header part whose `w:hdr` holds `blocks_xml`, related from the
    /// document as `id` and referenced by no section unless the body's or
    /// final section's XML names it. Its file is `header-<id>.xml`.
    #[must_use]
    pub fn header_part(mut self, id: &str, blocks_xml: &str) -> Self {
        self.named_headers.push((true, id.to_owned(), blocks_xml.to_owned()));
        self
    }

    /// A footer part, as [`RawDocument::header_part`]; its file is
    /// `footer-<id>.xml`.
    #[must_use]
    pub fn footer_part(mut self, id: &str, blocks_xml: &str) -> Self {
        self.named_headers.push((false, id.to_owned(), blocks_xml.to_owned()));
        self
    }

    /// An image part `word/media/<name>` holding `bytes`, related from the
    /// part `source` (`document.xml`, `footnotes.xml`, a header's file) as
    /// `id`. The name's extension gives its content type: `png`, `jpg` or
    /// `jpeg`, `gif`, `bmp`, `tif` or `tiff`, `emf`, or `wmf`.
    ///
    /// # Panics
    ///
    /// For another extension, which would leave the part with no content
    /// type.
    #[must_use]
    pub fn image(mut self, source: &str, id: &str, name: &str, bytes: &[u8]) -> Self {
        assert!(image_type(name).is_some(), "no content type for the image {name}");
        if !self.media.iter().any(|(n, _)| n == name) {
            self.media.push((name.to_owned(), bytes.to_vec()));
        }
        self.relationships.push(Extra {
            source: source.to_owned(),
            id: id.to_owned(),
            kind: "image".to_owned(),
            target: format!("media/{name}"),
            external: false,
        });
        self
    }

    /// A linked image: a relationship from `source` as `id` to the
    /// external `target`.
    #[must_use]
    pub fn linked_image(mut self, source: &str, id: &str, target: &str) -> Self {
        self.relationships.push(Extra {
            source: source.to_owned(),
            id: id.to_owned(),
            kind: "image".to_owned(),
            target: target.to_owned(),
            external: true,
        });
        self
    }

    /// Without the body's own section properties (Word always writes them),
    /// so the body ends with its last block. Headers and footers given by
    /// kind are then referenced by no section.
    #[must_use]
    pub fn no_final_section(mut self) -> Self {
        self.no_final_section = true;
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
                parts.push(Part { file: file.to_owned(), root, rel, id: None, content_type, xml: xml.clone() });
            }
        };
        single("styles.xml", "styles", "styles", ".styles+xml", &self.styles);
        single("numbering.xml", "numbering", "numbering", ".numbering+xml", &self.numbering);
        single("footnotes.xml", "footnotes", "footnotes", ".footnotes+xml", &self.footnotes);
        single("endnotes.xml", "endnotes", "endnotes", ".endnotes+xml", &self.endnotes);
        single("comments.xml", "comments", "comments", ".comments+xml", &self.comments);
        single("settings.xml", "settings", "settings", ".settings+xml", &self.settings);
        let (mut headers, mut footers) = (0, 0);
        for (is_header, _, xml) in &self.headers {
            let part = if *is_header {
                headers += 1;
                Part {
                    file: format!("header{headers}.xml"),
                    root: "hdr",
                    rel: "header",
                    id: None,
                    content_type: ".header+xml",
                    xml: xml.clone(),
                }
            } else {
                footers += 1;
                Part {
                    file: format!("footer{footers}.xml"),
                    root: "ftr",
                    rel: "footer",
                    id: None,
                    content_type: ".footer+xml",
                    xml: xml.clone(),
                }
            };
            parts.push(part);
        }
        for (is_header, id, xml) in &self.named_headers {
            let (name, root, content_type) =
                if *is_header { ("header", "hdr", ".header+xml") } else { ("footer", "ftr", ".footer+xml") };
            parts.push(Part {
                file: format!("{name}-{id}.xml"),
                root,
                rel: name,
                id: Some(id.clone()),
                content_type,
                xml: xml.clone(),
            });
        }
        parts
    }

    /// The relationships a test added from `source`, as XML elements.
    fn extra_relationships(&self, source: &str) -> String {
        self.relationships
            .iter()
            .filter(|r| r.source == source)
            .map(|r| {
                let mode = if r.external { r#" TargetMode="External""# } else { "" };
                format!(
                    r#"<Relationship Id="{}" Type="{REL}/{}" Target="{}"{mode}/>"#,
                    escape(&r.id),
                    r.kind,
                    escape(&r.target)
                )
            })
            .collect()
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
        let mut extensions: Vec<(&str, &str)> = self.media.iter().filter_map(|(name, _)| image_type(name)).collect();
        extensions.sort_unstable();
        extensions.dedup();
        for (extension, content_type) in extensions {
            types.push_str(&format!(r#"<Default Extension="{extension}" ContentType="{content_type}"/>"#));
        }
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
        // Numbered ids skip those a test names, so no two relationships
        // share one.
        let named: Vec<&str> = parts
            .iter()
            .filter_map(|p| p.id.as_deref())
            .chain(self.relationships.iter().filter(|r| r.source == "document.xml").map(|r| r.id.as_str()))
            .collect();
        let mut next = 0;
        for (i, p) in parts.iter().enumerate() {
            let id = p.id.clone().unwrap_or_else(|| {
                next = next.max(i + 1);
                while named.contains(&format!("rId{next}").as_str()) {
                    next += 1;
                }
                let id = format!("rId{next}");
                next += 1;
                id
            });
            doc_rels.push_str(&format!(r#"<Relationship Id="{id}" Type="{REL}/{}" Target="{}"/>"#, p.rel, p.file));
            if (p.rel == "header" || p.rel == "footer") && p.id.is_none() {
                let kind = kinds.next().expect("one kind per header or footer");
                references.push_str(&format!(r#"<w:{}Reference w:type="{}" r:id="{id}"/>"#, p.rel, kind.as_str()));
            }
        }
        doc_rels.push_str(&self.extra_relationships("document.xml"));
        doc_rels.push_str("</Relationships>");

        // A4 portrait with 2.5 cm margins, in twentieths of a point.
        // Word shows first-page headers only in a section marked so. Even
        // headers also need `w:evenAndOddHeaders` in settings.xml, which is
        // not written unless a test writes it.
        let title_page =
            if self.headers.iter().any(|(_, kind, _)| *kind == HeaderType::First) { "<w:titlePg/>" } else { "" };
        let section = self.section.as_deref().unwrap_or(DEFAULT_PAGE);
        let final_section = if self.no_final_section {
            String::new()
        } else {
            format!("<w:sectPr>{references}{section}{title_page}</w:sectPr>")
        };
        let document = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {NAMESPACES}><w:body>{}{final_section}</w:body></w:document>"#,
            self.body
        );

        let mut files: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".to_owned(), types.into_bytes()),
            ("_rels/.rels".to_owned(), root_rels.into_bytes()),
            ("word/document.xml".to_owned(), document.into_bytes()),
            ("word/_rels/document.xml.rels".to_owned(), doc_rels.into_bytes()),
        ];
        for p in parts {
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{root} {NAMESPACES}>{}</w:{root}>"#,
                p.xml,
                root = p.root
            );
            let extra = self.extra_relationships(&p.file);
            if !extra.is_empty() {
                let rels = format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PKG_REL}">{extra}</Relationships>"#
                );
                files.push((format!("word/_rels/{}.rels", p.file), rels.into_bytes()));
            }
            files.push((format!("word/{}", p.file), xml.into_bytes()));
        }
        for (name, bytes) in &self.media {
            files.push((format!("word/media/{name}"), bytes.clone()));
        }

        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in files {
            zip.start_file(name, options).expect("writing to memory");
            zip.write_all(&bytes).expect("writing to memory");
        }
        zip.finish().expect("writing to memory").into_inner()
    }
}

/// The extension of an image file name and its content type, for those
/// Word stores.
fn image_type(name: &str) -> Option<(&'static str, &'static str)> {
    let extension = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => ("png", "image/png"),
        "jpg" => ("jpg", "image/jpeg"),
        "jpeg" => ("jpeg", "image/jpeg"),
        "gif" => ("gif", "image/gif"),
        "bmp" => ("bmp", "image/bmp"),
        "tif" => ("tif", "image/tiff"),
        "tiff" => ("tiff", "image/tiff"),
        "emf" => ("emf", "image/x-emf"),
        "wmf" => ("wmf", "image/x-wmf"),
        _ => return None,
    })
}

/// The default page: A4 portrait with 2.5 cm margins, in twentieths of a
/// point.
pub const DEFAULT_PAGE: &str = concat!(
    r#"<w:pgSz w:w="11906" w:h="16838"/>"#,
    r#"<w:pgMar w:top="1418" w:right="1418" w:bottom="1418" w:left="1418" w:header="851" w:footer="851" w:gutter="0"/>"#,
);

/// A 1x1 PNG of one colour: a real image, so viewers open the fixtures,
/// and different colours have different bytes.
pub fn png(rgb: [u8; 3]) -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
        out.extend(u32::try_from(data.len()).expect("a small chunk").to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let crc = crc32(&out[start..]);
        out.extend(crc.to_be_bytes());
    }
    // One scanline: filter 0, then the pixel; stored in a zlib stream
    // without compression.
    let raw = [0, rgb[0], rgb[1], rgb[2]];
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    let mut zlib = vec![0x78, 0x01, 0x01, 4, 0, 0xFB, 0xFF];
    zlib.extend(raw);
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, *b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
    chunk(&mut out, *b"IDAT", &zlib);
    chunk(&mut out, *b"IEND", &[]);
    out
}

/// A run holding an inline DrawingML picture of the image related as
/// `id`.
pub fn picture_run(id: &str) -> String {
    format!(
        concat!(
            r#"<w:r><w:drawing><wp:inline><wp:extent cx="95250" cy="95250"/><wp:docPr id="1" name="Picture"/>"#,
            r#"<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">"#,
            r#"<pic:pic><pic:nvPicPr><pic:cNvPr id="1" name="Picture"/><pic:cNvPicPr/></pic:nvPicPr>"#,
            r#"<pic:blipFill><a:blip r:embed="{}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#,
            r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="95250" cy="95250"/></a:xfrm><a:prstGeom prst="rect"/></pic:spPr>"#,
            r#"</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        ),
        escape(id)
    )
}

/// A run holding a text box as Word writes one: a DrawingML shape in a
/// markup-compatibility choice, with a VML fallback holding the same text.
pub fn text_box_run(text: &str) -> String {
    let content = format!("<w:txbxContent>{}</w:txbxContent>", paragraph(text));
    format!(
        concat!(
            r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor behindDoc="0" distT="0" distB="0" distL="0" distR="0" simplePos="0" locked="0" layoutInCell="1" allowOverlap="1" relativeHeight="1">"#,
            r#"<wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV>"#,
            r#"<wp:extent cx="914400" cy="457200"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="2" name="Text Box"/>"#,
            r#"<a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/>"#,
            r#"<wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"/></wps:spPr>"#,
            r#"<wps:txbx>{content}</wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice>"#,
            r##"<mc:Fallback><w:pict><v:shape style="width:72pt;height:36pt" type="#_x0000_t202"><v:textbox>{content}</v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>"##
        ),
        content = content
    )
}

/// The runs of a complex field: begin, its code, separate, its cached
/// result, and end.
pub fn field_runs(code: &str, result: &str) -> String {
    format!(
        concat!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {} </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        ),
        escape(code),
        escape(result)
    )
}

/// A plain run.
pub fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#, escape(text))
}

/// The footnote or endnote separators Word writes, then the notes given
/// as `(id, text)`; `element` is `footnote` or `endnote`.
pub fn notes_xml(element: &str, notes: &[(&str, &str)]) -> String {
    let mut out = format!(
        r#"<w:{element} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{element}><w:{element} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{element}>"#
    );
    for (id, text) in notes {
        out.push_str(&format!(r#"<w:{element} w:id="{}">{}</w:{element}>"#, escape(id), paragraph(text)));
    }
    out
}

/// What the content fixture holds; each test varies one field.
#[derive(Debug, Clone)]
pub struct Content {
    pub footnote: String,
    pub endnote: String,
    /// Section 1's default header, which section 2 takes too.
    pub header: String,
    /// Section 1's first-page header (section 1 has `w:titlePg`).
    pub first_header: String,
    /// The default footer's text before its page number.
    pub footer: String,
    /// The cached result of the PAGE field in the default footer.
    pub page: String,
    pub text_box: String,
    /// The colour of the body picture.
    pub picture: [u8; 3],
    /// The cached result of a cross-reference (`REF`) in the body.
    pub reference: String,
    /// The cached result of a DATE field in the body.
    pub date: String,
    /// The cached result of a MERGEFIELD, whose result is content.
    pub merged: String,
    /// Section 2 in landscape.
    pub landscape: bool,
}

impl Default for Content {
    fn default() -> Self {
        Content {
            footnote: "Fees exclude tax.".to_owned(),
            endnote: "서명일은 마지막 당사자가 서명한 날로 한다.".to_owned(),
            header: "Bindery service agreement".to_owned(),
            first_header: "Harbour Library".to_owned(),
            footer: "Page ".to_owned(),
            page: "1".to_owned(),
            text_box: "Courier route: north gate".to_owned(),
            picture: [200, 40, 40],
            reference: "2".to_owned(),
            date: "7 December 2026".to_owned(),
            merged: "Lantern Bindery".to_owned(),
            landscape: false,
        }
    }
}

/// An invented agreement with every kind M2 compares: a footnote and an
/// endnote, default and first-page headers and a footer with a page number,
/// a text box, a picture, computed fields (a cross-reference, a date, the
/// page number) and a merge field, and two sections with their own page
/// setup, the second taking the first's headers and footers.
///
/// Body paragraphs: 1 heading, 2 footnote, 3 picture, 4 text box, 5
/// cross-reference, 6 date, 7 merge field, 8 endnote (ends section 1), 9
/// schedule (section 2).
pub fn content(c: &Content) -> RawDocument {
    let p = |runs: &str| format!("<w:p>{runs}</w:p>");
    let section_1 = format!(
        r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdH1"/><w:headerReference w:type="first" r:id="rIdH2"/><w:footerReference w:type="default" r:id="rIdF1"/>{DEFAULT_PAGE}<w:cols w:space="720"/><w:titlePg/></w:sectPr>"#
    );
    let blocks = [
        styled("Heading1", "Bindery service agreement"),
        p(&format!(r#"{}<w:r><w:footnoteReference w:id="1"/></w:r>"#, run("The library pays the fees below."))),
        p(&format!("{}{}", run("Each repaired volume is photographed. "), picture_run("rIdImg1"))),
        p(&format!("{}{}", run("The courier's route is in the box."), text_box_run(&c.text_box))),
        p(&format!("{}{}{}", run("See clause "), field_runs(r"REF _Ref12345 \w \h", &c.reference), run(" for fees."))),
        p(&format!("{}{}", run("Signed on "), field_runs(r#"DATE \@ "d MMMM yyyy""#, &c.date))),
        p(&format!("{}{}", run("The bindery is "), field_runs("MERGEFIELD Bindery", &c.merged))),
        format!(
            r#"<w:p><w:pPr>{section_1}</w:pPr>{}<w:r><w:endnoteReference w:id="1"/></w:r></w:p>"#,
            run("The term is one year.")
        ),
        paragraph("Schedule: the volumes in scope are listed by shelf mark."),
    ]
    .concat();
    let page = if c.landscape {
        r#"<w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/>"#
    } else {
        r#"<w:pgSz w:w="11906" w:h="16838"/>"#
    };
    let section_2 = format!(
        r#"{page}<w:pgMar w:top="1418" w:right="1418" w:bottom="1418" w:left="1418" w:header="851" w:footer="851" w:gutter="0"/>"#
    );
    with_headings(&blocks)
        .section(&section_2)
        .footnotes(&notes_xml("footnote", &[("1", &c.footnote)]))
        .endnotes(&notes_xml("endnote", &[("1", &c.endnote)]))
        .header_part("rIdH1", &paragraph(&c.header))
        .header_part("rIdH2", &paragraph(&c.first_header))
        .footer_part("rIdF1", &p(&format!("{}{}", run(&c.footer), field_runs(r"PAGE \* MERGEFORMAT", &c.page))))
        .image("document.xml", "rIdImg1", "image1.png", &png(c.picture))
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

/// A paragraph in the list `num` (`w:numId`) at `level` (0 for the first).
pub fn numbered(num: u32, level: u8, text: &str) -> String {
    format!("<w:p><w:pPr>{}</w:pPr>{}</w:p>", number_properties(num, level), run(text))
}

/// The `w:numPr` of a paragraph or style in the list `num` at `level`.
pub fn number_properties(num: u32, level: u8) -> String {
    format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num}"/></w:numPr>"#)
}

/// A `w:lvl` starting at 1: its number format and text (`%1.%2`).
pub fn list_level(level: u8, format: &str, text: &str) -> String {
    format!(
        r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{}"/><w:lvlJc w:val="left"/></w:lvl>"#,
        escape(text)
    )
}

/// The lists of [`agreement`]. List 1 numbers articles (제1조), clauses
/// (1.1), and items ((a)); list 2 is the same one, its articles restarted
/// at 1; list 3 counts 가., 나.; and list 4 is a separate copy of list 1.
pub fn clause_lists() -> String {
    let articles =
        [list_level(0, "decimal", "제%1조"), list_level(1, "decimal", "%1.%2"), list_level(2, "lowerLetter", "(%3)")];
    let list = |id: u32, levels: &[String]| {
        format!(
            r#"<w:abstractNum w:abstractNumId="{id}"><w:multiLevelType w:val="multilevel"/>{}</w:abstractNum>"#,
            levels.concat()
        )
    };
    [
        list(0, &articles),
        list(1, &[list_level(0, "ganada", "%1.")]),
        list(2, &articles),
        r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#.to_owned(),
        r#"<w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride></w:num>"#.to_owned(),
        r#"<w:num w:numId="3"><w:abstractNumId w:val="1"/></w:num>"#.to_owned(),
        r#"<w:num w:numId="4"><w:abstractNumId w:val="2"/></w:num>"#.to_owned(),
    ]
    .concat()
}

/// An agreement numbered by [`clause_lists`]: its `Heading2`s are articles
/// by their style, and its table's first column counts in list 3.
pub fn agreement() -> RawDocument {
    let row = |item: &str, fee: &str| {
        format!("<w:tr><w:tc>{}</w:tc><w:tc>{}</w:tc></w:tr>", numbered(3, 0, item), paragraph(fee))
    };
    let blocks = [
        styled("Heading1", "Service agreement"),
        styled("Heading2", "Scope"),
        numbered(1, 1, "The bindery repairs the bindings of the reference collection."),
        numbered(1, 1, "The bindery returns each volume within a week."),
        styled("Heading2", "Fees"),
        numbered(1, 1, "The library pays the fees below."),
        numbered(1, 2, "Fees exclude tax."),
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{}{}</w:tbl>"#,
            row("Rebinding", "120"),
            row("Cleaning", "40")
        ),
        styled("Heading2", "기간"),
        numbered(1, 1, "이 계약의 기간은 서명한 날부터 1년으로 한다."),
    ]
    .concat();
    numbered_document(&blocks)
}

/// A document holding `blocks_xml`, with [`clause_lists`] and the basic
/// styles, `Heading2` numbering articles.
pub fn numbered_document(blocks_xml: &str) -> RawDocument {
    let outline = r#"<w:pPr><w:outlineLvl w:val="1"/>"#;
    let styles = basic_styles();
    assert!(styles.contains(outline), "Heading2 has its outline level");
    let numbered = format!(r#"<w:pPr>{}<w:outlineLvl w:val="1"/>"#, number_properties(1, 0));
    RawDocument::new(blocks_xml).styles(&styles.replace(outline, &numbered)).numbering(&clause_lists())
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

    use super::{Content, HeaderType, MACRO_DOCUMENT_TYPE, RawDocument, basic, content, notes, png, tracked};

    fn members(bytes: Vec<u8>) -> Vec<(String, String)> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        (0..zip.len())
            .map(|i| {
                let mut f = zip.by_index(i).unwrap();
                let mut bytes = Vec::new();
                f.read_to_end(&mut bytes).unwrap();
                (f.name().unwrap().into_owned(), String::from_utf8_lossy(&bytes).into_owned())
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
        for doc in [basic(), tracked(), notes(), content(&Content::default())] {
            let m = members(doc.to_bytes());
            let types = member(&m, "[Content_Types].xml");
            let rels = member(&m, "word/_rels/document.xml.rels");
            for (name, _) in m.iter().filter(|(n, _)| n.starts_with("word/") && !n.contains("_rels")) {
                let by_extension =
                    std::path::Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("png"))
                        && types.contains(r#"Extension="png""#);
                assert!(by_extension || types.contains(&format!("PartName=\"/{name}\"")), "{name} has no content type");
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
    fn images_and_the_relationships_of_parts_are_written() {
        let m = members(content(&Content::default()).to_bytes());
        let rels = member(&m, "word/_rels/document.xml.rels");
        assert!(rels.contains(r#"Id="rIdImg1""#) && rels.contains(r#"Target="media/image1.png""#), "{rels}");
        assert!(rels.contains(r#"Id="rIdH1""#) && rels.contains(r#"Target="header-rIdH1.xml""#), "{rels}");
        assert!(member(&m, "[Content_Types].xml").contains(r#"Extension="png""#));
        let doc = RawDocument::new("")
            .footnotes("")
            .image("footnotes.xml", "rIdA", "a.png", &png([1, 2, 3]))
            .linked_image("footnotes.xml", "rIdB", "http://example.invalid/b.png");
        let m = members(doc.to_bytes());
        let rels = member(&m, "word/_rels/footnotes.xml.rels");
        assert!(rels.contains(r#"Target="media/a.png""#) && rels.contains(r#"TargetMode="External""#), "{rels}");
    }

    #[test]
    fn each_image_extension_has_its_content_type() {
        let doc = RawDocument::new("").image("document.xml", "rIdA", "a.png", &png([1, 2, 3])).image(
            "document.xml",
            "rIdB",
            "photo.JPG",
            b"not really a jpeg",
        );
        let types = member(&members(doc.to_bytes()), "[Content_Types].xml");
        assert!(types.contains(r#"<Default Extension="png" ContentType="image/png"/>"#), "{types}");
        assert!(types.contains(r#"<Default Extension="jpg" ContentType="image/jpeg"/>"#), "{types}");
        let unknown = std::panic::catch_unwind(|| RawDocument::new("").image("document.xml", "rIdC", "a.xyz", b""));
        assert!(unknown.is_err());
    }

    #[test]
    fn numbered_relationship_ids_skip_the_ones_a_test_names() {
        let doc = RawDocument::new(&super::paragraph("Body"))
            .header(HeaderType::Default, &super::paragraph("H"))
            .header_part("rId1", &super::paragraph("Named"))
            .image("document.xml", "rId2", "a.png", &png([1, 2, 3]));
        let rels = member(&members(doc.to_bytes()), "word/_rels/document.xml.rels");
        let ids: Vec<&str> = rels.split(r#"Id=""#).skip(1).map(|r| &r[..r.find('"').unwrap()]).collect();
        assert_eq!(ids, ["rId3", "rId1", "rId2"]);
        // Without names, the ids are numbered as before.
        let plain = member(&members(notes().to_bytes()), "word/_rels/document.xml.rels");
        assert!(plain.contains(r#"Id="rId1" Type"#) && plain.contains(r#"Id="rId3" Type"#), "{plain}");
    }

    #[test]
    fn a_document_may_have_no_final_section() {
        let doc = RawDocument::new(&super::paragraph("Body")).no_final_section();
        assert!(!member(&members(doc.to_bytes()), "word/document.xml").contains("sectPr"));
    }

    #[test]
    fn a_png_is_one_coloured_pixel_with_valid_checksums() {
        let image = png([10, 20, 30]);
        assert!(image.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_ne!(image, png([10, 20, 31]));
        // IHDR's CRC, as any PNG reader computes it.
        assert_eq!(&image[29..33], &[0x90, 0x77, 0x53, 0xDE]);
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
