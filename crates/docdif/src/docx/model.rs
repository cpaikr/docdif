//! The immutable model of one Word document, read in one view of its
//! tracked changes.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

use serde::Serialize;

/// Which text of a document with tracked changes is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum View {
    /// Every tracked change accepted: what Word shows on opening (Simple
    /// Markup).
    #[default]
    Accept,
    /// Every tracked change rejected: the text before the changes.
    Reject,
}

impl View {
    pub const fn as_str(self) -> &'static str {
        match self {
            View::Accept => "accept",
            View::Reject => "reject",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub view: View,
    /// The body's paragraphs and tables, in order.
    pub body: Vec<Block>,
    /// Sections in order: one per paragraph that ends one, and the body's
    /// final one. Never empty.
    pub sections: Vec<Section>,
    /// The header and footer parts the sections name, each read once, in
    /// the order sections first name them.
    pub headers: Vec<Story>,
    pub footers: Vec<Story>,
    /// Word shows even-page headers and footers apart
    /// (`w:evenAndOddHeaders` in the settings).
    pub even_and_odd: bool,
    /// Footnotes and endnotes in their parts' order, separators excluded.
    pub footnotes: Vec<Note>,
    pub endnotes: Vec<Note>,
    /// Paragraph styles by id, from `styles.xml`.
    pub styles: Vec<Style>,
    /// The tracked changes of the body, headers, footers, and notes, in
    /// that order, each in document order.
    pub revisions: Vec<Revision>,
    /// Content in the document or package that is not compared, by what it
    /// is.
    pub not_compared: Vec<(&'static str, usize)>,
    /// What left numbered paragraphs without a label (a number format docdif
    /// does not know, or a list the file does not define), with how many.
    pub unlabelled: Vec<(String, usize)>,
    /// Comments in their part.
    pub comments: usize,
    /// Macro-enabled (`.docm`); the macros themselves are not read.
    pub macros: bool,
    /// What the report shows of each embedded picture, by the hash in
    /// [`Image::Embedded`].
    pub images: BTreeMap<u64, ImagePart>,
}

/// A header, footer, or other run of blocks outside the body.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Story {
    pub blocks: Vec<Block>,
}

/// A footnote or endnote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// `w:id`, which references in the body name.
    pub id: String,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteKind {
    Footnote,
    Endnote,
}

/// A note reference in a paragraph (`w:footnoteReference`,
/// `w:endnoteReference`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteRef {
    pub kind: NoteKind,
    pub id: String,
}

/// A header or footer slot in a section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HeaderType {
    Default,
    First,
    Even,
}

impl HeaderType {
    pub const ALL: [HeaderType; 3] = [HeaderType::Default, HeaderType::First, HeaderType::Even];

    pub const fn as_str(self) -> &'static str {
        match self {
            HeaderType::Default => "default",
            HeaderType::First => "first",
            HeaderType::Even => "even",
        }
    }
}

/// The headers or footers a section names: indices into
/// [`Document::headers`] or [`Document::footers`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Slots {
    pub default: Option<usize>,
    pub first: Option<usize>,
    pub even: Option<usize>,
}

impl Slots {
    pub const fn get(&self, slot: HeaderType) -> Option<usize> {
        match slot {
            HeaderType::Default => self.default,
            HeaderType::First => self.first,
            HeaderType::Even => self.even,
        }
    }

    pub const fn set(&mut self, slot: HeaderType, index: usize) {
        match slot {
            HeaderType::Default => self.default = Some(index),
            HeaderType::First => self.first = Some(index),
            HeaderType::Even => self.even = Some(index),
        }
    }
}

/// A section's page setup, in twentieths of a point (twips) as written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Section {
    /// How the section starts (`w:type`); `None` for a new page.
    pub start: Option<String>,
    /// Page width and height (`w:pgSz`).
    pub page: Option<(u32, u32)>,
    /// `w:orient="landscape"`.
    pub landscape: bool,
    /// Top, right, bottom, left, header, footer, and gutter (`w:pgMar`).
    pub margins: Option<[i32; 7]>,
    /// Text columns (`w:cols w:num`, 1 when unset) and the space between
    /// them.
    pub columns: u32,
    pub column_space: Option<u32>,
    /// A different first-page header and footer (`w:titlePg`).
    pub title_page: bool,
    pub headers: Slots,
    pub footers: Slots,
}

impl Section {
    /// The page setup as text, for comparison and listings: lengths in
    /// points, exact (a twip is a twentieth of one).
    pub fn describe(&self) -> String {
        let pt = |twips: i64| {
            let s = format!("{:.2}", twips as f64 / 20.0);
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        };
        let mut parts = Vec::new();
        let orientation = if self.landscape { "landscape" } else { "portrait" };
        parts.push(match self.page {
            Some((w, h)) => format!("{orientation} {} x {} pt", pt(w.into()), pt(h.into())),
            None => format!("{orientation}, page size not set"),
        });
        if let Some(m) = self.margins {
            let names = ["top", "right", "bottom", "left", "header", "footer", "gutter"];
            let each: Vec<String> = names.iter().zip(m).map(|(n, v)| format!("{n} {}", pt(v.into()))).collect();
            parts.push(format!("margins {} pt", each.join(", ")));
        }
        parts.push(match (self.columns, self.column_space) {
            (1, _) => "1 column".to_owned(),
            (n, Some(space)) => format!("{n} columns {} pt apart", pt(space.into())),
            (n, None) => format!("{n} columns"),
        });
        if self.title_page {
            parts.push("different first page".to_owned());
        }
        parts.push(format!("starts {}", self.start.as_deref().unwrap_or("nextPage")));
        parts.join("; ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Paragraph {
    /// The paragraph style's id; `None` for the default style.
    pub style: Option<String>,
    /// The outline level (0 for a top heading) from the paragraph or its
    /// style chain; `None` for body text.
    pub outline: Option<u8>,
    /// The list numbering, from the paragraph or its style, with the label
    /// Word shows. `None` also for a paragraph Word does not number though
    /// the file says to (a hidden one, say).
    pub numbering: Option<Box<Numbering>>,
    /// Ends a section (`w:sectPr` in its properties).
    pub ends_section: bool,
    /// The text in this view: tabs as `\t`, line breaks as `\n`, and
    /// field results as Word saved them. Text boxes' text is not part of
    /// it.
    pub text: String,
    /// Byte ranges of `text` that are computed field results (see
    /// [`Field::computed`]), in order and apart.
    pub computed: Vec<Range<usize>>,
    /// The fields whose results start in this paragraph, outside any
    /// computed result.
    pub fields: Vec<Field>,
    /// Footnote and endnote references, in order.
    pub notes: Vec<NoteRef>,
    /// Inline and anchored pictures, in order.
    pub pictures: Vec<Image>,
    /// Text boxes anchored here, in order.
    pub text_boxes: Vec<TextBox>,
    /// Where the text is bold, italic, or underlined, in order and apart.
    /// Only for the report; not compared.
    pub emphasis: Vec<Emphasis>,
    /// The paragraph's own left indent (`w:ind`) in twentieths of a point;
    /// 0 when it sets none, though its style or list level may. Only for
    /// the report; not compared.
    pub indent: i32,
}

/// Formatting written directly on runs (`w:b`, `w:i`, `w:u`); what a style
/// gives is not read. Adjacent runs of one look are one range, so there are
/// never more ranges than runs, which the reader's record limit bounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Emphasis {
    /// Bytes of the paragraph's text.
    pub range: Range<usize>,
    pub look: Look,
}

/// Bold, italic, and underline together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// A paragraph's place in a list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Numbering {
    /// The list (`w:numId`).
    pub num: i32,
    /// The list level, 0 for the first.
    pub level: u8,
    /// The label as Word shows it (`제3조`, `1.1`, `(a)`), without the tab or
    /// space after it. A symbol font's bullet is `•`. Empty when Word shows
    /// none, or docdif cannot tell it ([`Document::unlabelled`]).
    pub label: String,
    /// The level's format: its text, the number format of each number in
    /// it, and `legal` (`"%1.%2" upperRoman, decimal`). A symbol font's
    /// bullet stays the private-use character it is. Shared by the
    /// paragraphs at one level of a list.
    pub format: Arc<str>,
    /// Where the count at this level started, when it started here.
    pub start: Option<Start>,
    /// The run of the list the paragraph counts in, from where the list
    /// began or was restarted: a number of its own among its story's.
    pub run: usize,
    /// The list whose count the paragraph shares: the abstract list
    /// (`w:abstractNum`), by its place in the numbering part.
    pub counter: usize,
    /// The run the list's own `w:startOverride` for this level began, here
    /// or at a paragraph before: it restarts only once.
    pub restarted: Option<usize>,
    /// How this level and those above it count, the first level first.
    /// Shared by the paragraphs at one level of a list.
    pub rules: Arc<[Rule]>,
}

/// How a list level counts, whatever its numbers look like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    /// The number it starts at.
    pub start: i64,
    /// `w:lvlRestart`: 0 never restarts, n restarts after level n or one
    /// above it; by default, after any level above.
    pub restart: Option<usize>,
}

/// A count that starts at a paragraph instead of going on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Start {
    pub at: i64,
    /// The whole list begins or is restarted (`w:startOverride`) here, not
    /// only a level of it after a higher one moved on.
    pub list: bool,
}

impl Numbering {
    /// Whether two paragraphs are numbered differently however many others
    /// come before them: at another level, or in another format.
    pub fn differs(&self, other: &Self) -> bool {
        self.level != other.level || self.format != other.format
    }

    /// The label, level, and format, and where a count starts there that
    /// begins the list or is not at 1, and a restart rule of its own: `1.2 (level 2, "%1.%2" decimal, decimal)`.
    pub fn describe(&self) -> String {
        let label = if self.label.is_empty() { "no label" } else { &self.label };
        let start = match self.start {
            Some(Start { at, list: true }) => format!(", starts the list at {at}"),
            Some(Start { at, list: false }) if at != 1 => format!(", starts at {at}"),
            _ => String::new(),
        };
        let restart = match self.rules.last().and_then(|r| r.restart) {
            Some(0) => ", never restarts".to_owned(),
            Some(n) => format!(", restarts after level {n}"),
            None => String::new(),
        };
        let mut format = String::with_capacity(self.format.len());
        for c in self.format.chars() {
            // No font but the bullet's own shows it.
            // Writing to a String cannot fail.
            let _ = if is_private(c) { write!(format, "U+{:04X}", u32::from(c)) } else { write!(format, "{c}") };
        }
        // A list that is not defined takes any level the file gives.
        format!("{label} (level {}, {format}{restart}{start})", u16::from(self.level) + 1)
    }
}

/// A private-use character, as symbol fonts' bullets are.
pub(super) const fn is_private(c: char) -> bool {
    matches!(c, '\u{E000}'..='\u{F8FF}')
}

/// A field (`w:fldChar` with `w:instrText`, or `w:fldSimple`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The field code, whitespace collapsed.
    pub instruction: String,
    /// Word recomputes the result (page numbers, tables of contents,
    /// cross-references, sequence numbers, dates): it is compared by its
    /// instruction, and a change in the result alone is not an edit.
    pub computed: bool,
    /// Where the result starts in the paragraph's text, in bytes.
    pub at: usize,
}

/// A picture's image, by content.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Image {
    /// An image part in the package, by a hash of its bytes (FNV-1a).
    Embedded(u64),
    /// A linked image, by its target as written.
    Linked(String),
    /// The relationship names no image the package holds.
    Missing,
}

impl Image {
    /// The image's identity as text: `fnv1a64:<hex>`, `link:<target>`, or
    /// `missing`.
    pub fn id(&self) -> String {
        match self {
            Image::Embedded(hash) => format!("fnv1a64:{hash:016x}"),
            Image::Linked(target) => format!("link:{target}"),
            Image::Missing => "missing".to_owned(),
        }
    }
}

/// An embedded picture's image part, as the report describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePart {
    /// The part's size in bytes.
    pub bytes: usize,
    /// What its first bytes say it is, and its size in pixels: `None` for
    /// anything but a PNG, JPEG, or GIF.
    pub raster: Option<Raster>,
    /// The bytes, when they are a raster image small enough to embed in a
    /// report (see [`ImagePart::new`]).
    pub data: Option<Arc<[u8]>>,
}

/// A raster image type every browser draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Raster {
    /// The media type: `image/png`, `image/jpeg`, or `image/gif`.
    pub media: &'static str,
    pub width: u32,
    pub height: u32,
}

impl ImagePart {
    /// The largest image kept whole, in bytes and in pixels: a small file
    /// can unpack to an enormous picture.
    const MAX_BYTES: usize = 1 << 20;
    const MAX_PIXELS: u64 = 40_000_000;

    /// `room` is how many more bytes of images the document may keep; an
    /// image kept is taken off it.
    pub(super) fn new(bytes: &[u8], room: &mut usize) -> Self {
        let raster = Raster::of(bytes);
        let drawable = raster.is_some_and(|r| u64::from(r.width) * u64::from(r.height) <= Self::MAX_PIXELS);
        let data = (drawable && bytes.len() <= Self::MAX_BYTES.min(*room)).then(|| {
            *room -= bytes.len();
            Arc::from(bytes)
        });
        ImagePart { bytes: bytes.len(), raster, data }
    }
}

impl Raster {
    /// By content, never by the part's name or declared type.
    fn of(b: &[u8]) -> Option<Self> {
        let be16 = |at: usize| b.get(at..at + 2).map(|x| u32::from(u16::from_be_bytes([x[0], x[1]])));
        let be32 = |at: usize| b.get(at..at + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]));
        let le16 = |at: usize| b.get(at..at + 2).map(|x| u32::from(u16::from_le_bytes([x[0], x[1]])));
        if b.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Some(Raster { media: "image/png", width: be32(16)?, height: be32(20)? });
        }
        if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
            return Some(Raster { media: "image/gif", width: le16(6)?, height: le16(8)? });
        }
        if !b.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return None;
        }
        // A JPEG's size is in its frame header (SOF0 to SOF15, but for the
        // DHT, JPG, and DAC markers among them), after other segments.
        let mut at = 2;
        loop {
            if b.get(at) != Some(&0xFF) {
                return None;
            }
            match *b.get(at + 1)? {
                0xFF => at += 1,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                    return Some(Raster { media: "image/jpeg", width: be16(at + 7)?, height: be16(at + 5)? });
                }
                _ => at += 2 + be16(at + 2)? as usize,
            }
        }
    }
}

/// A text box (`w:txbxContent`): blocks of its own.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextBox {
    pub blocks: Vec<Block>,
}

impl Paragraph {
    /// The label Word shows before the text; empty for none.
    pub fn label(&self) -> &str {
        self.numbering.as_ref().map_or("", |n| n.label.as_str())
    }

    /// The paragraph as a heading is named: its label, then its text.
    pub fn title(&self) -> String {
        [self.label().trim(), self.text.trim()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
    }

    /// The text compared: each computed field's result replaced by its
    /// instruction, so a result Word recomputes is no difference.
    pub fn content(&self) -> Cow<'_, str> {
        if self.computed.is_empty() && !self.has_computed_field() {
            return Cow::Borrowed(&self.text);
        }
        let mut out = String::with_capacity(self.text.len());
        let mut fields = self.fields.iter().filter(|f| f.computed).peekable();
        let mut ranges = self.computed.iter().peekable();
        let mut at = 0;
        loop {
            // The next field marker or computed range, whichever is first;
            // a marker goes before a range starting at the same place.
            let next_field = fields.peek().map(|f| f.at);
            let next_range = ranges.peek().map(|r| r.start);
            match (next_field, next_range) {
                (Some(f), r) if r.is_none_or(|r| f <= r) => {
                    let f = fields.next().expect("peeked");
                    let to = f.at.clamp(at, self.text.len());
                    out.push_str(&self.text[at..to]);
                    at = to;
                    out.push(FIELD_MARK);
                    out.push_str(&f.instruction);
                    out.push(FIELD_MARK);
                }
                (_, Some(_)) => {
                    let r = ranges.next().expect("peeked");
                    let start = r.start.clamp(at, self.text.len());
                    out.push_str(&self.text[at..start]);
                    at = r.end.clamp(start, self.text.len());
                }
                (None, None) => break,
                (Some(_), None) => unreachable!("handled by the first arm"),
            }
        }
        out.push_str(&self.text[at..]);
        Cow::Owned(out)
    }

    /// No text, picture, text box, note reference, or computed field (whose
    /// result may be empty as saved): not compared.
    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
            && self.pictures.is_empty()
            && self.text_boxes.is_empty()
            && self.notes.is_empty()
            && !self.has_computed_field()
    }

    /// Holds a computed field's instruction, which [`Paragraph::content`]
    /// shows even when the field's saved result is empty.
    pub fn has_computed_field(&self) -> bool {
        self.fields.iter().any(|f| f.computed)
    }

    /// Text that is all computed field results, such as an entry of a
    /// table of contents: any difference in it is computed. A note
    /// reference, picture, or text box is more than that.
    pub fn is_computed_only(&self) -> bool {
        !self.is_blank()
            && self.pictures.is_empty()
            && self.text_boxes.is_empty()
            && self.notes.is_empty()
            && self.content().trim().is_empty()
    }

    /// `later` run on after this paragraph, its paragraph mark removed:
    /// the text and what hangs off it joined, the later paragraph's
    /// properties kept.
    #[must_use]
    pub fn join(mut self, later: Paragraph) -> Paragraph {
        let shift = self.text.len();
        self.text.push_str(&later.text);
        self.computed.extend(later.computed.into_iter().map(|r| r.start + shift..r.end + shift));
        self.fields.extend(later.fields.into_iter().map(|f| Field { at: f.at + shift, ..f }));
        self.notes.extend(later.notes);
        self.pictures.extend(later.pictures);
        self.text_boxes.extend(later.text_boxes);
        for e in later.emphasis {
            self.emphasize(e.range.start + shift..e.range.end + shift, e.look);
        }
        Paragraph {
            style: later.style,
            outline: later.outline,
            numbering: later.numbering,
            ends_section: later.ends_section,
            text: self.text,
            computed: self.computed,
            fields: self.fields,
            notes: self.notes,
            pictures: self.pictures,
            text_boxes: self.text_boxes,
            emphasis: self.emphasis,
            indent: later.indent,
        }
    }

    /// Records the look of the text just added at `range`.
    pub(super) fn emphasize(&mut self, range: Range<usize>, look: Look) {
        if range.is_empty() || look == Look::default() {
            return;
        }
        match self.emphasis.last_mut() {
            Some(e) if e.range.end == range.start && e.look == look => e.range.end = range.end,
            _ => self.emphasis.push(Emphasis { range, look }),
        }
    }
}

/// Marks a computed field's instruction in [`Paragraph::content`]; never
/// in document text read by docdif (Word writes no object replacement
/// characters into runs).
const FIELD_MARK: char = '\u{FFFC}';

/// Every paragraph in `blocks`, in order: those in table cells, and after
/// each paragraph those of the text boxes it anchors.
pub fn all_paragraphs(blocks: &[Block]) -> Vec<&Paragraph> {
    fn walk<'a>(blocks: &'a [Block], out: &mut Vec<&'a Paragraph>) {
        for block in blocks {
            match block {
                Block::Paragraph(p) => {
                    out.push(p);
                    for t in &p.text_boxes {
                        walk(&t.blocks, out);
                    }
                }
                Block::Table(t) => {
                    for cell in t.rows.iter().flat_map(|r| &r.cells) {
                        walk(&cell.blocks, out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(blocks, &mut out);
    out
}

/// The paragraphs [`Cell::text`] joins: those of `blocks`, nested tables
/// included, not those in text boxes.
pub fn cell_paragraphs(blocks: &[Block]) -> Vec<&Paragraph> {
    fn walk<'a>(blocks: &'a [Block], out: &mut Vec<&'a Paragraph>) {
        for block in blocks {
            match block {
                Block::Paragraph(p) => out.push(p),
                Block::Table(t) => {
                    for cell in t.rows.iter().flat_map(|r| &r.cells) {
                        walk(&cell.blocks, out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(blocks, &mut out);
    out
}

/// The labels of paragraphs whose texts are joined by newlines, joined the
/// same way; `None` when none has one.
pub fn joined_labels(paragraphs: &[&Paragraph]) -> Option<String> {
    let labels: Vec<&str> = paragraphs.iter().map(|p| p.label()).collect();
    labels.iter().any(|l| !l.is_empty()).then(|| labels.join("\n"))
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Table {
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Row {
    /// Grid columns left empty before the first cell (`w:gridBefore`).
    pub before: u32,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cell {
    /// Grid columns the cell spans (`w:gridSpan`).
    pub span: u32,
    /// Continues the merged cell above (`w:vMerge` without `restart`).
    pub merged_up: bool,
    pub blocks: Vec<Block>,
}

impl Cell {
    /// The cell's paragraphs, nested tables included, joined by newlines.
    pub fn text(&self) -> String {
        cell_paragraphs(&self.blocks).iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    /// What the cell compares: as [`Cell::text`], with each paragraph's
    /// [`Paragraph::content`].
    pub fn content(&self) -> String {
        cell_paragraphs(&self.blocks).iter().map(|p| p.content()).collect::<Vec<_>>().join("\n")
    }

    /// The labels of the paragraphs [`Cell::text`] joins, joined the same
    /// way; `None` when none has one.
    pub fn labels(&self) -> Option<String> {
        joined_labels(&cell_paragraphs(&self.blocks))
    }
}

impl Table {
    /// Each row's cell labels, in the shape of [`Table::texts`]; `None`
    /// when no paragraph in the table has one.
    pub fn labels(&self) -> Option<Vec<Vec<String>>> {
        let label = |c: &Cell| c.labels().unwrap_or_default();
        let out: Vec<Vec<String>> = self.rows.iter().map(|r| r.cells.iter().map(label).collect()).collect();
        out.iter().flatten().any(|l| !l.is_empty()).then_some(out)
    }

    /// Each row's cell texts.
    pub fn texts(&self) -> Vec<Vec<String>> {
        self.rows.iter().map(|r| r.cells.iter().map(Cell::text).collect()).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Style {
    pub id: String,
    pub name: String,
    pub based_on: Option<String>,
    /// The style's own `w:outlineLvl`: `None` when it sets none (the
    /// lookup goes on to its name and base style), `Some(None)` for body
    /// text (level 9), which ends the lookup.
    #[allow(clippy::option_option, reason = "unset, set to body text, or set to a level")]
    pub outline: Option<Option<u8>>,
    /// The style's own `w:numPr`.
    pub numbering: NumberingProperties,
    /// The style's own `w:vanish`: hidden text.
    pub hidden: Option<bool>,
    pub default: bool,
}

/// The numbering properties of a style or paragraph as written: `w:numId`
/// and `w:ilvl`, each on its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NumberingProperties {
    pub num: Option<i32>,
    pub level: Option<u8>,
}

/// What a tracked change did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RevisionKind {
    /// Inserted text (`w:ins`).
    Insert,
    /// Deleted text (`w:del`).
    Delete,
    /// Text moved away from here (`w:moveFrom`).
    MoveFrom,
    /// Text moved to here (`w:moveTo`).
    MoveTo,
    /// An inserted paragraph mark: rejecting it joins the paragraph to the
    /// next.
    ParagraphInsert,
    /// A deleted paragraph mark: accepting it joins the paragraph to the
    /// next.
    ParagraphDelete,
    /// An inserted table row.
    RowInsert,
    /// A deleted table row.
    RowDelete,
    /// Changed formatting (`w:rPrChange`, `w:pPrChange`, and the table and
    /// section equivalents). Counted; formatting is not compared yet.
    Format,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    pub kind: RevisionKind,
    pub author: Option<String>,
    pub date: Option<String>,
    /// The inserted, deleted, or moved text; empty for marks, rows, and
    /// formatting.
    pub text: String,
    /// Where it is, counted as written with all changes shown (1-based):
    /// the body paragraph; the table, row, and column; the table as a whole
    /// (its properties and grid); the section (the body's final section
    /// properties); or the note, header, or footer. A change around whole
    /// blocks is at the first of them; one in a text box is at the body
    /// paragraph anchoring it.
    #[serde(flatten)]
    pub at: Location,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Location {
    #[serde(rename_all = "camelCase")]
    Paragraph { paragraph: usize },
    #[serde(rename_all = "camelCase")]
    Table {
        table: usize,
        row: usize,
        /// Absent for a whole row.
        #[serde(skip_serializing_if = "Option::is_none")]
        column: Option<usize>,
    },
    #[serde(rename_all = "camelCase")]
    WholeTable { table: usize },
    #[serde(rename_all = "camelCase")]
    Section { section: usize },
    /// A footnote or endnote, 1-based in its part's order.
    #[serde(rename_all = "camelCase")]
    Footnote { footnote: usize },
    #[serde(rename_all = "camelCase")]
    Endnote { endnote: usize },
    /// A header or footer, by the first section that names it and its
    /// slot there.
    #[serde(rename_all = "camelCase")]
    Header {
        section: usize,
        #[serde(rename = "type")]
        slot: HeaderType,
    },
    #[serde(rename_all = "camelCase")]
    Footer {
        section: usize,
        #[serde(rename = "type")]
        slot: HeaderType,
    },
}

/// A warning about the document, for the envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Warning {
    pub code: &'static str,
    pub message: String,
}

impl Document {
    /// The body's paragraphs, not those in tables.
    pub fn paragraphs(&self) -> impl Iterator<Item = &Paragraph> {
        self.body.iter().filter_map(|b| match b {
            Block::Paragraph(p) => Some(p),
            Block::Table(_) => None,
        })
    }

    pub fn tables(&self) -> impl Iterator<Item = &Table> {
        self.body.iter().filter_map(|b| match b {
            Block::Table(t) => Some(t),
            Block::Paragraph(_) => None,
        })
    }

    /// The header (or footer) Word shows in `slot` of section `section`
    /// (0-based), as an index into [`Document::headers`] (or `footers`):
    /// `None` when the slot is not in use there or no section names one.
    /// Sections past the last show the last one's default and even-page
    /// parts. See [`Document::shown_headers`].
    pub fn header_in(&self, footer: bool, section: usize, slot: HeaderType) -> Option<usize> {
        let shown = self.shown_headers(footer);
        let last = shown.len().checked_sub(1)?;
        if section > last && slot == HeaderType::First {
            return None;
        }
        shown[section.min(last)].get(slot)
    }

    /// The headers (or footers) each section shows, in one pass. A
    /// first-page slot is in use only in a section with `w:titlePg`, an
    /// even-page one only with `w:evenAndOddHeaders` (Word writes even-page
    /// parts without the setting). A section that names no part for a slot
    /// takes the previous section's: Word-saved fixtures show a linked
    /// section naming none, but what Word then shows is unverified
    /// (TODO.md "Verification").
    pub fn shown_headers(&self, footer: bool) -> Vec<Slots> {
        let mut named = Slots::default();
        self.sections
            .iter()
            .map(|s| {
                let own = if footer { s.footers } else { s.headers };
                for slot in HeaderType::ALL {
                    if let Some(x) = own.get(slot) {
                        named.set(slot, x);
                    }
                }
                Slots {
                    default: named.default,
                    first: named.first.filter(|_| s.title_page),
                    even: named.even.filter(|_| self.even_and_odd),
                }
            })
            .collect()
    }

    /// The body's pictures, in table cells and text boxes too.
    pub fn body_pictures(&self) -> usize {
        all_paragraphs(&self.body).iter().map(|p| p.pictures.len()).sum()
    }

    pub fn body_text_boxes(&self) -> usize {
        all_paragraphs(&self.body).iter().map(|p| p.text_boxes.len()).sum()
    }

    /// The body's fields outside computed results, and how many of them
    /// are computed.
    pub fn body_fields(&self) -> (usize, usize) {
        let fields = all_paragraphs(&self.body).into_iter().flat_map(|p| &p.fields);
        fields.fold((0, 0), |(all, computed), f| (all + 1, computed + usize::from(f.computed)))
    }

    pub fn style(&self, id: &str) -> Option<&Style> {
        self.styles.iter().find(|s| s.id == id)
    }

    /// A paragraph's style name, the default style's when it names none.
    pub fn style_name<'a>(&'a self, paragraph: &'a Paragraph) -> Option<&'a str> {
        match &paragraph.style {
            Some(id) => Some(self.style(id).map_or(id.as_str(), |s| s.name.as_str())),
            None => self.styles.iter().find(|s| s.default).map(|s| s.name.as_str()),
        }
    }

    /// The warnings a command reading this document reports: tracked
    /// changes and what is not compared.
    pub fn warnings(&self, file: &str) -> Vec<Warning> {
        let mut out = Vec::new();
        if !self.revisions.is_empty() {
            let n = self.revisions.len();
            out.push(Warning {
                code: "tracked_changes",
                message: format!(
                    "{file} has {n} tracked change{}; read with all of them {}ed",
                    if n == 1 { "" } else { "s" },
                    self.view.as_str()
                ),
            });
        }
        if !self.unlabelled.is_empty() {
            let what: Vec<String> = self.unlabelled.iter().map(|(name, n)| format!("{name} ({n})")).collect();
            out.push(Warning {
                code: "numbering_unknown",
                message: format!("{file}: numbered paragraphs shown without their label: {}", what.join(", ")),
            });
        }
        if !self.not_compared.is_empty() {
            let what: Vec<String> = self.not_compared.iter().map(|(name, n)| format!("{name} ({n})")).collect();
            out.push(Warning { code: "not_compared", message: format!("{file}: not compared: {}", what.join(", ")) });
        }
        out
    }
}
