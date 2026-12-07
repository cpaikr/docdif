//! Reads a Word document into the model, resolving its tracked changes
//! into one view as it reads.
//!
//! Tracked changes, per PLAN.md "Model": in the accepted view `w:ins` and
//! `w:moveTo` are kept and `w:del` and `w:moveFrom` dropped; the rejected
//! view is the reverse. A paragraph mark removed in the view (a deleted
//! mark when accepting, an inserted one when rejecting) joins the paragraph
//! to the next one in the same container; the joined paragraph keeps the
//! later paragraph's properties (unverified: TODO.md). With no paragraph to
//! join, it is dropped if none of its text is left. Inserted and deleted
//! table rows are kept or dropped the same way, and a table left with no
//! rows is dropped. Formatting revisions are counted and otherwise ignored.
//!
//! Only the body is read into blocks. Footnotes, endnotes, comments,
//! headers, footers, pictures, and text boxes are counted for the
//! `not_compared` warning until M2 reads them.

use std::collections::BTreeMap;
use std::io::{Read, Seek};
use std::path::Path;

use super::model::{Block, Cell, Document, Location, Paragraph, Revision, RevisionKind, Row, Style, Table, View};
use crate::package::{Limits, Package};
use crate::xml::{Element, Event, Parser};
use crate::{Error, ErrorCode};

const MAIN_TYPES: [&str; 4] = [
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
    "application/vnd.ms-word.document.macroEnabled.main+xml",
    "application/vnd.ms-word.template.macroEnabledTemplate.main+xml",
];

pub fn read_path(path: &Path, view: View) -> Result<Document, Error> {
    read_path_with(path, view, &Limits::default())
}

pub fn read_path_with(path: &Path, view: View, limits: &Limits) -> Result<Document, Error> {
    read_package(Package::open(path, limits)?, view, limits)
}

pub fn read_bytes(bytes: Vec<u8>, view: View) -> Result<Document, Error> {
    read_bytes_with(bytes, view, &Limits::default())
}

pub fn read_bytes_with(bytes: Vec<u8>, view: View, limits: &Limits) -> Result<Document, Error> {
    read_package(Package::from_bytes(bytes, limits)?, view, limits)
}

fn not_word(what: &str) -> Error {
    Error::new(ErrorCode::UnsupportedFormat, format!("this is {what}, not a Word document"))
        .with_hint("docdif compares Word documents (.docx, .docm) with each other")
}

fn read_package<R: Read + Seek>(mut pkg: Package<R>, view: View, limits: &Limits) -> Result<Document, Error> {
    let main = pkg
        .relationships("")?
        .into_iter()
        .find(|r| r.kind == "officeDocument" && !r.external)
        .map(|r| r.target)
        .ok_or_else(|| Error::new(ErrorCode::InvalidArchive, "the package names no main document part"))?;
    let content_type = pkg.content_type(&main)?.unwrap_or_default();
    if !MAIN_TYPES.contains(&content_type.as_str()) {
        return Err(match content_type {
            t if t.contains("presentationml") || t.contains("ms-powerpoint") => not_word("a PowerPoint presentation"),
            t if t.contains("spreadsheetml") || t.contains("ms-excel") => not_word("an Excel workbook"),
            _ => not_word("an unrecognized package"),
        });
    }
    let macros = content_type.contains("macroEnabled");
    let text = pkg
        .read_text(&main)?
        .ok_or_else(|| Error::new(ErrorCode::InvalidArchive, format!("the main part {main} is missing")))?;
    let rels = pkg.relationships(&main)?;
    let part_of = |kind: &str| rels.iter().find(|r| r.kind == kind && !r.external).map(|r| r.target.clone());

    let styles = match part_of("styles") {
        Some(part) => pkg.read_text(&part)?.map(|t| read_styles(&t, &part)).transpose()?.unwrap_or_default(),
        None => Vec::new(),
    };
    let mut count = |kind: &str, element: &str| -> Result<usize, Error> {
        let Some(part) = part_of(kind) else { return Ok(0) };
        let Some(text) = pkg.read_text(&part)? else { return Ok(0) };
        count_notes(&text, &part, element)
    };
    let footnotes = count("footnotes", "footnote")?;
    let endnotes = count("endnotes", "endnote")?;
    let comments = count("comments", "comment")?;
    let headers = rels.iter().filter(|r| r.kind == "header" || r.kind == "footer").count();

    let mut reader = Reader {
        view,
        styles: &styles,
        revisions: Vec::new(),
        found: BTreeMap::new(),
        sections: 0,
        written_paragraphs: 0,
        written_tables: 0,
        at: Location::Paragraph { paragraph: 0 },
        records: 0,
        max_records: limits.max_records,
    };
    let mut parser = Parser::new(&text, &main);
    let body = reader.document(&mut parser)?;
    let pictures = reader.count("pictures");
    let found = |what: &str| reader.count_named(what);

    let mut not_compared: Vec<(&'static str, usize)> = vec![
        ("footnotes", footnotes),
        ("endnotes", endnotes),
        ("headers and footers", headers),
        ("comments", comments),
        ("pictures", pictures),
        ("text boxes", found("text boxes")),
        ("charts", found("charts")),
        ("SmartArt diagrams", found("SmartArt diagrams")),
        ("embedded objects", found("embedded objects")),
        ("macro projects", usize::from(macros && rels.iter().any(|r| r.kind == "vbaProject"))),
    ];
    not_compared.retain(|(_, n)| *n > 0);
    let (sections, revisions) = (reader.sections.max(1), reader.revisions);
    Ok(Document {
        view,
        body,
        sections,
        styles,
        revisions,
        not_compared,
        footnotes,
        endnotes,
        comments,
        pictures,
        macros,
    })
}

/// Paragraph styles, with outline levels.
fn read_styles(text: &str, part: &str) -> Result<Vec<Style>, Error> {
    let mut p = Parser::new(text, part);
    let mut out = Vec::new();
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "style" => {
                let paragraph = e.attr("type") == Some("paragraph");
                let mut style = Style {
                    id: e.attr("styleId").unwrap_or_default().to_owned(),
                    name: String::new(),
                    based_on: None,
                    outline: None,
                    default: matches!(e.attr("default"), Some("1" | "true" | "on")),
                };
                let mut depth = 1usize;
                while depth > 0 {
                    match p.next()? {
                        Event::Start(c) => {
                            depth += 1;
                            match c.name.as_str() {
                                "name" => c.attr("val").unwrap_or_default().clone_into(&mut style.name),
                                "basedOn" => style.based_on = c.attr("val").map(str::to_owned),
                                "outlineLvl" => style.outline = Some(outline_level(&c)),
                                // An earlier version's properties.
                                "pPrChange" | "rPrChange" => {
                                    p.skip_element()?;
                                    depth -= 1;
                                }
                                _ => {}
                            }
                        }
                        Event::End(_) => depth -= 1,
                        Event::Text(_) => {}
                        Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, format!("{part} ends early"))),
                    }
                }
                if paragraph && !style.id.is_empty() {
                    if style.name.is_empty() {
                        style.name.clone_from(&style.id);
                    }
                    out.push(style);
                }
            }
            Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

/// `w:outlineLvl`: 0 to 8 are heading levels; 9 is body text.
fn outline_level(e: &Element) -> Option<u8> {
    e.attr("val").and_then(|v| v.parse::<u8>().ok()).filter(|l| *l < 9)
}

/// Notes or comments in their part, separators excluded.
fn count_notes(text: &str, part: &str, element: &str) -> Result<usize, Error> {
    let mut p = Parser::new(text, part);
    let mut n = 0;
    loop {
        match p.next()? {
            Event::Start(e) if e.name == element => {
                if e.attr("type").is_none_or(|t| t == "normal") {
                    n += 1;
                }
                p.skip_element()?;
            }
            Event::Eof => return Ok(n),
            _ => {}
        }
    }
}

/// A paragraph as read, before joining across removed paragraph marks.
struct Raw {
    paragraph: Paragraph,
    /// The paragraph mark is gone in this view, so the text runs on into
    /// the next paragraph.
    joins_next: bool,
}

/// Tracked changes to a paragraph mark.
#[derive(Default)]
struct Mark {
    inserted: bool,
    deleted: bool,
}

struct Reader<'s> {
    view: View,
    styles: &'s [Style],
    revisions: Vec<Revision>,
    /// Counts of what is not compared, by name.
    found: BTreeMap<&'static str, usize>,
    sections: usize,
    /// Body paragraphs and tables as written, all changes shown, for
    /// revision locations.
    written_paragraphs: usize,
    written_tables: usize,
    at: Location,
    records: usize,
    max_records: usize,
}

/// Whether content in a revision container of `kind` stays in `view`.
const fn kept(kind: RevisionKind, view: View) -> bool {
    match kind {
        RevisionKind::Insert | RevisionKind::MoveTo | RevisionKind::ParagraphInsert | RevisionKind::RowInsert => {
            matches!(view, View::Accept)
        }
        RevisionKind::Delete | RevisionKind::MoveFrom | RevisionKind::ParagraphDelete | RevisionKind::RowDelete => {
            matches!(view, View::Reject)
        }
        RevisionKind::Format => true,
    }
}

fn container_kind(name: &str) -> Option<RevisionKind> {
    match name {
        "ins" => Some(RevisionKind::Insert),
        "del" => Some(RevisionKind::Delete),
        "moveFrom" => Some(RevisionKind::MoveFrom),
        "moveTo" => Some(RevisionKind::MoveTo),
        _ => None,
    }
}

fn is_format_change(name: &str) -> bool {
    matches!(
        name,
        "rPrChange" | "pPrChange" | "tblPrChange" | "trPrChange" | "tcPrChange" | "sectPrChange" | "tblGridChange"
    )
}

impl Reader<'_> {
    fn count(&self, what: &'static str) -> usize {
        self.count_named(what)
    }

    fn count_named(&self, what: &str) -> usize {
        self.found.get(what).copied().unwrap_or(0)
    }

    fn found(&mut self, what: &'static str) {
        *self.found.entry(what).or_default() += 1;
    }

    fn record(&mut self) -> Result<(), Error> {
        self.records += 1;
        if self.records > self.max_records {
            return Err(Error::new(
                ErrorCode::InvalidArchive,
                format!(
                    "the document holds more than {} paragraphs, runs, cells, and tracked changes",
                    self.max_records
                ),
            ));
        }
        Ok(())
    }

    /// Records a tracked change; each counts against the record limit.
    fn revision(&mut self, kind: RevisionKind, e: &Element, text: String) -> Result<(), Error> {
        self.record()?;
        self.revisions.push(Revision {
            kind,
            author: e.attr("author").map(str::to_owned),
            date: e.attr("date").map(str::to_owned),
            text,
            at: self.at,
        });
        Ok(())
    }

    fn document(&mut self, p: &mut Parser<'_>) -> Result<Vec<Block>, Error> {
        loop {
            match p.next()? {
                Event::Start(e) if e.name == "body" => return self.blocks(p, true),
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part has no body")),
                _ => {}
            }
        }
    }

    /// Blocks up to the end of the element just started (the body).
    fn blocks(&mut self, p: &mut Parser<'_>, body: bool) -> Result<Vec<Block>, Error> {
        let mut out = Vec::new();
        let mut pending: Option<Paragraph> = None;
        self.blocks_into(p, body, &mut out, &mut pending)?;
        flush(&mut out, &mut pending);
        Ok(out)
    }

    /// Blocks up to the end of the element just started, into `out`;
    /// `pending` is a paragraph whose removed mark runs it on into the
    /// next paragraph.
    fn blocks_into(
        &mut self,
        p: &mut Parser<'_>,
        body: bool,
        out: &mut Vec<Block>,
        pending: &mut Option<Paragraph>,
    ) -> Result<(), Error> {
        loop {
            match p.next()? {
                Event::Start(e) => self.block(p, &e, body, out, pending)?,
                Event::End(_) => return Ok(()),
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
            }
        }
    }

    /// One block-level element just started, in the body or a cell.
    fn block(
        &mut self,
        p: &mut Parser<'_>,
        e: &Element,
        body: bool,
        out: &mut Vec<Block>,
        pending: &mut Option<Paragraph>,
    ) -> Result<(), Error> {
        match e.name.as_str() {
            "p" => {
                if body {
                    self.written_paragraphs += 1;
                    self.at = Location::Paragraph { paragraph: self.written_paragraphs };
                }
                let raw = self.paragraph(p)?;
                let mut paragraph = raw.paragraph;
                if let Some(before) = pending.take() {
                    paragraph.text.insert_str(0, &before.text);
                }
                if raw.joins_next {
                    *pending = Some(paragraph);
                } else {
                    out.push(Block::Paragraph(paragraph));
                }
            }
            "tbl" => {
                if body {
                    self.written_tables += 1;
                }
                // A table gone in this view leaves the paragraphs around it
                // adjacent, so a pending paragraph waits for the next one.
                if let Some(table) = self.table(p, body)? {
                    // A paragraph cannot run on into a table.
                    flush(out, pending);
                    out.push(Block::Table(table));
                }
            }
            // Content controls and custom XML wrap blocks.
            "sdt" | "sdtContent" | "customXml" => self.blocks_into(p, body, out, pending)?,
            "AlternateContent" => self.alternate_blocks(p, body, out, pending)?,
            "sectPr" => {
                self.sections += 1;
                self.scan_format_changes(p)?;
            }
            name if container_kind(name).is_some() => {
                // A revision container around whole paragraphs or tables.
                // Unverified (TODO.md "Verification"): no Word-saved
                // document shows one yet.
                let kind = container_kind(name).expect("checked");
                if kept(kind, self.view) {
                    self.blocks_into(p, body, out, pending)?;
                } else {
                    // Read and dropped, so locations and counts stay those
                    // of the document as written.
                    let (mut gone, mut gone_pending) = (Vec::new(), None);
                    self.blocks_into(p, body, &mut gone, &mut gone_pending)?;
                }
                self.revision(kind, e, String::new())?;
            }
            _ => p.skip_element()?,
        }
        Ok(())
    }

    /// A markup-compatibility block of blocks: its first choice only, as
    /// for inline content; the fallback is skipped.
    fn alternate_blocks(
        &mut self,
        p: &mut Parser<'_>,
        body: bool,
        out: &mut Vec<Block>,
        pending: &mut Option<Paragraph>,
    ) -> Result<(), Error> {
        let mut chose = false;
        loop {
            match p.next()? {
                Event::Start(e) if e.name == "Choice" && !chose => {
                    chose = true;
                    self.blocks_into(p, body, out, pending)?;
                }
                Event::Start(_) => p.skip_element()?,
                Event::End(_) => return Ok(()),
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
            }
        }
    }

    /// Counts formatting revisions inside the element just started.
    fn scan_format_changes(&mut self, p: &mut Parser<'_>) -> Result<(), Error> {
        let mut depth = 1usize;
        loop {
            match p.next()? {
                Event::Start(e) => {
                    if is_format_change(&e.name) {
                        self.revision(RevisionKind::Format, &e, String::new())?;
                        p.skip_element()?;
                    } else {
                        depth += 1;
                    }
                }
                Event::End(_) => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(());
                    }
                }
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
            }
        }
    }

    fn paragraph(&mut self, p: &mut Parser<'_>) -> Result<Raw, Error> {
        self.record()?;
        let mut paragraph = Paragraph::default();
        // Some(None): the paragraph itself says body text (level 9).
        let mut own_outline: Option<Option<u8>> = None;
        let mut mark = Mark::default();
        let mut text = String::new();
        loop {
            match p.next()? {
                Event::Start(e) if e.name == "pPr" => {
                    self.paragraph_properties(p, &mut paragraph, &mut own_outline, &mut mark)?;
                }
                Event::Start(e) => self.inline(p, &e, true, &mut text, &mut Vec::new())?,
                Event::End(_) => break,
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
            }
        }
        paragraph.text = text;
        paragraph.outline = own_outline.unwrap_or_else(|| self.style_outline(paragraph.style.as_deref()));
        let joins_next = match self.view {
            View::Accept => mark.deleted,
            View::Reject => mark.inserted,
        };
        Ok(Raw { paragraph, joins_next })
    }

    /// The outline level a paragraph takes from its style chain, or the
    /// default paragraph style's.
    fn style_outline(&self, id: Option<&str>) -> Option<u8> {
        let mut style = match id {
            Some(id) => self.styles.iter().find(|s| s.id == id),
            None => self.styles.iter().find(|s| s.default),
        };
        for _ in 0..16 {
            let s = style?;
            // An explicit level, body text (9) included, ends the lookup.
            if let Some(level) = s.outline {
                return level;
            }
            if let Some(level) = s.name.strip_prefix("heading ").and_then(|n| n.parse::<u8>().ok()) {
                return (1..=9).contains(&level).then(|| level - 1);
            }
            style = s.based_on.as_deref().and_then(|b| self.styles.iter().find(|x| x.id == b));
        }
        None
    }

    #[allow(clippy::option_option, reason = "unset, set to body text (`Some(None)`), or set to a level")]
    fn paragraph_properties(
        &mut self,
        p: &mut Parser<'_>,
        paragraph: &mut Paragraph,
        outline: &mut Option<Option<u8>>,
        mark: &mut Mark,
    ) -> Result<(), Error> {
        let mut depth = 1usize;
        let mut in_rpr = false;
        let (mut num_id, mut level) = (None, 0u8);
        loop {
            match p.next()? {
                Event::Start(e) => {
                    depth += 1;
                    match e.name.as_str() {
                        "pStyle" if depth == 2 => paragraph.style = e.attr("val").map(str::to_owned),
                        "outlineLvl" if depth == 2 => *outline = Some(outline_level(&e)),
                        "numId" => num_id = e.attr("val").map(str::to_owned),
                        "ilvl" => level = e.attr("val").and_then(|v| v.parse().ok()).unwrap_or(0),
                        "rPr" if depth == 2 => in_rpr = true,
                        "ins" | "del" | "moveFrom" | "moveTo" if in_rpr && depth == 3 => {
                            // A mark may be both inserted and deleted: it is
                            // gone in either view.
                            let kind = if matches!(e.name.as_str(), "ins" | "moveTo") {
                                mark.inserted = true;
                                RevisionKind::ParagraphInsert
                            } else {
                                mark.deleted = true;
                                RevisionKind::ParagraphDelete
                            };
                            self.revision(kind, &e, String::new())?;
                        }
                        "sectPr" => self.sections += 1,
                        name if is_format_change(name) => {
                            self.revision(RevisionKind::Format, &e, String::new())?;
                            p.skip_element()?;
                            depth -= 1;
                        }
                        _ => {}
                    }
                }
                Event::End(name) => {
                    depth -= 1;
                    if name == "rPr" && depth == 1 {
                        in_rpr = false;
                    }
                    if depth == 0 {
                        break;
                    }
                }
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
            }
        }
        // numId 0 removes numbering.
        paragraph.numbering = num_id.filter(|id| id != "0").map(|id| (id, level));
        Ok(())
    }

    /// Paragraph content: runs, revision containers, hyperlinks, fields,
    /// content controls, and equations. `keep` says whether the content
    /// stays in this view; `text` receives what stays, and each open
    /// revision container in `open` everything, kept or not.
    ///
    /// Only the outermost container of each kind is open and records a
    /// change: one nested in a container of its own kind adds nothing, so
    /// deep nesting cannot copy the same text level after level.
    fn inline(
        &mut self,
        p: &mut Parser<'_>,
        e: &Element,
        keep: bool,
        text: &mut String,
        open: &mut Vec<(RevisionKind, String)>,
    ) -> Result<(), Error> {
        match e.name.as_str() {
            "r" => {
                self.record()?;
                let run = self.run(p, keep)?;
                if keep {
                    text.push_str(&run);
                }
                for (_, r) in open.iter_mut() {
                    r.push_str(&run);
                }
            }
            name if container_kind(name).is_some() => {
                let kind = container_kind(name).expect("checked");
                let stays = keep && kept(kind, self.view);
                if open.iter().any(|(k, _)| *k == kind) {
                    self.inline_children(p, stays, text, open)?;
                } else {
                    open.push((kind, String::new()));
                    self.inline_children(p, stays, text, open)?;
                    let (_, inner) = open.pop().expect("pushed above");
                    self.revision(kind, e, inner)?;
                }
            }
            "pPr" | "sdtPr" | "sdtEndPr" | "Fallback" | "rPr" | "ctrlPr" => p.skip_element()?,
            "oMath" => {
                self.found("equations");
                self.inline_children(p, keep, text, open)?;
            }
            // Hyperlinks, simple fields, smart tags, custom XML, content
            // controls, bidirectional runs, equations' structure, and the
            // first choice of markup-compatibility blocks hold runs.
            _ => self.inline_children(p, keep, text, open)?,
        }
        Ok(())
    }

    fn inline_children(
        &mut self,
        p: &mut Parser<'_>,
        keep: bool,
        text: &mut String,
        open: &mut Vec<(RevisionKind, String)>,
    ) -> Result<(), Error> {
        let mut chose = false;
        loop {
            match p.next()? {
                Event::Start(e) => {
                    // Of a markup-compatibility block, only the first choice.
                    if e.name == "Choice" && chose {
                        p.skip_element()?;
                        continue;
                    }
                    if e.name == "Choice" {
                        chose = true;
                    }
                    self.inline(p, &e, keep, text, open)?;
                }
                Event::End(_) => return Ok(()),
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
            }
        }
    }

    /// A run's text, all of it; objects it holds are counted when kept.
    fn run(&mut self, p: &mut Parser<'_>, keep: bool) -> Result<String, Error> {
        let mut out = String::new();
        let mut chose = false;
        let mut depth = 1usize;
        loop {
            match p.next()? {
                Event::Start(e) => match e.name.as_str() {
                    "t" | "delText" => out.push_str(&p.text_until_end(&[])?),
                    "tab" | "ptab" => {
                        out.push('\t');
                        p.skip_element()?;
                    }
                    "br" => {
                        // Page and column breaks end no line of text.
                        if e.attr("type").is_none_or(|t| t == "textWrapping") {
                            out.push('\n');
                        }
                        p.skip_element()?;
                    }
                    "cr" => {
                        out.push('\n');
                        p.skip_element()?;
                    }
                    "noBreakHyphen" => {
                        out.push('-');
                        p.skip_element()?;
                    }
                    "rPr" => self.scan_format_changes(p)?,
                    "drawing" | "pict" | "object" => {
                        let names = descendant_names(p)?;
                        if keep {
                            self.objects(&e.name, &names);
                        }
                    }
                    // Markup compatibility: the first choice only.
                    "AlternateContent" => depth += 1,
                    "Choice" if !chose => {
                        chose = true;
                        depth += 1;
                    }
                    _ => p.skip_element()?,
                },
                Event::End(_) => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                }
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
            }
        }
    }

    /// Counts what a drawing, VML picture, or embedded object holds.
    fn objects(&mut self, element: &str, names: &[String]) {
        let has = |n: &str| names.iter().any(|x| x == n);
        if element == "object" || has("OLEObject") {
            self.found("embedded objects");
        } else if has("txbxContent") {
            self.found("text boxes");
        } else if has("chart") {
            self.found("charts");
        } else if has("relIds") {
            self.found("SmartArt diagrams");
        } else if has("pic") || has("imagedata") {
            self.found("pictures");
        }
    }

    /// A table, or `None` when tracked row changes remove every row in
    /// this view.
    fn table(&mut self, p: &mut Parser<'_>, body: bool) -> Result<Option<Table>, Error> {
        let mut table = Table::default();
        let table_index = self.written_tables;
        let mut written_rows = 0;
        let mut columns = None;
        loop {
            match p.next()? {
                Event::Start(e) => match e.name.as_str() {
                    "tr" => {
                        written_rows += 1;
                        if let Some(row) = self.row(p, body, columns, table_index, written_rows)? {
                            table.rows.push(row);
                        }
                    }
                    "tblPr" => self.scan_format_changes(p)?,
                    "tblGrid" => columns = Some(self.grid_columns(p)?).filter(|n| *n > 0),
                    // Content controls and custom XML may wrap rows; read
                    // them as rows of this table.
                    "sdt" | "sdtContent" | "customXml" => {}
                    _ => p.skip_element()?,
                },
                Event::End(name) => {
                    if name == "tbl" {
                        let gone = written_rows > 0 && table.rows.is_empty();
                        return Ok((!gone).then_some(table));
                    }
                }
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
            }
        }
    }

    /// The grid columns of `w:tblGrid` (just started); formatting
    /// revisions in it are counted.
    fn grid_columns(&mut self, p: &mut Parser<'_>) -> Result<u32, Error> {
        let mut columns = 0u32;
        let mut depth = 1usize;
        loop {
            match p.next()? {
                Event::Start(e) => {
                    if is_format_change(&e.name) {
                        self.revision(RevisionKind::Format, &e, String::new())?;
                        p.skip_element()?;
                        continue;
                    }
                    if depth == 1 && e.name == "gridCol" {
                        columns = columns.saturating_add(1);
                    }
                    depth += 1;
                }
                Event::End(_) => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(columns);
                    }
                }
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
            }
        }
    }

    /// A row, or `None` when it is gone in this view. `columns` is the
    /// table's grid width when it has a `w:tblGrid`.
    fn row(
        &mut self,
        p: &mut Parser<'_>,
        body: bool,
        columns: Option<u32>,
        table: usize,
        row: usize,
    ) -> Result<Option<Row>, Error> {
        let mut out = Row::default();
        let mut keep = true;
        let mut column = 0;
        // The grid column the next cell starts in.
        let mut at = 0u32;
        loop {
            match p.next()? {
                Event::Start(e) => match e.name.as_str() {
                    "trPr" => {
                        let mut depth = 1usize;
                        while depth > 0 {
                            match p.next()? {
                                Event::Start(c) => {
                                    let kind = match c.name.as_str() {
                                        "ins" => Some(RevisionKind::RowInsert),
                                        "del" => Some(RevisionKind::RowDelete),
                                        _ => None,
                                    };
                                    if c.name == "gridBefore" {
                                        out.before = grid_count(&c).min(room(columns, 0));
                                        at = out.before;
                                    }
                                    if let Some(kind) = kind {
                                        if body {
                                            self.at = Location::Table { table, row, column: None };
                                        }
                                        self.revision(kind, &c, String::new())?;
                                        keep &= kept(kind, self.view);
                                    } else if is_format_change(&c.name) {
                                        self.revision(RevisionKind::Format, &c, String::new())?;
                                        p.skip_element()?;
                                        continue;
                                    }
                                    depth += 1;
                                }
                                Event::End(_) => depth -= 1,
                                Event::Text(_) => {}
                                Event::Eof => {
                                    return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early"));
                                }
                            }
                        }
                    }
                    "tc" => {
                        column += 1;
                        if body {
                            self.at = Location::Table { table, row, column: Some(column) };
                        }
                        if let Some(mut cell) = self.cell(p)? {
                            cell.span = cell.span.min(room(columns, at));
                            at = at.saturating_add(cell.span);
                            out.cells.push(cell);
                        }
                    }
                    "sdt" | "sdtContent" | "customXml" => {}
                    _ => p.skip_element()?,
                },
                Event::End(name) => {
                    if name == "tr" {
                        return Ok(keep.then_some(out));
                    }
                }
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
            }
        }
    }

    /// A cell, or `None` when a tracked cell insertion or deletion removes
    /// it in this view.
    fn cell(&mut self, p: &mut Parser<'_>) -> Result<Option<Cell>, Error> {
        self.record()?;
        let mut cell = Cell { span: 1, ..Cell::default() };
        let mut keep = true;
        let mut blocks = Vec::new();
        let mut pending = None;
        loop {
            match p.next()? {
                Event::Start(e) if e.name == "tcPr" => {
                    let mut depth = 1usize;
                    while depth > 0 {
                        match p.next()? {
                            Event::Start(c) => {
                                match c.name.as_str() {
                                    "gridSpan" => {
                                        cell.span = grid_count(&c).max(1);
                                    }
                                    "vMerge" => cell.merged_up = c.attr("val").is_none_or(|v| v == "continue"),
                                    "cellIns" | "cellDel" => {
                                        let kind = if c.name == "cellIns" {
                                            RevisionKind::Insert
                                        } else {
                                            RevisionKind::Delete
                                        };
                                        self.revision(kind, &c, String::new())?;
                                        keep &= kept(kind, self.view);
                                    }
                                    name if is_format_change(name) => {
                                        self.revision(RevisionKind::Format, &c, String::new())?;
                                        p.skip_element()?;
                                        continue;
                                    }
                                    _ => {}
                                }
                                depth += 1;
                            }
                            Event::End(_) => depth -= 1,
                            Event::Text(_) => {}
                            Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
                        }
                    }
                }
                Event::Start(e) => {
                    self.block(p, &e, false, &mut blocks, &mut pending)?;
                }
                Event::End(_) => {
                    flush(&mut blocks, &mut pending);
                    cell.blocks = blocks;
                    return Ok(keep.then_some(cell));
                }
                Event::Text(_) => {}
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
            }
        }
    }
}

/// Word's most grid columns in a table.
const MAX_COLUMNS: u32 = 63;

/// A count of grid columns (`w:gridSpan`, `w:gridBefore`); 0 when absent
/// or unreadable.
fn grid_count(e: &Element) -> u32 {
    e.attr("val").and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// The grid columns left from column `at` (0-based): those of the
/// table's grid when it has one, else Word's maximum; never less than one
/// for a cell that is there.
fn room(columns: Option<u32>, at: u32) -> u32 {
    columns.map_or(MAX_COLUMNS, |n| n.saturating_sub(at).min(MAX_COLUMNS)).max(1)
}

/// Ends a container whose pending paragraph found no paragraph to run on
/// into (its next block is a table, or there is none). Word removes the
/// paragraph when none of its text is left in this view and otherwise
/// keeps the text (unverified: TODO.md).
fn flush(out: &mut Vec<Block>, pending: &mut Option<Paragraph>) {
    if let Some(rest) = pending.take().filter(|p| !p.text.is_empty()) {
        out.push(Block::Paragraph(rest));
    }
}

/// The local names of every element inside the element just started.
fn descendant_names(p: &mut Parser<'_>) -> Result<Vec<String>, Error> {
    let mut names = Vec::new();
    let mut depth = 1usize;
    loop {
        match p.next()? {
            Event::Start(e) => {
                depth += 1;
                names.push(e.name);
            }
            Event::End(_) => {
                depth -= 1;
                if depth == 0 {
                    return Ok(names);
                }
            }
            Event::Text(_) => {}
            Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "the main part ends early")),
        }
    }
}
