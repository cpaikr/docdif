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
//! rows is dropped. Formatting revisions are counted and otherwise ignored,
//! but for a paragraph's style and numbering (below).
//!
//! Stories: the body, then the header and footer parts the sections name,
//! then footnotes and endnotes (separators skipped), each read with the
//! same rules. A text box (`w:txbxContent`) is a story of its own, hung
//! off the paragraph anchoring it and not part of that paragraph's text.
//! Of a markup-compatibility block (`mc:AlternateContent`) only the first
//! choice is read, and the fallback only when there is no choice: Word
//! writes a text box as a DrawingML choice with a VML fallback (TODO.md
//! "Verification").
//!
//! Fields: an instruction is not text; a result is, as Word saved it. The
//! results of [`COMPUTED_FIELDS`] are recorded as computed ranges of the
//! paragraph's text, so comparison sees their instruction instead
//! ([`Paragraph::content`]). A field may span paragraphs (a table of
//! contents does), so its state lives with the story, not the paragraph.
//! A field's structure (begin, separate, end) is read as written in both
//! views, so an end in content dropped in this view still ends it; the
//! field is in this view when its begin is kept (not in a run or a
//! block-level container dropped in it). A field nested in another
//! field's instruction (`{ = { NUMPAGES } - 1 }`) is part of that
//! instruction: its result is not text and it is not a field of its own,
//! and a computed one makes the outer field computed. A field that never
//! ends in its story is not a field: the story is read again with its
//! begin ignored, so it cannot hide or mark as computed all that follows;
//! so is a complex field begun in a `w:fldSimple` and not ended there.
//!
//! Numbering: a paragraph's list and level come from its properties or its
//! style's as it is read, and its label once every story is
//! ([`super::numbering`]). In the rejected view a paragraph with a tracked
//! change to its properties (`w:pPrChange`) takes its style, outline level,
//! and numbering from the properties before the change, as Word does.
//!
//! Pictures are identified by a hash of their image part's bytes, through
//! the relationship their `a:blip` (or VML `v:imagedata`) names; a linked
//! picture by its target. An image part is read only for a picture kept in
//! the view, so an image nothing shows cannot fail a read. Charts,
//! `SmartArt`, embedded objects, other shapes, and comments are counted for
//! the `not_compared` warning.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::{Read, Seek};
use std::path::Path;

use super::model::{
    self, Block, Cell, Document, Field, HeaderType, Image, ImagePart, Location, Note, NoteKind, NoteRef,
    NumberingProperties, Paragraph, Revision, RevisionKind, Row, Section, Story, Style, Table, TextBox, View,
    all_paragraphs,
};
use super::numbering::Definitions;
use crate::align::fnv;
use crate::package::{Limits, Package, Relationship};
use crate::xml::{Element, Event, Parser};
use crate::{Error, ErrorCode};

const MAIN_TYPES: [&str; 4] = [
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
    "application/vnd.ms-word.document.macroEnabled.main+xml",
    "application/vnd.ms-word.template.macroEnabledTemplate.main+xml",
];

/// The bytes of images a document keeps for the report, in all.
const MAX_IMAGE_BYTES: usize = 16 << 20;

/// Reads a package member's bytes by name: `None` when the package holds
/// no such member.
type Load<'s> = Box<dyn FnMut(&str) -> Result<Option<Vec<u8>>, Error> + 's>;

/// Fields whose result Word recomputes (PLAN.md "Fields"): page numbers,
/// tables of contents, cross-references, sequence numbers, style
/// references, and dates.
pub const COMPUTED_FIELDS: [&str; 13] = [
    "PAGE",
    "NUMPAGES",
    "TOC",
    "PAGEREF",
    "REF",
    "SEQ",
    "STYLEREF",
    "DATE",
    "TIME",
    "CREATEDATE",
    "SAVEDATE",
    "PRINTDATE",
    "SECTIONPAGES",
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
        Some(part) => {
            pkg.read_text(&part)?.map(|t| read_styles(&t, &part, limits.max_records)).transpose()?.unwrap_or_default()
        }
        None => Styles::default(),
    };
    let (definitions, list_records) = match part_of("numbering") {
        Some(part) => pkg
            .read_text(&part)?
            .map(|t| Definitions::read(&t, &part, limits.max_records))
            .transpose()?
            .unwrap_or_default(),
        None => Default::default(),
    };
    let even_and_odd = match part_of("settings") {
        Some(part) => pkg.read_text(&part)?.map(|t| even_and_odd_headers(&t, &part)).transpose()?.unwrap_or(false),
        None => false,
    };
    let comments = match part_of("comments") {
        Some(part) => pkg.read_text(&part)?.map(|t| count_comments(&t, &part)).transpose()?.unwrap_or(0),
        None => 0,
    };

    // The reader reads an image part only when a picture it keeps uses it,
    // so a relationship nothing uses costs nothing and cannot fail a read.
    let pkg = RefCell::new(pkg);
    let load = Box::new(|target: &str| pkg.borrow_mut().read_bytes(target));
    let mut reader = Reader::new(view, &styles, limits.max_records, load);
    reader.count(list_records)?;
    reader.style_numbers = definitions.style_numbers(&styles.paragraph, styles.numbering);
    reader.images = image_relationships(&rels);
    let body = reader.document(&mut Parser::new(&text, &main))?;

    // Headers and footers, each part read once, in the order the sections
    // first name them.
    let raw_sections = std::mem::take(&mut reader.sections);
    let final_section = reader.final_section;
    let mut sections = Vec::new();
    let (mut headers, mut footers) = (Vec::new(), Vec::new());
    let mut read_parts: HashMap<String, usize> = HashMap::new();
    for (k, raw) in raw_sections.into_iter().enumerate() {
        let mut section = raw.section;
        for (footer, slot, id) in raw.references {
            let Some(target) =
                rels.iter().find(|r| r.id == id && !r.external && r.kind == if footer { "footer" } else { "header" })
            else {
                continue;
            };
            let key = format!("{footer}:{}", target.target);
            let index = if let Some(&index) = read_parts.get(&key) {
                index
            } else {
                let Some(text) = pkg.borrow_mut().read_text(&target.target)? else { continue };
                reader.images = image_relationships(&pkg.borrow_mut().relationships(&target.target)?);
                let at = if footer {
                    Location::Footer { section: k + 1, slot }
                } else {
                    Location::Header { section: k + 1, slot }
                };
                let blocks = reader.part(&mut Parser::new(&text, &target.target), at)?;
                let list = if footer { &mut footers } else { &mut headers };
                list.push(Story { blocks });
                read_parts.insert(key, list.len() - 1);
                list.len() - 1
            };
            if footer {
                section.footers.set(slot, index);
            } else {
                section.headers.set(slot, index);
            }
        }
        sections.push(section);
    }
    // A body without its own section properties (Word always writes them)
    // still ends a section: the last, in default page setup.
    if !final_section {
        sections.push(Section { columns: 1, ..Section::default() });
    }

    let mut notes = |kind: NoteKind| -> Result<Vec<Note>, Error> {
        let rel = if kind == NoteKind::Footnote { "footnotes" } else { "endnotes" };
        let Some(part) = part_of(rel) else { return Ok(Vec::new()) };
        let Some(text) = pkg.borrow_mut().read_text(&part)? else { return Ok(Vec::new()) };
        reader.images = image_relationships(&pkg.borrow_mut().relationships(&part)?);
        reader.notes(&mut Parser::new(&text, &part), kind)
    };
    let footnotes = notes(NoteKind::Footnote)?;
    let endnotes = notes(NoteKind::Endnote)?;
    let (footnotes, endnotes) = referenced_notes(&body, headers.iter().chain(&footers), footnotes, endnotes);

    let found = |what: &str| reader.count_named(what);
    let mut not_compared: Vec<(&'static str, usize)> = vec![
        ("comments", comments),
        ("charts", found("charts")),
        ("SmartArt diagrams", found("SmartArt diagrams")),
        ("embedded objects", found("embedded objects")),
        ("shapes", found("shapes")),
        ("macro projects", usize::from(macros && rels.iter().any(|r| r.kind == "vbaProject"))),
    ];
    not_compared.retain(|(_, n)| *n > 0);
    let revisions = std::mem::take(&mut reader.revisions);
    let images = std::mem::take(&mut reader.image_parts);
    // The reader borrows the styles, which the document takes.
    drop(reader);
    let mut doc = Document {
        view,
        body,
        sections,
        headers,
        footers,
        even_and_odd,
        footnotes,
        endnotes,
        styles: styles.paragraph,
        revisions,
        not_compared,
        unlabelled: Vec::new(),
        comments,
        macros,
        images,
    };
    doc.unlabelled = definitions.number(&mut doc)?;
    Ok(doc)
}

/// The notes a reference in this view names: from the body (table cells
/// and text boxes included), a header or footer, or a note kept itself. A
/// note whose reference is gone in this view (deleted when accepting,
/// inserted when rejecting) is gone with it.
fn referenced_notes<'d>(
    body: &[Block],
    stories: impl Iterator<Item = &'d Story>,
    footnotes: Vec<Note>,
    endnotes: Vec<Note>,
) -> (Vec<Note>, Vec<Note>) {
    fn name<'a>(blocks: &'a [Block], named: &mut Vec<(NoteKind, &'a str)>) {
        for p in all_paragraphs(blocks) {
            named.extend(p.notes.iter().map(|r| (r.kind, r.id.as_str())));
        }
    }
    let [kept_footnotes, kept_endnotes] = {
        let notes = [&footnotes, &endnotes];
        let slot = |kind| usize::from(kind == NoteKind::Endnote);
        let mut by_id: HashMap<(NoteKind, &str), Vec<usize>> = HashMap::new();
        for (kind, list) in [NoteKind::Footnote, NoteKind::Endnote].into_iter().zip(notes) {
            for (k, note) in list.iter().enumerate() {
                by_id.entry((kind, note.id.as_str())).or_default().push(k);
            }
        }
        let mut waiting = Vec::new();
        name(body, &mut waiting);
        for story in stories {
            name(&story.blocks, &mut waiting);
        }
        // A kept note's references keep notes too.
        let mut kept = notes.map(|list| vec![false; list.len()]);
        while let Some((kind, id)) = waiting.pop() {
            for &k in &by_id.remove(&(kind, id)).unwrap_or_default() {
                kept[slot(kind)][k] = true;
                name(&notes[slot(kind)][k].blocks, &mut waiting);
            }
        }
        kept
    };
    let keep =
        |list: Vec<Note>, kept: Vec<bool>| list.into_iter().zip(kept).filter(|(_, k)| *k).map(|(n, _)| n).collect();
    (keep(footnotes, kept_footnotes), keep(endnotes, kept_endnotes))
}

/// The image relationships of one part, by relationship id: the target,
/// and whether it is external (a linked picture).
fn image_relationships(rels: &[Relationship]) -> HashMap<String, (String, bool)> {
    rels.iter().filter(|r| r.kind == "image").map(|r| (r.id.clone(), (r.target.clone(), r.external))).collect()
}

/// `w:evenAndOddHeaders` in the settings part.
fn even_and_odd_headers(text: &str, part: &str) -> Result<bool, Error> {
    let mut p = Parser::new(text, part);
    let mut on = false;
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "evenAndOddHeaders" => on = is_on(&e),
            Event::Eof => return Ok(on),
            _ => {}
        }
    }
}

/// An on/off property: on unless its value says off.
pub(super) fn is_on(e: &Element) -> bool {
    !matches!(e.attr("val"), Some("0" | "false" | "off"))
}

/// The error for a document holding more than `max` records.
fn too_many(max: usize) -> Error {
    Error::new(
        ErrorCode::InvalidArchive,
        format!(
            "the document holds more than {max} styles, lists, paragraphs, runs, tables, rows, cells, and tracked \
             changes"
        ),
    )
}

/// The styles part.
#[derive(Default)]
struct Styles {
    /// The paragraph styles, with outline levels and numbering.
    paragraph: Vec<Style>,
    /// Whether each character style hides text: `None` when neither it nor
    /// a style it is based on says.
    character: HashMap<String, Option<bool>>,
    /// The document defaults' numbering (`w:pPrDefault`) and hidden text
    /// (`w:rPrDefault`).
    numbering: NumberingProperties,
    hidden: bool,
    /// The paragraph and character styles read, those of one id each.
    read: usize,
}

/// How many styles a chain of `w:basedOn` is followed through for hidden
/// text.
const MAX_BASES: usize = 64;

/// Whether each style in `styles` hides text, itself or through those it is
/// based on.
fn hides(styles: &[Style]) -> HashMap<String, Option<bool>> {
    // The first style of an id, as elsewhere.
    let by_id: HashMap<&str, &Style> = styles.iter().rev().map(|s| (s.id.as_str(), s)).collect();
    let hidden = |s: &Style| {
        let chain = std::iter::successors(Some(s), |s| by_id.get(s.based_on.as_deref()?).copied());
        chain.take(MAX_BASES).find_map(|s| s.hidden)
    };
    by_id.iter().map(|(id, s)| ((*id).to_owned(), hidden(s))).collect()
}

/// Reads the styles part; each style docdif uses is one of the document's
/// `max_records`.
fn read_styles(text: &str, part: &str, max_records: usize) -> Result<Styles, Error> {
    let mut p = Parser::new(text, part);
    let mut out = Styles::default();
    let mut character = Vec::new();
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "docDefaults" => {
                let mut depth = 1usize;
                while depth > 0 {
                    match p.next()? {
                        Event::Start(c) => {
                            depth += 1;
                            match c.name.as_str() {
                                "numId" | "ilvl" => out.numbering.read(&c),
                                "vanish" => out.hidden = is_on(&c),
                                _ => {}
                            }
                        }
                        Event::End(_) => depth -= 1,
                        Event::Text(_) => {}
                        Event::Eof => return Err(ends_early()),
                    }
                }
            }
            Event::Start(e) if e.name == "style" => {
                let kind = e.attr("type").unwrap_or_default().to_owned();
                let mut style = Style {
                    id: e.attr("styleId").unwrap_or_default().to_owned(),
                    name: String::new(),
                    based_on: None,
                    outline: None,
                    numbering: NumberingProperties::default(),
                    hidden: None,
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
                                "numId" | "ilvl" => style.numbering.read(&c),
                                "vanish" => style.hidden = Some(is_on(&c)),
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
                let kept = match kind.as_str() {
                    "paragraph" => Some(&mut out.paragraph),
                    "character" => Some(&mut character),
                    _ => None,
                };
                if let Some(kept) = kept.filter(|_| !style.id.is_empty()) {
                    if style.name.is_empty() {
                        style.name.clone_from(&style.id);
                    }
                    kept.push(style);
                    out.read += 1;
                    if out.read > max_records {
                        return Err(too_many(max_records));
                    }
                }
            }
            Event::Eof => {
                out.character = hides(&character);
                return Ok(out);
            }
            _ => {}
        }
    }
}

/// `w:outlineLvl`: 0 to 8 are heading levels; 9 is body text.
fn outline_level(e: &Element) -> Option<u8> {
    e.attr("val").and_then(|v| v.parse::<u8>().ok()).filter(|l| *l < 9)
}

/// Comments in their part.
fn count_comments(text: &str, part: &str) -> Result<usize, Error> {
    let mut p = Parser::new(text, part);
    let mut n = 0;
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "comment" => {
                n += 1;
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

/// Tracked changes to a paragraph mark, and the section it ends.
#[derive(Default)]
struct Mark {
    inserted: bool,
    deleted: bool,
    look: Look,
    section: Option<RawSection>,
}

/// What a run's or paragraph mark's own properties say of hidden text, and
/// of the formatting the report draws.
#[derive(Default, Clone, Copy)]
struct Look {
    /// `w:vanish`.
    direct: Option<bool>,
    /// That of its character style (`w:rStyle`).
    character: Option<bool>,
    drawn: model::Look,
}

/// The properties of a paragraph docdif reads (`w:pPr`), its own only.
#[derive(Default)]
struct Properties {
    style: Option<String>,
    /// `Some(None)` when the paragraph itself says body text (level 9).
    #[allow(clippy::option_option, reason = "unset, set to body text, or set to a level")]
    outline: Option<Option<u8>>,
    numbering: NumberingProperties,
    /// `w:ind`'s left (or start) indent, in twentieths of a point.
    indent: i32,
}

impl Properties {
    /// Reads an element `depth` deep in the `w:pPr`, its children at 1.
    fn read(&mut self, e: &Element, depth: usize) {
        match e.name.as_str() {
            "pStyle" if depth == 1 => self.style = e.attr("val").map(str::to_owned),
            "outlineLvl" if depth == 1 => self.outline = Some(outline_level(e)),
            "numId" | "ilvl" if depth == 2 => self.numbering.read(e),
            "ind" if depth == 1 => {
                let left = e.attr("left").or_else(|| e.attr("start"));
                self.indent = left.and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            _ => {}
        }
    }
}

/// A section's properties as read, with its header and footer references
/// as `(footer, slot, relationship id)`.
struct RawSection {
    section: Section,
    references: Vec<(bool, HeaderType, String)>,
}

/// A field being read.
#[derive(Default)]
struct OpenField {
    /// The begin's index among the story's `w:fldChar` begins; `None` for a
    /// `w:fldSimple`, which always ends.
    ordinal: Option<usize>,
    /// The begin is kept in this view: the field is there.
    kept: bool,
    instruction: String,
    /// A computed field ended inside the instruction.
    holds_computed: bool,
    part: Part,
}

/// Which part of a field is being read.
#[derive(Default, Clone, Copy)]
enum Part {
    #[default]
    Instruction,
    /// Past `separate`; `computed` when the field is one of
    /// [`COMPUTED_FIELDS`] or holds one.
    Result { computed: bool },
}

impl OpenField {
    const fn in_result(&self) -> bool {
        matches!(self.part, Part::Result { .. })
    }

    /// In this view and inside its computed result.
    const fn in_computed_result(&self) -> bool {
        self.kept && matches!(self.part, Part::Result { computed: true })
    }
}

/// The fields open in a story, innermost last, with how many are in their
/// instruction and how many in a computed result kept as they open,
/// separate, and close: field markers are sibling runs, so the stack may be
/// deep, and text must not scan it.
#[derive(Default)]
struct Fields {
    open: Vec<OpenField>,
    in_instruction: usize,
    in_computed: usize,
}

impl Fields {
    fn count(&mut self, f: &OpenField, add: bool) {
        let (instruction, computed) = (usize::from(!f.in_result()), usize::from(f.in_computed_result()));
        if add {
            self.in_instruction += instruction;
            self.in_computed += computed;
        } else {
            self.in_instruction -= instruction;
            self.in_computed -= computed;
        }
    }

    fn push(&mut self, f: OpenField) {
        self.count(&f, true);
        self.open.push(f);
    }

    fn pop(&mut self) -> Option<OpenField> {
        let f = self.open.pop()?;
        self.count(&f, false);
        Some(f)
    }

    fn len(&self) -> usize {
        self.open.len()
    }

    fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// The innermost field, to add to its instruction; its part changes
    /// only through [`Fields::separate`].
    fn last_mut(&mut self) -> Option<&mut OpenField> {
        self.open.last_mut()
    }

    /// The innermost field's result starts.
    fn separate(&mut self, computed: bool) {
        let Some(mut f) = self.pop() else { return };
        f.part = Part::Result { computed };
        self.push(f);
    }

    /// Text here is inside a field's instruction: not text.
    const fn hidden(&self) -> bool {
        self.in_instruction > 0
    }

    /// Text here is shown as text and not computed: no open field is in its
    /// instruction or in a computed result.
    const fn shows(&self) -> bool {
        self.in_instruction == 0 && self.in_computed == 0
    }

    fn ordinals(&self) -> impl Iterator<Item = usize> + '_ {
        self.open.iter().filter_map(|f| f.ordinal)
    }
}

/// What reading a story changes in the reader, to read it again.
struct Checkpoint<'a> {
    parser: Parser<'a>,
    revisions: usize,
    found: BTreeMap<&'static str, usize>,
    sections: usize,
    written_sections: usize,
    final_section: bool,
    written_paragraphs: usize,
    written_tables: usize,
    at: Location,
    awaiting: Vec<usize>,
    records: usize,
    stories: usize,
}

/// What a drawing, VML picture, or embedded object holds.
#[derive(Default)]
struct Found {
    /// The relationship ids pictures name, resolved only when kept.
    pictures: Vec<Option<String>>,
    text_boxes: Vec<TextBox>,
    chart: bool,
    smart_art: bool,
    ole: bool,
}

/// The error for a part that ends inside an element.
pub(super) fn ends_early() -> Error {
    Error::new(ErrorCode::InvalidXml, "a document part ends early")
}

struct Reader<'s> {
    view: View,
    styles: &'s Styles,
    /// The numbering each paragraph style gives, by id.
    style_numbers: HashMap<String, NumberingProperties>,
    /// The style of a paragraph that names none.
    default_style: Option<&'s str>,
    /// Whether each paragraph style hides text, by id.
    style_hidden: HashMap<String, Option<bool>>,
    /// That of the style of the paragraph being read.
    paragraph_hidden: Option<bool>,
    /// Bytes of hidden text (`w:vanish`) kept so far in the paragraph being
    /// read.
    hidden: usize,
    revisions: Vec<Revision>,
    /// Counts of what is not compared, by name.
    found: BTreeMap<&'static str, usize>,
    sections: Vec<RawSection>,
    /// Body paragraphs and tables as written, all changes shown, for
    /// revision locations.
    written_paragraphs: usize,
    written_tables: usize,
    /// Where a revision read now is: the body paragraph, table, row, cell,
    /// or section being read, or the note, header, or footer.
    at: Location,
    /// Revisions, by index, around whole blocks: each is placed at the
    /// first body block it holds, once that block starts.
    awaiting: Vec<usize>,
    records: usize,
    max_records: usize,
    /// The fields open in the story being read, innermost last.
    fields: Fields,
    /// `w:fldChar` begins met so far in the story being read.
    field_begins: usize,
    /// The begins, by ordinal, of the story's fields that never end,
    /// ignored on reading it again; sorted.
    ignored: Vec<usize>,
    /// Stories started, counted in document order across parts.
    stories: usize,
    /// The ignored begins of each story that has fields never ending, by
    /// its count in `stories`: a story read again inside a story read
    /// again reads once, so the cost grows with nesting depth, not
    /// exponentially.
    unterminated: HashMap<usize, Vec<usize>>,
    /// The image relationships of the part being read, by id: target and
    /// whether it is external.
    images: HashMap<String, (String, bool)>,
    /// Image parts read, by target: a hash of their bytes, `None` when the
    /// package does not hold one.
    hashes: HashMap<String, Option<u64>>,
    /// The image parts read, by that hash, and how many more bytes of them
    /// may be kept.
    image_parts: BTreeMap<u64, ImagePart>,
    image_room: usize,
    /// Inside a table row or cell that is gone in this view: its pictures
    /// are not read, and take no room from those that stay.
    gone: bool,
    /// Reads a package member's bytes.
    load: Load<'s>,
    /// Sections read as written, all changes shown, for revision
    /// locations: `sections` holds only those in this view.
    written_sections: usize,
    /// The body's own section properties were read (and kept).
    final_section: bool,
    /// Reading a block-level revision container dropped in this view: its
    /// content is read as not kept.
    discarding: bool,
    /// The begins, by ordinal, of complex fields cut off by the end of the
    /// `w:fldSimple` they began in: they never end, as fields still open
    /// at the end of the story never do.
    unclosed: Vec<usize>,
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

/// A field code as compared: whitespace between words collapsed (not
/// inside a quoted argument, such as a date format), and Word's hidden
/// bookmark names (`_Toc247555706`, `_Ref12345`) cut to their prefix,
/// because Word renames them whenever it rebuilds a table of contents or a
/// cross-reference.
fn normalize_instruction(code: &str) -> String {
    field_words(code)
        .into_iter()
        .map(|word| match word.strip_prefix('_') {
            Some(rest) => {
                let name = rest.trim_end_matches(|c: char| c.is_ascii_digit());
                if name.len() < rest.len() && !name.is_empty() && name.chars().all(|c| c.is_ascii_alphabetic()) {
                    &word[..=name.len()]
                } else {
                    word
                }
            }
            None => word,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A field code's words: runs of text apart from whitespace, where a
/// quoted part (`"d MMMM  yyyy"`) is one piece with its spaces kept. An
/// unclosed quote runs to the end of the code.
fn field_words(code: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = None;
    let mut quoted = false;
    for (at, c) in code.char_indices() {
        if c == '"' {
            quoted = !quoted;
        }
        if c.is_whitespace() && !quoted {
            if let Some(from) = start.take() {
                out.push(&code[from..at]);
            }
        } else if start.is_none() {
            start = Some(at);
        }
    }
    if let Some(from) = start {
        out.push(&code[from..]);
    }
    out
}

/// Whether a field's result is computed content: its type (the first word
/// of its code) is one of [`COMPUTED_FIELDS`].
fn is_computed(instruction: &str) -> bool {
    instruction.split_whitespace().next().is_some_and(|t| COMPUTED_FIELDS.iter().any(|c| c.eq_ignore_ascii_case(t)))
}

impl<'s> Reader<'s> {
    fn new(view: View, styles: &'s Styles, max_records: usize, load: Load<'s>) -> Self {
        Reader {
            view,
            styles,
            style_numbers: HashMap::new(),
            default_style: styles.paragraph.iter().find(|s| s.default).map(|s| s.id.as_str()),
            style_hidden: hides(&styles.paragraph),
            paragraph_hidden: None,
            hidden: 0,
            revisions: Vec::new(),
            found: BTreeMap::new(),
            sections: Vec::new(),
            written_paragraphs: 0,
            written_tables: 0,
            at: Location::Paragraph { paragraph: 0 },
            awaiting: Vec::new(),
            // The styles read are records too.
            records: styles.read,
            max_records,
            fields: Fields::default(),
            field_begins: 0,
            ignored: Vec::new(),
            stories: 0,
            unterminated: HashMap::new(),
            images: HashMap::new(),
            hashes: HashMap::new(),
            image_parts: BTreeMap::new(),
            image_room: MAX_IMAGE_BYTES,
            gone: false,
            load,
            written_sections: 0,
            final_section: false,
            discarding: false,
            unclosed: Vec::new(),
        }
    }

    fn checkpoint<'a>(&self, p: &Parser<'a>) -> Checkpoint<'a> {
        Checkpoint {
            parser: p.clone(),
            revisions: self.revisions.len(),
            found: self.found.clone(),
            sections: self.sections.len(),
            written_sections: self.written_sections,
            final_section: self.final_section,
            written_paragraphs: self.written_paragraphs,
            written_tables: self.written_tables,
            at: self.at,
            awaiting: self.awaiting.clone(),
            records: self.records,
            stories: self.stories,
        }
    }

    fn restore<'a>(&mut self, p: &mut Parser<'a>, c: Checkpoint<'a>) {
        *p = c.parser;
        self.revisions.truncate(c.revisions);
        self.found = c.found;
        self.sections.truncate(c.sections);
        self.written_sections = c.written_sections;
        self.final_section = c.final_section;
        self.written_paragraphs = c.written_paragraphs;
        self.written_tables = c.written_tables;
        self.at = c.at;
        self.awaiting = c.awaiting;
        self.records = c.records;
        self.stories = c.stories;
    }

    /// Reads a story, the element just started, with `read`: its fields
    /// are its own. When a field is still open at the end, it never ended:
    /// the story is read again with its begin ignored.
    fn fielded<T>(
        &mut self,
        p: &mut Parser<'_>,
        mut read: impl FnMut(&mut Self, &mut Parser<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let story = self.stories;
        self.stories += 1;
        let known = self.unterminated.get(&story).cloned().unwrap_or_default();
        let saved = (
            std::mem::take(&mut self.fields),
            std::mem::replace(&mut self.field_begins, 0),
            std::mem::replace(&mut self.ignored, known),
            std::mem::take(&mut self.unclosed),
        );
        let start = self.checkpoint(p);
        let mut out = read(self, p);
        if out.is_ok() && (!self.fields.is_empty() || !self.unclosed.is_empty()) {
            let mut ignored = std::mem::take(&mut self.ignored);
            ignored.extend(self.fields.ordinals());
            ignored.append(&mut self.unclosed);
            ignored.sort_unstable();
            ignored.dedup();
            self.unterminated.insert(story, ignored.clone());
            self.restore(p, start);
            (self.fields, self.field_begins, self.ignored) = (Fields::default(), 0, ignored);
            self.unclosed.clear();
            out = read(self, p);
        }
        (self.fields, self.field_begins, self.ignored, self.unclosed) = saved;
        out
    }

    fn count_named(&self, what: &str) -> usize {
        self.found.get(what).copied().unwrap_or(0)
    }

    fn found(&mut self, what: &'static str) {
        *self.found.entry(what).or_default() += 1;
    }

    fn record(&mut self) -> Result<(), Error> {
        self.count(1)
    }

    /// Counts `n` records against the limit.
    fn count(&mut self, n: usize) -> Result<(), Error> {
        self.records += n;
        if self.records > self.max_records {
            return Err(too_many(self.max_records));
        }
        Ok(())
    }

    /// Records a tracked change at its start tag, so the list is in
    /// document order with an enclosing change before those it holds; each
    /// counts against the record limit. Returns its index, for text found
    /// later.
    fn revision(&mut self, kind: RevisionKind, e: &Element, text: String) -> Result<usize, Error> {
        self.record()?;
        self.revisions.push(Revision {
            kind,
            author: e.attr("author").map(str::to_owned),
            date: e.attr("date").map(str::to_owned),
            text,
            at: self.at,
        });
        Ok(self.revisions.len() - 1)
    }

    /// A body block starts at `at`: revisions read from now on are there,
    /// and so are those around it still waiting for a place.
    fn body_block(&mut self, at: Location) {
        self.at = at;
        for index in self.awaiting.drain(..) {
            self.revisions[index].at = at;
        }
    }

    /// The body of the main part: the `w:body` child of its root. The rest
    /// of the part is read too, so a part cut short after the body fails.
    fn document(&mut self, p: &mut Parser<'_>) -> Result<Vec<Block>, Error> {
        let no_body = || Error::new(ErrorCode::InvalidXml, "the main part has no body");
        loop {
            match p.next()? {
                Event::Start(_) => break,
                Event::Eof => return Err(no_body()),
                _ => {}
            }
        }
        let mut body = None;
        loop {
            match p.next()? {
                Event::Start(e) if e.name == "body" && body.is_none() => {
                    body = Some(self.fielded(p, |r, p| r.blocks(p, true))?);
                }
                Event::Start(_) => p.skip_element()?,
                Event::End(_) | Event::Text(_) => {}
                Event::Eof => return body.ok_or_else(no_body),
            }
        }
    }

    /// A header or footer part: the blocks of its root element, with
    /// revisions placed at `at`. The rest of the part is read too.
    fn part(&mut self, p: &mut Parser<'_>, at: Location) -> Result<Vec<Block>, Error> {
        loop {
            match p.next()? {
                Event::Start(_) => break,
                Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "a header or footer part is empty")),
                _ => {}
            }
        }
        let blocks = self.story(p, at)?;
        while !matches!(p.next()?, Event::Eof) {}
        Ok(blocks)
    }

    /// The notes of a footnotes or endnotes part, separators skipped.
    fn notes(&mut self, p: &mut Parser<'_>, kind: NoteKind) -> Result<Vec<Note>, Error> {
        let element = match kind {
            NoteKind::Footnote => "footnote",
            NoteKind::Endnote => "endnote",
        };
        let mut out = Vec::new();
        loop {
            match p.next()? {
                Event::Start(e) if e.name == element => {
                    // Separators and continuation notices are not notes.
                    if e.attr("type").is_none_or(|t| t == "normal") {
                        let n = out.len() + 1;
                        let at = match kind {
                            NoteKind::Footnote => Location::Footnote { footnote: n },
                            NoteKind::Endnote => Location::Endnote { endnote: n },
                        };
                        let blocks = self.story(p, at)?;
                        out.push(Note { id: e.attr("id").unwrap_or_default().to_owned(), blocks });
                    } else {
                        p.skip_element()?;
                    }
                }
                Event::Eof => return Ok(out),
                _ => {}
            }
        }
    }

    /// The blocks up to the end of the element just started, a story of
    /// their own: no field runs in or out, and revisions are at `at`.
    fn story(&mut self, p: &mut Parser<'_>, at: Location) -> Result<Vec<Block>, Error> {
        let saved = std::mem::replace(&mut self.at, at);
        let blocks = self.fielded(p, |r, p| r.blocks(p, false));
        self.at = saved;
        blocks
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
                Event::Eof => return Err(ends_early()),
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
                    self.body_block(Location::Paragraph { paragraph: self.written_paragraphs });
                }
                let raw = self.paragraph(p)?;
                // The joined text grows at its end, so a run of removed
                // marks costs its length once, not once per join.
                let paragraph = match pending.take() {
                    Some(before) => before.join(raw.paragraph),
                    None => raw.paragraph,
                };
                if raw.joins_next {
                    *pending = Some(paragraph);
                } else {
                    out.push(Block::Paragraph(paragraph));
                }
            }
            "tbl" => {
                if body {
                    self.written_tables += 1;
                    self.body_block(Location::WholeTable { table: self.written_tables });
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
                if body {
                    self.at = Location::Section { section: self.written_sections + 1 };
                    self.final_section = true;
                }
                let section = self.section_properties(p)?;
                self.sections.push(section);
            }
            name if container_kind(name).is_some() => {
                // A revision container around whole paragraphs or tables.
                // Unverified (TODO.md "Verification"): no Word-saved
                // document shows one yet.
                let kind = container_kind(name).expect("checked");
                let index = self.revision(kind, e, String::new())?;
                if body {
                    self.awaiting.push(index);
                }
                if kept(kind, self.view) {
                    self.blocks_into(p, body, out, pending)?;
                } else {
                    // Read and dropped, so locations and counts stay those
                    // of the document as written.
                    // Their content is not kept, so a field begun in them
                    // is not in this view (its markers still count).
                    let (mut gone, mut gone_pending) = (Vec::new(), None);
                    let saved =
                        (self.sections.len(), self.final_section, std::mem::replace(&mut self.discarding, true));
                    self.blocks_into(p, body, &mut gone, &mut gone_pending)?;
                    // Their section breaks go with them, so the section
                    // runs on (unverified: TODO.md "Verification").
                    self.sections.truncate(saved.0);
                    (self.final_section, self.discarding) = (saved.1, saved.2);
                }
                // An empty container stays where it began.
                self.awaiting.retain(|&i| i != index);
            }
            _ => p.skip_element()?,
        }
        Ok(())
    }

    /// A markup-compatibility block of blocks: its first choice only, or
    /// its fallback when it has no choice.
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
                Event::Start(e) if (e.name == "Choice" || e.name == "Fallback") && !chose => {
                    chose = true;
                    self.blocks_into(p, body, out, pending)?;
                }
                Event::Start(_) => p.skip_element()?,
                Event::End(_) => return Ok(()),
                Event::Text(_) => {}
                Event::Eof => return Err(ends_early()),
            }
        }
    }

    /// A section's properties (`w:sectPr`, just started). Formatting
    /// revisions in it are counted and their old properties skipped.
    fn section_properties(&mut self, p: &mut Parser<'_>) -> Result<RawSection, Error> {
        self.written_sections += 1;
        let mut section = Section { columns: 1, ..Section::default() };
        let mut references = Vec::new();
        let number = |e: &Element, name: &str| e.attr(name).and_then(|v| v.parse::<i64>().ok());
        loop {
            match p.next()? {
                Event::Start(e) => {
                    match e.name.as_str() {
                        name if is_format_change(name) => {
                            self.revision(RevisionKind::Format, &e, String::new())?;
                        }
                        "headerReference" | "footerReference" => {
                            let slot = match e.attr("type") {
                                Some("first") => HeaderType::First,
                                Some("even") => HeaderType::Even,
                                _ => HeaderType::Default,
                            };
                            if let Some(id) = e.prefixed_attr("id") {
                                references.push((e.name == "footerReference", slot, id.to_owned()));
                            }
                        }
                        "pgSz" => {
                            let size = |name| number(&e, name).and_then(|n| u32::try_from(n).ok());
                            section.page = size("w").zip(size("h"));
                            section.landscape = e.attr("orient") == Some("landscape");
                        }
                        "pgMar" => {
                            let names = ["top", "right", "bottom", "left", "header", "footer", "gutter"];
                            let value = |name| number(&e, name).and_then(|n| i32::try_from(n).ok()).unwrap_or(0);
                            section.margins = Some(names.map(value));
                        }
                        "cols" => {
                            section.columns = number(&e, "num").and_then(|n| u32::try_from(n).ok()).unwrap_or(1).max(1);
                            section.column_space = number(&e, "space").and_then(|n| u32::try_from(n).ok());
                        }
                        "titlePg" => section.title_page = is_on(&e),
                        "type" => section.start = e.attr("val").map(str::to_owned),
                        _ => {}
                    }
                    p.skip_element()?;
                }
                Event::End(_) => return Ok(RawSection { section, references }),
                Event::Text(_) => {}
                Event::Eof => return Err(ends_early()),
            }
        }
    }

    /// Reads what one of a run's properties says of hidden text and look.
    fn look(&self, e: &Element, look: &mut Look) {
        match e.name.as_str() {
            "vanish" => look.direct = Some(is_on(e)),
            "rStyle" => look.character = e.attr("val").and_then(|id| self.styles.character.get(id).copied().flatten()),
            "b" => look.drawn.bold = is_on(e),
            "i" => look.drawn.italic = is_on(e),
            "u" => look.drawn.underline = e.attr("val").is_some_and(|v| v != "none"),
            _ => {}
        }
    }

    /// Whether text of this look in the paragraph being read is hidden. A
    /// paragraph style and a character style that both hide it show it: the
    /// property toggles between them, and the document default counts only
    /// where neither says anything.
    fn is_hidden(&self, look: Look) -> bool {
        look.direct.unwrap_or_else(|| match (self.paragraph_hidden, look.character) {
            (None, None) => self.styles.hidden,
            (a, b) => (a == Some(true)) != (b == Some(true)),
        })
    }

    /// The paragraph style a paragraph takes: the one it names, or, when it
    /// names none or one that is not there, the default one.
    fn style_of<'a>(&'a self, named: Option<&'a str>) -> Option<&'a str> {
        named.filter(|id| self.style_hidden.contains_key(*id)).or(self.default_style)
    }

    /// Whether that style hides text.
    fn hidden_by_style(&self, named: Option<&str>) -> Option<bool> {
        self.style_of(named).and_then(|id| self.style_hidden.get(id).copied().flatten())
    }

    /// Counts formatting revisions inside the element just started. Returns
    /// what the properties say of hidden text, and the look the text has in
    /// this view: rejecting a formatting change brings back the old one.
    fn scan_format_changes(&mut self, p: &mut Parser<'_>) -> Result<Look, Error> {
        let mut depth = 1usize;
        let mut look = Look::default();
        let mut before = None;
        loop {
            match p.next()? {
                Event::Start(e) => {
                    if is_format_change(&e.name) {
                        self.revision(RevisionKind::Format, &e, String::new())?;
                        if e.name == "rPrChange" && self.view == View::Reject {
                            before = Some(self.old_look(p)?.drawn);
                        } else {
                            p.skip_element()?;
                        }
                    } else {
                        depth += 1;
                        self.look(&e, &mut look);
                    }
                }
                Event::End(_) => {
                    depth -= 1;
                    if depth == 0 {
                        look.drawn = before.unwrap_or(look.drawn);
                        return Ok(look);
                    }
                }
                Event::Text(_) => {}
                Event::Eof => return Err(ends_early()),
            }
        }
    }

    /// The look a `w:rPrChange` (just started) says text had.
    fn old_look(&self, p: &mut Parser<'_>) -> Result<Look, Error> {
        let mut look = Look::default();
        let mut depth = 1usize;
        while depth > 0 {
            match p.next()? {
                Event::Start(e) => {
                    self.look(&e, &mut look);
                    depth += 1;
                }
                Event::End(_) => depth -= 1,
                Event::Text(_) => {}
                Event::Eof => return Err(ends_early()),
            }
        }
        Ok(look)
    }

    fn paragraph(&mut self, p: &mut Parser<'_>) -> Result<Raw, Error> {
        self.record()?;
        let mut paragraph = Paragraph::default();
        let mut own = Properties::default();
        let mut mark = Mark::default();
        // Paragraphs nest, through text boxes.
        let hidden_around = std::mem::take(&mut self.hidden);
        let by_default = self.hidden_by_style(None);
        let paragraph_around = std::mem::replace(&mut self.paragraph_hidden, by_default);
        loop {
            match p.next()? {
                Event::Start(e) if e.name == "pPr" => {
                    self.paragraph_properties(p, &mut own, &mut mark)?;
                    self.paragraph_hidden = self.hidden_by_style(own.style.as_deref());
                }
                Event::Start(e) => self.inline(p, &e, !self.discarding, &mut paragraph, &mut Vec::new())?,
                Event::End(_) => break,
                Event::Text(_) => {}
                Event::Eof => return Err(ends_early()),
            }
        }
        // Word shows and counts no paragraph that is all hidden, its mark
        // included.
        let all_hidden =
            self.is_hidden(mark.look) && self.hidden == paragraph.text.len() && paragraph.pictures.is_empty();
        self.hidden = hidden_around;
        self.paragraph_hidden = paragraph_around;
        paragraph.style = own.style;
        paragraph.indent = own.indent;
        paragraph.outline = own.outline.unwrap_or_else(|| self.style_outline(paragraph.style.as_deref()));
        if !all_hidden {
            let inherited = self.style_of(paragraph.style.as_deref()).and_then(|id| self.style_numbers.get(id));
            paragraph.numbering = own.numbering.or(inherited.copied().unwrap_or(self.styles.numbering)).resolve();
        }
        let joins_next = match self.view {
            View::Accept => mark.deleted,
            View::Reject => mark.inserted,
        };
        // A section break goes with its paragraph mark: the section runs on
        // and takes the next one's properties, as when a section break is
        // deleted in Word (unverified: TODO.md "Verification").
        if let Some(section) = mark.section.filter(|_| !joins_next) {
            paragraph.ends_section = true;
            self.sections.push(section);
        }
        Ok(Raw { paragraph, joins_next })
    }

    /// The outline level a paragraph takes from its style chain, or the
    /// default paragraph style's.
    fn style_outline(&self, id: Option<&str>) -> Option<u8> {
        let find = |id: &str| self.styles.paragraph.iter().find(|s| s.id == id);
        let mut style = self.style_of(id).and_then(find);
        for _ in 0..16 {
            let s = style?;
            // An explicit level, body text (9) included, ends the lookup.
            if let Some(level) = s.outline {
                return level;
            }
            if let Some(level) = s.name.strip_prefix("heading ").and_then(|n| n.parse::<u8>().ok()) {
                return (1..=9).contains(&level).then(|| level - 1);
            }
            style = s.based_on.as_deref().and_then(find);
        }
        None
    }

    /// A paragraph's `w:pPr`, just started: as it is in this view.
    fn paragraph_properties(&mut self, p: &mut Parser<'_>, own: &mut Properties, mark: &mut Mark) -> Result<(), Error> {
        let mut depth = 1usize;
        let mut in_rpr = false;
        let mut before = None;
        loop {
            match p.next()? {
                Event::Start(e) => {
                    depth += 1;
                    match e.name.as_str() {
                        "rPr" if depth == 2 => in_rpr = true,
                        "vanish" | "rStyle" if in_rpr && depth == 3 => self.look(&e, &mut mark.look),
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
                        "sectPr" => {
                            mark.section = Some(self.section_properties(p)?);
                            depth -= 1;
                        }
                        "pPrChange" if self.view == View::Reject => {
                            self.revision(RevisionKind::Format, &e, String::new())?;
                            before = Some(old_properties(p)?);
                            depth -= 1;
                        }
                        name if is_format_change(name) => {
                            self.revision(RevisionKind::Format, &e, String::new())?;
                            p.skip_element()?;
                            depth -= 1;
                        }
                        _ => own.read(&e, depth - 1),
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
                Event::Eof => return Err(ends_early()),
            }
        }
        if let Some(before) = before {
            *own = before;
        }
        Ok(())
    }

    /// Paragraph content: runs, revision containers, hyperlinks, fields,
    /// content controls, and equations. `keep` says whether the content
    /// stays in this view; `para` receives what stays, and each open
    /// revision container in `open` all text, kept or not.
    ///
    /// Only the outermost container of each kind is open and records a
    /// change: one nested in a container of its own kind adds nothing, so
    /// deep nesting cannot copy the same text level after level.
    fn inline(
        &mut self,
        p: &mut Parser<'_>,
        e: &Element,
        keep: bool,
        para: &mut Paragraph,
        open: &mut Vec<(RevisionKind, String)>,
    ) -> Result<(), Error> {
        match e.name.as_str() {
            "r" => {
                self.record()?;
                let start = para.text.len();
                let look = self.run(p, keep, para, open)?;
                if self.is_hidden(look) {
                    self.hidden += para.text.len() - start;
                }
                para.emphasize(start..para.text.len(), look.drawn);
            }
            name if container_kind(name).is_some() => {
                let kind = container_kind(name).expect("checked");
                let stays = keep && kept(kind, self.view);
                if open.iter().any(|(k, _)| *k == kind) {
                    self.inline_children(p, stays, para, open)?;
                } else {
                    let index = self.revision(kind, e, String::new())?;
                    open.push((kind, String::new()));
                    self.inline_children(p, stays, para, open)?;
                    let (_, inner) = open.pop().expect("pushed above");
                    self.revisions[index].text = inner;
                }
            }
            "fldSimple" => {
                let depth = self.fields.len();
                self.fields.push(OpenField { kept: keep, ..OpenField::default() });
                self.field_code(e.attr("instr").unwrap_or_default(), keep);
                self.field_separate(para);
                self.inline_children(p, keep, para, open)?;
                // A complex field begun inside and not ended there never
                // ends: the story is read again without its begin, so it
                // hides none of the text after it.
                while self.fields.len() > depth + 1 {
                    if let Some(ordinal) = self.fields.pop().and_then(|f| f.ordinal) {
                        self.unclosed.push(ordinal);
                    }
                }
                if self.fields.len() > depth {
                    self.field_end(para);
                }
            }
            "pPr" | "sdtPr" | "sdtEndPr" | "rPr" | "ctrlPr" => p.skip_element()?,
            "oMath" => {
                self.found("equations");
                self.inline_children(p, keep, para, open)?;
            }
            // Hyperlinks, smart tags, custom XML, content controls,
            // bidirectional runs, equations' structure, and the chosen part
            // of markup-compatibility blocks hold runs.
            _ => self.inline_children(p, keep, para, open)?,
        }
        Ok(())
    }

    fn inline_children(
        &mut self,
        p: &mut Parser<'_>,
        keep: bool,
        para: &mut Paragraph,
        open: &mut Vec<(RevisionKind, String)>,
    ) -> Result<(), Error> {
        let mut chose = false;
        loop {
            match p.next()? {
                Event::Start(e) => {
                    // Of a markup-compatibility block, the first choice, or
                    // the fallback when there is no choice.
                    if e.name == "Choice" || e.name == "Fallback" {
                        if chose {
                            p.skip_element()?;
                            continue;
                        }
                        chose = true;
                    }
                    self.inline(p, &e, keep, para, open)?;
                }
                Event::End(_) => return Ok(()),
                Event::Text(_) => {}
                Event::Eof => return Err(ends_early()),
            }
        }
    }

    /// Adds text to the paragraph when kept (as a computed range inside a
    /// computed field's result), and to every open revision container.
    /// Text inside a field's instruction (a nested field's result) is not
    /// text.
    fn push_text(&self, piece: &str, keep: bool, para: &mut Paragraph, open: &mut [(RevisionKind, String)]) {
        if self.fields.hidden() {
            return;
        }
        if keep {
            let start = para.text.len();
            para.text.push_str(piece);
            if !piece.is_empty() && !self.fields.shows() {
                match para.computed.last_mut() {
                    Some(r) if r.end == start => r.end = para.text.len(),
                    _ => para.computed.push(start..para.text.len()),
                }
            }
        }
        for (_, r) in open.iter_mut() {
            r.push_str(piece);
        }
    }

    /// A `w:fldChar` begin, kept in this view or not; one of a field that
    /// never ends in this story is ignored.
    fn field_begin(&mut self, keep: bool) {
        let ordinal = self.field_begins;
        self.field_begins += 1;
        if self.ignored.binary_search(&ordinal).is_err() {
            self.fields.push(OpenField { ordinal: Some(ordinal), kept: keep, ..OpenField::default() });
        }
    }

    /// Instruction text, for the innermost field still in its instruction.
    fn field_code(&mut self, code: &str, keep: bool) {
        if let Some(f) = self.fields.last_mut().filter(|f| keep && !f.in_result()) {
            f.instruction.push_str(code);
        }
    }

    /// The innermost field's result starts here: the field is recorded in
    /// the paragraph when it is in this view and its result is shown.
    fn field_separate(&mut self, para: &mut Paragraph) {
        let Some(f) = self.fields.last_mut() else { return };
        if f.in_result() {
            return;
        }
        let instruction = normalize_instruction(&f.instruction);
        let computed = f.holds_computed || is_computed(&instruction);
        let kept = f.kept;
        // The innermost field is in its instruction: the fields around it
        // show text when it is the only one so and none is computed.
        let outer_shows = self.fields.in_instruction == 1 && self.fields.in_computed == 0;
        self.fields.separate(computed);
        if kept && outer_shows {
            para.fields.push(Field { computed, instruction, at: para.text.len() });
        }
    }

    /// The innermost field ends. One inside an enclosing field's
    /// instruction joins that instruction; one with no result is recorded
    /// here when shown.
    fn field_end(&mut self, para: &mut Paragraph) {
        let Some(f) = self.fields.pop() else { return };
        let instruction = normalize_instruction(&f.instruction);
        let computed = match f.part {
            Part::Result { computed } => computed,
            Part::Instruction => f.holds_computed || is_computed(&instruction),
        };
        match self.fields.last_mut() {
            Some(outer) if !outer.in_result() => {
                if f.kept {
                    // Writing to a String cannot fail.
                    let _ = write!(outer.instruction, " {{ {instruction} }} ");
                    outer.holds_computed |= computed;
                }
            }
            _ => {
                if !f.in_result() && f.kept && self.fields.shows() {
                    para.fields.push(Field { computed, instruction, at: para.text.len() });
                }
            }
        }
    }

    /// A run's content. Returns what its properties say of hidden text.
    fn run(
        &mut self,
        p: &mut Parser<'_>,
        keep: bool,
        para: &mut Paragraph,
        open: &mut [(RevisionKind, String)],
    ) -> Result<Look, Error> {
        let mut look = Look::default();
        let mut chose = false;
        let mut depth = 1usize;
        loop {
            match p.next()? {
                Event::Start(e) => match e.name.as_str() {
                    "t" | "delText" => {
                        let text = p.text_until_end(&[])?;
                        self.push_text(&text, keep, para, open);
                    }
                    "instrText" | "delInstrText" => {
                        let code = p.text_until_end(&[])?;
                        self.field_code(&code, keep);
                    }
                    // A field's structure as written, kept or not.
                    "fldChar" => {
                        match e.attr("fldCharType") {
                            Some("begin") => self.field_begin(keep),
                            Some("separate") => self.field_separate(para),
                            Some("end") => self.field_end(para),
                            _ => {}
                        }
                        p.skip_element()?;
                    }
                    "tab" | "ptab" => {
                        self.push_text("\t", keep, para, open);
                        p.skip_element()?;
                    }
                    "br" => {
                        // Page and column breaks end no line of text.
                        if e.attr("type").is_none_or(|t| t == "textWrapping") {
                            self.push_text("\n", keep, para, open);
                        }
                        p.skip_element()?;
                    }
                    "cr" => {
                        self.push_text("\n", keep, para, open);
                        p.skip_element()?;
                    }
                    "noBreakHyphen" => {
                        self.push_text("-", keep, para, open);
                        p.skip_element()?;
                    }
                    "footnoteReference" | "endnoteReference" => {
                        if keep {
                            let kind =
                                if e.name == "footnoteReference" { NoteKind::Footnote } else { NoteKind::Endnote };
                            para.notes.push(NoteRef { kind, id: e.attr("id").unwrap_or_default().to_owned() });
                        }
                        p.skip_element()?;
                    }
                    "rPr" => look = self.scan_format_changes(p)?,
                    "drawing" | "pict" | "object" => self.drawing(p, &e.name, keep, para)?,
                    // Markup compatibility: the first choice, or the
                    // fallback when there is no choice.
                    "AlternateContent" => {
                        chose = false;
                        depth += 1;
                    }
                    "Choice" | "Fallback" if !chose => {
                        chose = true;
                        depth += 1;
                    }
                    _ => p.skip_element()?,
                },
                Event::End(_) => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(look);
                    }
                }
                Event::Text(_) => {}
                Event::Eof => return Err(ends_early()),
            }
        }
    }

    /// A drawing, VML picture, or embedded object (`element`, just
    /// started): its pictures and text boxes hang off the paragraph when
    /// kept; charts, `SmartArt`, embedded objects, and other shapes are
    /// counted.
    fn drawing(&mut self, p: &mut Parser<'_>, element: &str, keep: bool, para: &mut Paragraph) -> Result<(), Error> {
        let mut found = Found::default();
        self.object(p, false, &mut found)?;
        if !keep || self.gone {
            return Ok(());
        }
        // An embedded object's picture is its preview, not a picture.
        if element == "object" || found.ole {
            self.found("embedded objects");
        } else if found.chart {
            self.found("charts");
        } else if found.smart_art {
            self.found("SmartArt diagrams");
        } else if found.pictures.is_empty() && found.text_boxes.is_empty() {
            self.found("shapes");
        } else {
            for id in found.pictures {
                let image = self.image(id.as_deref())?;
                para.pictures.push(image);
            }
        }
        para.text_boxes.append(&mut found.text_boxes);
        Ok(())
    }

    /// What the element just started holds; `in_pic` says it is inside a
    /// DrawingML picture (`pic:pic`), whose `a:blip` is the picture's
    /// image. A shape's picture fill is not a picture.
    fn object(&mut self, p: &mut Parser<'_>, in_pic: bool, found: &mut Found) -> Result<(), Error> {
        loop {
            match p.next()? {
                Event::Start(e) => match e.name.as_str() {
                    "txbxContent" => {
                        let at = self.at;
                        let blocks = self.story(p, at)?;
                        found.text_boxes.push(TextBox { blocks });
                    }
                    "AlternateContent" => self.alternate_object(p, in_pic, found)?,
                    "blip" if in_pic => {
                        let id = e.prefixed_attr("embed").or_else(|| e.prefixed_attr("link"));
                        found.pictures.push(id.map(str::to_owned));
                        p.skip_element()?;
                    }
                    // A VML picture.
                    "imagedata" => {
                        let id = e.prefixed_attr("id").or_else(|| e.attr("relid"));
                        found.pictures.push(id.map(str::to_owned));
                        p.skip_element()?;
                    }
                    "chart" => {
                        found.chart = true;
                        p.skip_element()?;
                    }
                    "relIds" => {
                        found.smart_art = true;
                        p.skip_element()?;
                    }
                    "OLEObject" => {
                        found.ole = true;
                        p.skip_element()?;
                    }
                    name => {
                        let in_pic = in_pic || name == "pic";
                        self.object(p, in_pic, found)?;
                    }
                },
                Event::End(_) => return Ok(()),
                Event::Text(_) => {}
                Event::Eof => return Err(ends_early()),
            }
        }
    }

    /// A markup-compatibility block in a drawing: its first choice, or its
    /// fallback when it has no choice.
    fn alternate_object(&mut self, p: &mut Parser<'_>, in_pic: bool, found: &mut Found) -> Result<(), Error> {
        let mut chose = false;
        loop {
            match p.next()? {
                Event::Start(e) if (e.name == "Choice" || e.name == "Fallback") && !chose => {
                    chose = true;
                    self.object(p, in_pic, found)?;
                }
                Event::Start(_) => p.skip_element()?,
                Event::End(_) => return Ok(()),
                Event::Text(_) => {}
                Event::Eof => return Err(ends_early()),
            }
        }
    }

    /// The image a relationship id names in the part being read; an image
    /// part is read (within the package's limits) and hashed once.
    fn image(&mut self, id: Option<&str>) -> Result<Image, Error> {
        let Some((target, external)) = id.and_then(|id| self.images.get(id)) else { return Ok(Image::Missing) };
        if *external {
            return Ok(Image::Linked(target.clone()));
        }
        let hash = if let Some(&hash) = self.hashes.get(target) {
            hash
        } else {
            let target = target.clone();
            let hash = (self.load)(&target)?.map(|bytes| {
                let hash = fnv(&[&bytes]);
                let room = &mut self.image_room;
                self.image_parts.entry(hash).or_insert_with(|| ImagePart::new(&bytes, room));
                hash
            });
            self.hashes.insert(target, hash);
            hash
        };
        Ok(hash.map_or(Image::Missing, Image::Embedded))
    }

    /// A table, or `None` when tracked row changes remove every row in
    /// this view.
    fn table(&mut self, p: &mut Parser<'_>, body: bool) -> Result<Option<Table>, Error> {
        self.record()?;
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
                    "tblPr" => {
                        self.scan_format_changes(p)?;
                    }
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
                Event::Eof => return Err(ends_early()),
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
                Event::Eof => return Err(ends_early()),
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
        self.record()?;
        if body {
            self.at = Location::Table { table, row, column: None };
        }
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
                                    return Err(ends_early());
                                }
                            }
                        }
                    }
                    "tc" => {
                        column += 1;
                        if body {
                            self.at = Location::Table { table, row, column: Some(column) };
                        }
                        let around = self.gone;
                        self.gone |= !keep;
                        let cell = self.cell(p)?;
                        self.gone = around;
                        if let Some(mut cell) = cell {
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
                Event::Eof => return Err(ends_early()),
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
                            Event::Eof => return Err(ends_early()),
                        }
                    }
                }
                Event::Start(e) => {
                    let around = self.gone;
                    self.gone |= !keep;
                    self.block(p, &e, false, &mut blocks, &mut pending)?;
                    self.gone = around;
                }
                Event::End(_) => {
                    flush(&mut blocks, &mut pending);
                    cell.blocks = blocks;
                    return Ok(keep.then_some(cell));
                }
                Event::Text(_) => {}
                Event::Eof => return Err(ends_early()),
            }
        }
    }
}

/// The properties a `w:pPrChange` (just started) says a paragraph had.
fn old_properties(p: &mut Parser<'_>) -> Result<Properties, Error> {
    let mut out = Properties::default();
    let mut depth = 0usize;
    loop {
        match p.next()? {
            // The w:pPr is at depth 0, its children at 1.
            Event::Start(e) => {
                out.read(&e, depth);
                depth += 1;
            }
            Event::End(_) if depth == 0 => return Ok(out),
            Event::End(_) => depth -= 1,
            Event::Text(_) => {}
            Event::Eof => return Err(ends_early()),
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
/// paragraph when none of its content is left in this view and otherwise
/// keeps it (unverified: TODO.md).
fn flush(out: &mut Vec<Block>, pending: &mut Option<Paragraph>) {
    if let Some(rest) = pending.take().filter(|p| !p.text.is_empty() || !p.is_blank()) {
        out.push(Block::Paragraph(rest));
    }
}

#[cfg(test)]
mod tests {
    use super::{Reader, View, normalize_instruction};
    use crate::xml::Parser;
    use crate::{Error, ErrorCode};

    fn body_of(xml: &str) -> Result<usize, Error> {
        Reader::new(View::Accept, Box::leak(Box::default()), 100, Box::new(|_| Ok(None)))
            .document(&mut Parser::new(xml, "word/document.xml"))
            .map(|b| b.len())
    }

    #[test]
    fn the_body_is_the_roots_child_and_the_rest_of_the_part_is_read() {
        let p = "<w:p><w:r><w:t>x</w:t></w:r></w:p>";
        let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
        assert_eq!(body_of(&format!("<w:document {ns}><w:body>{p}</w:body></w:document>")).unwrap(), 1);
        // Cut short after the body: the root never closes.
        let cut = body_of(&format!("<w:document {ns}><w:body>{p}</w:body>")).unwrap_err();
        assert_eq!(cut.code, ErrorCode::InvalidXml);
        // A body nested deeper is not the document's body.
        let nested = body_of(&format!("<w:document {ns}><w:x><w:body>{p}</w:body></w:x></w:document>")).unwrap_err();
        assert_eq!(nested.code, ErrorCode::InvalidXml);
    }

    #[test]
    fn spaces_inside_a_quoted_field_argument_are_kept() {
        let date = normalize_instruction;
        assert_eq!(date(r#" DATE  \@ "d MMMM yyyy" "#), r#"DATE \@ "d MMMM yyyy""#);
        assert_ne!(date(r#"DATE \@ "MMMM  d, yyyy""#), date(r#"DATE \@ "MMMM d, yyyy""#));
        assert_eq!(date(r"REF _Ref12345 \h"), r"REF _Ref \h");
        assert_eq!(date(r#"QUOTE "open  to the end"#), r#"QUOTE "open  to the end"#);
    }
}
