//! The HTML report: one self-contained file with the two documents side by
//! side as running text, base left and other right. DESIGN.md says how it
//! looks; this module says what it holds.
//!
//! - **One pairing.** The report draws [`Comparison::pairing`] and
//!   [`Comparison::changes`]; it pairs and compares nothing itself, so it
//!   cannot disagree with the JSON. A change is found on the page by where
//!   its [`Place`] says it is.
//! - **Every change is reachable.** A change is a number, its index in
//!   `changes`. Each element it touches lists it in `data-c`, and the
//!   gutter between the columns holds a button for it.
//! - **Nothing is left out silently.** Changes a filter dropped, text left
//!   out for size, and what the report never draws are named on the page.
//! - **Safety.** Document text is only ever element text or a quoted
//!   attribute, through [`esc`]; element ids and the script's data are
//!   numbers and this module's own words. The page's policy allows its one
//!   style and one script by hash and images from `data:`, and nothing
//!   else, so it fetches nothing and no text in it can run.

use std::borrow::Cow;
use std::cell::Cell as Counter;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Range;

use super::diff::{Change, Comparison, Kind, Line, Pairing, Place, Status, is_numbered};
use super::model::{
    Block, Cell, Document, HeaderType, Image, Look, NoteKind, Numbering, Paragraph, Section, Start, Table, View,
    all_paragraphs, cell_paragraphs, is_private,
};

/// What the report shows besides the comparison.
#[derive(Debug, Clone, Copy, Default)]
pub struct Report<'a> {
    /// The two files' names.
    pub base: &'a str,
    pub other: &'a str,
    /// The comparison's warnings, as `(code, message)`: a reader of the
    /// report has no envelope to find them in.
    pub warnings: &'a [(String, String)],
}

/// The report as one HTML document.
pub fn render(comparison: &Comparison, base: &Document, other: &Document, report: &Report<'_>) -> String {
    render_within(comparison, base, other, report, Caps::default())
}

/// What bounds the size of a report. Changes are never left out, only
/// unchanged text around them and pictures' data, and the page says so.
#[derive(Debug, Clone, Copy)]
struct Caps {
    /// Once the page holds this many bytes, folded runs of unchanged blocks
    /// are counted instead of drawn.
    page: usize,
    /// A table of more rows than this is drawn without its unchanged rows,
    /// but for its first and those next to a change.
    rows: usize,
    /// The rows drawn of a table only one file has.
    lone_rows: usize,
    /// All embedded pictures, in bytes before encoding.
    pictures: usize,
}

impl Default for Caps {
    fn default() -> Self {
        Caps { page: 48 << 20, rows: 200, lone_rows: 1000, pictures: 8 << 20 }
    }
}

/// Unchanged blocks, or rows of a long table, kept next to a change.
const CONTEXT: usize = 2;
/// The fewest unchanged blocks folded together.
const MIN_FOLD: usize = 4;
/// The rows always drawn at the start of a long table, for its header.
const HEAD_ROWS: usize = 3;
/// A table's changes have a button each in the gutter up to this many, and
/// one for all of them beyond.
const TABLE_TAGS: usize = 3;
/// As `diff` lays a table out.
const MAX_SPAN: usize = 63;
/// The most columns and rows HTML lets a cell span.
const MAX_COLSPAN: usize = 1000;
const MAX_ROWSPAN: usize = 65_000;

const STYLE: &str = include_str!("html/report.css");
const SCRIPT: &str = include_str!("html/report.js");
/// Their SHA-256 in base64, by which the page's policy allows them and
/// nothing else. A test checks them, and prints the new ones after an edit.
const STYLE_HASH: &str = "AIiPuiZpc1BdNpu/u0lVI7EDa2eH8UFAiY+hpDqx/dM=";
const SCRIPT_HASH: &str = "wvC0pcV2gptxh4d1+dj6rUyejtknilO6U2+EoTIGrhk=";

// ---------------------------------------------------------------------------
// Text

/// Escapes text for an element or a quoted attribute. Controls but tab and
/// newline have no business on a page and are dropped.
fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    push_escaped(&mut out, text);
    out
}

fn push_escaped(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
}

/// The first `max` characters of a text, for a label.
fn short(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

/// Standard base64, for `data:` URIs.
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0, |n, b| n << 8 | usize::from(*b)) << (8 * (3 - chunk.len()));
        for k in 0..4 {
            out.push(if k > chunk.len() { '=' } else { char::from(ABC[n >> (18 - 6 * k) & 63]) });
        }
    }
    out
}

/// Whether `at` is inside one of `ranges` (in order and apart), with `next`
/// the first range not yet passed; `at` only grows between calls.
fn inside<T: PartialOrd + Copy>(ranges: &[(T, T)], next: &mut usize, at: T) -> bool {
    while ranges.get(*next).is_some_and(|r| r.1 <= at) {
        *next += 1;
    }
    ranges.get(*next).is_some_and(|r| r.0 <= at)
}

/// A paragraph's text with its own formatting, its computed results, and
/// the changed words: `marks` are UTF-16 ranges of a text in which this
/// paragraph starts at `from`, and `tag` the element marking them (`del` or
/// `ins`). The mark is the outermost element, so one changed phrase is one
/// element however it is formatted.
fn push_text(out: &mut String, p: &Paragraph, marks: &[(u32, u32)], from: u32, tag: &str) {
    let computed: Vec<(usize, usize)> = p.computed.iter().map(|r| (r.start, r.end)).collect();
    let emphasis: Vec<(usize, usize)> = p.emphasis.iter().map(|e| (e.range.start, e.range.end)).collect();
    let (mut mark, mut auto, mut look) = (marks.partition_point(|m| m.1 <= from), 0, 0);
    let mut unit = from;
    // The state of the open run: marked, computed, and the look.
    let mut open = None;
    let close = |out: &mut String, (_, auto, look): (bool, bool, Look)| {
        for (on, end) in [(look.underline, "</u>"), (look.italic, "</i>"), (look.bold, "</b>"), (auto, "</span>")] {
            if on {
                out.push_str(end);
            }
        }
    };
    let mut start = 0;
    for (at, c) in p.text.char_indices() {
        let drawn = if inside(&emphasis, &mut look, at) { p.emphasis[look].look } else { Look::default() };
        let state = (inside(marks, &mut mark, unit), inside(&computed, &mut auto, at), drawn);
        if open != Some(state) {
            push_escaped(out, &p.text[start..at]);
            start = at;
            let was = open.is_some_and(|o| o.0);
            if let Some(o) = open {
                close(out, o);
            }
            if was && !state.0 {
                let _ = write!(out, "</{tag}>");
            } else if state.0 && !was {
                let _ = write!(out, "<{tag}>");
            }
            if state.1 {
                out.push_str(r#"<span class="f" title="Word가 자동으로 계산한 값">"#);
            }
            for (on, begin) in [(drawn.bold, "<b>"), (drawn.italic, "<i>"), (drawn.underline, "<u>")] {
                if on {
                    out.push_str(begin);
                }
            }
            open = Some(state);
        }
        unit += c.len_utf16() as u32;
    }
    push_escaped(out, &p.text[start..]);
    if let Some(o) = open {
        close(out, o);
        if o.0 {
            let _ = write!(out, "</{tag}>");
        }
    }
}

fn units(text: &str) -> u32 {
    text.chars().map(|c| c.len_utf16() as u32).sum()
}

/// A paragraph's numbering in words: what [`Numbering::describe`] says.
fn describe_numbering(n: &Numbering) -> String {
    let format: String = n
        .format
        .chars()
        .map(|c| if is_private(c) { format!("U+{:04X}", u32::from(c)) } else { c.to_string() })
        .collect();
    let mut out = format!(
        "{} · {}수준 · {format}",
        if n.label.is_empty() { "표시 없음" } else { &n.label },
        u16::from(n.level) + 1
    );
    match n.rules.last().and_then(|r| r.restart) {
        Some(0) => out.push_str(" · 다시 시작하지 않음"),
        Some(level) => {
            let _ = write!(out, " · {level}수준 다음에 다시 시작");
        }
        None => {}
    }
    match n.start {
        Some(Start { at, list: true }) => {
            let _ = write!(out, " · 목록을 {at}부터 시작");
        }
        Some(Start { at, list: false }) if at != 1 => {
            let _ = write!(out, " · {at}부터 시작");
        }
        _ => {}
    }
    out
}

// ---------------------------------------------------------------------------
// Places

const BASE: usize = 0;
const OTHER: usize = 1;

/// What a change sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    /// A body paragraph or table, by its 1-based number.
    Paragraph(usize),
    Table(usize),
    Note(NoteKind, usize),
    Header {
        footer: bool,
        section: usize,
        slot: HeaderType,
    },
    Section(usize),
}

impl Part {
    const fn in_body(self) -> bool {
        matches!(self, Part::Paragraph(_) | Part::Table(_))
    }
}

/// Where on one side a change is: its part, the table row, column, or cell,
/// and the text box or picture there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Spot {
    part: Part,
    /// The number of the unit a place outside the body is drawn in: a header
    /// may stand opposite two others, each a unit with changes of its own.
    unit: Option<usize>,
    row: Option<usize>,
    column: Option<usize>,
    textbox: Option<usize>,
    picture: Option<usize>,
}

impl Spot {
    const fn of(part: Part) -> Self {
        Spot { part, unit: None, row: None, column: None, textbox: None, picture: None }
    }

    /// A change's place. Ids name the part first (`body`, `note`, `header`,
    /// `footer`, `section`), which tells a picture in a header from one in
    /// a footer.
    fn at(id: &str, p: &Place) -> Option<Self> {
        let here = |part| Some(Spot { textbox: p.textbox, picture: p.picture, ..Spot::of(part) });
        match id.split(':').next()? {
            "note" => here(match (p.footnote, p.endnote) {
                (Some(n), _) => Part::Note(NoteKind::Footnote, n),
                (None, n) => Part::Note(NoteKind::Endnote, n?),
            }),
            part @ ("header" | "footer") => {
                let slot = HeaderType::ALL.into_iter().find(|s| Some(s.as_str()) == p.slot)?;
                here(Part::Header { footer: part == "footer", section: p.section?, slot })
            }
            "section" => here(Part::Section(p.section?)),
            _ => match (p.paragraph, p.table) {
                (Some(n), _) => here(Part::Paragraph(n)),
                (None, n) => here(Part::Table(n?)).map(|s| Spot { row: p.row, column: p.column, ..s }),
            },
        }
    }

    /// The part one side of an id names outside the body, such as `f1`,
    /// `s1.default`, or `s2`.
    fn named(part: &str, name: &str) -> Option<Part> {
        let number = |s: &str| s.parse::<usize>().ok();
        Some(match part {
            "note" => match name.split_at_checked(1)? {
                ("f", n) => Part::Note(NoteKind::Footnote, number(n)?),
                (_, n) => Part::Note(NoteKind::Endnote, number(n)?),
            },
            "header" | "footer" => {
                let (section, slot) = name.strip_prefix('s')?.split_once('.')?;
                let slot = HeaderType::ALL.into_iter().find(|s| s.as_str() == slot)?;
                Part::Header { footer: part == "footer", section: number(section)?, slot }
            }
            _ => Part::Section(number(name.strip_prefix('s')?)?),
        })
    }
}

/// A status as a class name; `None` for no difference.
const fn status_class(status: Status) -> &'static str {
    match status {
        Status::Same => "",
        Status::Changed => "chg",
        Status::OnlyBase => "del",
        Status::OnlyOther => "ins",
        Status::Moved => "mov",
    }
}

const fn status_word(status: Status) -> &'static str {
    match status {
        Status::Same => "같음",
        Status::Changed => "변경",
        Status::OnlyBase => "삭제",
        Status::OnlyOther => "추가",
        Status::Moved => "이동",
    }
}

const fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Paragraph => "문단",
        Kind::Text => "문구",
        Kind::Table => "표",
        Kind::Note => "각주·미주",
        Kind::Header => "머리글",
        Kind::Footer => "바닥글",
        Kind::Picture => "그림",
        Kind::Textbox => "글상자",
        Kind::Section => "쪽 설정",
        Kind::Numbering => "번호",
    }
}

/// What a change is, in a word or two, and where in its block: only this
/// module's words and numbers, since the script carries them in an
/// attribute.
fn label(c: &Change) -> (String, String) {
    let place = c.other.as_ref().or(c.base.as_ref());
    let cell = place.map_or((None, None), |p| (p.row, p.column));
    let at = match cell {
        (Some(r), Some(k)) => format!("{r}행 {k}열"),
        (Some(r), None) => format!("{r}행"),
        (None, Some(k)) => format!("{k}열"),
        (None, None) => String::new(),
    };
    let what = match (c.kind, cell) {
        (Kind::Text, _) if only_fields(c) => "필드".to_owned(),
        (Kind::Text, _) => "문구".to_owned(),
        (Kind::Numbering, _) => "번호".to_owned(),
        (Kind::Section, _) => "쪽 설정".to_owned(),
        (Kind::Paragraph, _) => status_word(c.status).to_owned(),
        (Kind::Table, (Some(_), Some(_))) => "셀".to_owned(),
        (Kind::Table, (Some(_), None)) => format!("행 {}", status_word(c.status)),
        (Kind::Table, (None, Some(_))) => format!("열 {}", status_word(c.status)),
        (Kind::Note, _) => {
            let footnote = place.is_some_and(|p| p.footnote.is_some());
            format!("{} {}", if footnote { "각주" } else { "미주" }, status_word(c.status))
        }
        (kind, _) => format!("{} {}", kind_word(kind), status_word(c.status)),
    };
    (what, at)
}

/// A change of text that reads the same on both sides: a computed field
/// was changed to another, or to typed text.
fn only_fields(c: &Change) -> bool {
    let worded = !matches!(c.kind, Kind::Numbering | Kind::Picture | Kind::Section);
    worded
        && c.status == Status::Changed
        && c.base.as_ref().zip(c.other.as_ref()).is_some_and(|(a, b)| a.text == b.text)
}

// ---------------------------------------------------------------------------
// The page

/// One document with the changes on it.
struct Side<'a> {
    doc: &'a Document,
    /// The changes at each place, by number.
    found: HashMap<Spot, Vec<usize>>,
    /// The changes anywhere in a body block.
    by_block: HashMap<Part, Vec<usize>>,
    /// The changes of table cells and of columns, by the table, row, and
    /// column, and by the table and column. A change may be at a place where
    /// no cell starts, inside a wide or merged one.
    cells: BTreeMap<(usize, usize, usize), Vec<usize>>,
    columns: BTreeMap<(usize, usize), Vec<usize>>,
    /// What the changes left out of the list are in, and the places of those
    /// of numbering.
    omitted_in: HashSet<(Part, Option<usize>)>,
    omitted_numbers: HashSet<Spot>,
    /// What each body block is, by position.
    parts: Vec<Part>,
    /// Table rows with a change in or on them, listed or not, as
    /// `(table, row)`.
    rows: HashSet<(usize, usize)>,
    /// Tables with a column only this side has, listed or not: none of
    /// their rows is the same on both.
    reshaped: HashSet<usize>,
    /// Each note's 1-based number by its kind and id.
    notes: HashMap<(NoteKind, &'a str), usize>,
}

impl<'a> Side<'a> {
    fn new(doc: &'a Document, changes: &[Change], omitted: &[Change], units: &Units<'_>, side: usize) -> Self {
        let (mut paragraphs, mut tables) = (0, 0);
        let parts = doc.body.iter().map(|b| match b {
            Block::Paragraph(_) => {
                paragraphs += 1;
                Part::Paragraph(paragraphs)
            }
            Block::Table(_) => {
                tables += 1;
                Part::Table(tables)
            }
        });
        let parts = parts.collect();
        let mut notes = HashMap::new();
        for (kind, list) in [(NoteKind::Footnote, &doc.footnotes), (NoteKind::Endnote, &doc.endnotes)] {
            for (k, note) in list.iter().enumerate() {
                notes.entry((kind, note.id.as_str())).or_insert(k + 1);
            }
        }
        let mut out = Side {
            doc,
            found: HashMap::new(),
            by_block: HashMap::new(),
            cells: BTreeMap::new(),
            columns: BTreeMap::new(),
            omitted_in: HashSet::new(),
            omitted_numbers: HashSet::new(),
            parts,
            rows: HashSet::new(),
            reshaped: HashSet::new(),
            notes,
        };
        for (n, c) in changes.iter().chain(omitted).enumerate() {
            let place = if side == BASE { &c.base } else { &c.other };
            let Some(spot) = place.as_ref().and_then(|p| Spot::at(&c.id, p)) else { continue };
            let spot = Spot { unit: units.of(&c.id), ..spot };
            if let (Part::Table(t), Some(r)) = (spot.part, spot.row) {
                out.rows.insert((t, r));
            }
            if let (Part::Table(t), None, Some(_)) = (spot.part, spot.row, spot.column) {
                out.reshaped.insert(t);
            }
            if n >= changes.len() {
                out.omitted_in.insert((spot.part, spot.unit));
                if c.kind == Kind::Numbering {
                    out.omitted_numbers.insert(spot);
                }
                continue;
            }
            out.found.entry(spot).or_default().push(n);
            if spot.part.in_body() {
                out.by_block.entry(spot.part).or_default().push(n);
            }
            if let (Part::Table(t), None, None) = (spot.part, spot.textbox, spot.picture) {
                match (spot.row, spot.column) {
                    (Some(r), Some(k)) => out.cells.entry((t, r, k)).or_default().push(n),
                    (None, Some(k)) => out.columns.entry((t, k)).or_default().push(n),
                    _ => {}
                }
            }
        }
        out
    }

    fn at(&self, spot: Spot) -> &[usize] {
        self.found.get(&spot).map_or(&[], Vec::as_slice)
    }

    /// The changes of a table's columns `at` (0-based).
    fn on_columns(&self, table: usize, at: &Range<usize>) -> impl Iterator<Item = usize> {
        self.columns.range((table, at.start + 1)..(table, at.end + 1)).flat_map(|(_, list)| list).copied()
    }

    /// The changes of the cells of a table's row `r` at columns `at`
    /// (0-based).
    fn on_cells(&self, table: usize, r: usize, at: &Range<usize>) -> impl Iterator<Item = usize> {
        self.cells.range((table, r + 1, at.start + 1)..(table, r + 1, at.end + 1)).flat_map(|(_, list)| list).copied()
    }
}

/// Where drawing has got to in a paragraph, cell, or unit (a note, header,
/// footer, or text box): the changed words are ranges of all its text, and
/// its pictures and text boxes are numbered through it.
struct Flow<'a> {
    side: usize,
    spot: Spot,
    /// A unit's text is its paragraphs with text, text boxes included; a
    /// cell's is all its paragraphs without them.
    unit: bool,
    marks: &'a [(u32, u32)],
    /// All of the text is marked: it changed and shares too little with the
    /// other side's to mark words.
    whole: bool,
    /// Computed results are marked: the texts are the same, and only fields
    /// changed.
    fields: bool,
    /// The paragraphs whose numbering changed, as [`Pairing::numbered`] has
    /// them.
    renumbered: &'a [usize],
    /// The numbered paragraphs passed.
    numbered: usize,
    /// How far into the text, in UTF-16 units.
    at: u32,
    pictures: usize,
    boxes: usize,
}

impl Flow<'_> {
    fn counts(&self, p: &Paragraph) -> bool {
        !self.unit || !p.text.trim().is_empty()
    }

    /// Moves past a cell that is not drawn (merged into the one above).
    fn skip(&mut self, cell: &Cell) {
        let paragraphs = if self.unit { all_paragraphs(&cell.blocks) } else { cell_paragraphs(&cell.blocks) };
        for p in paragraphs {
            if self.counts(p) {
                self.at += units(&p.text) + 1;
            }
            self.numbered += usize::from(is_numbered(p));
            self.pictures += p.pictures.len();
            self.boxes += p.text_boxes.len();
        }
    }
}

/// A line of a table as one side draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Drawn {
    Row(usize),
    /// The other side has a row here.
    Gap,
    /// Rows left out of a long table.
    Left(Range<usize>),
}

/// A note, header, footer, or section with changes: its numbers, and what
/// it is on each side.
struct Unit {
    sides: [Option<Part>; 2],
    changes: Vec<usize>,
}

/// What a line of the body is to the reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    /// Nothing to see: the same, or different only in what Word computes.
    Same,
    Changed,
    /// Different in a way the comparison's filter left out.
    Filtered,
}

struct Page<'a> {
    changes: &'a [Change],
    pairing: &'a Pairing,
    sides: [Side<'a>; 2],
    /// The page's unit, by its place, for links to notes.
    unit_at: HashMap<(usize, Part), usize>,
    caps: Caps,
    /// What embedded pictures have left.
    room: Counter<usize>,
    /// Text was left out for size.
    trimmed: Counter<bool>,
}

impl<'a> Page<'a> {
    /// The class and numbers of an element the changes `list` sit on.
    fn target(&self, class: &str, list: &[usize]) -> String {
        self.target_as(class, list, true)
    }

    /// [`Self::target`], which shows what was added, removed, or moved as
    /// such only if it is the `whole` element.
    fn target_as(&self, class: &str, list: &[usize], whole: bool) -> String {
        if list.is_empty() {
            return format!(r#" class="{class}""#);
        }
        // A block added, removed, or moved says so over a change in it.
        let status = list.iter().map(|&n| self.changes[n].status).find(|s| whole && *s != Status::Changed);
        let numbers: Vec<String> = list.iter().map(usize::to_string).collect();
        format!(
            r#" class="{class} d {}" data-c="{}""#,
            status_class(status.unwrap_or(Status::Changed)),
            numbers.join(" ")
        )
    }

    /// Drawing at `spot` from the start, with the words its change marks.
    fn flow(&self, side: usize, spot: Spot, unit: bool) -> Flow<'a> {
        let here = || self.sides[side].at(spot).iter().map(|&n| &self.changes[n]);
        let change = here().find(|c| {
            c.status == Status::Changed && !matches!(c.kind, Kind::Numbering | Kind::Picture | Kind::Section)
        });
        let fields = change.is_some_and(only_fields);
        let marks = change.filter(|_| !fields).and_then(|c| c.marks.as_ref());
        let renumbered = here().find(|c| c.kind == Kind::Numbering).and_then(|c| self.pairing.numbered.get(&c.id));
        Flow {
            side,
            spot,
            unit,
            marks: marks.map_or(&[], |m| if side == BASE { &m.base } else { &m.other }),
            whole: change.is_some() && marks.is_none() && !fields,
            fields,
            renumbered: renumbered.map_or(&[], |at| &at[side]),
            numbered: 0,
            at: 0,
            pictures: 0,
            boxes: 0,
        }
    }

    /// A paragraph, with the pictures and text boxes that hang off it.
    /// `twin` is the paragraph opposite it in the body.
    fn paragraph(&self, out: &mut String, p: &Paragraph, flow: &mut Flow<'a>, twin: Option<&Paragraph>) {
        let mut class = String::from("p");
        if let Some(level) = p.outline {
            let _ = write!(class, " h h{}", level.min(4) + 1);
        }
        // The paragraph's own indent by half centimetres (284 twentieths of
        // a point), or a step for each list level; a class, since the
        // page's policy allows no inline style.
        let steps = match (p.indent, &p.numbering) {
            (0, Some(n)) if p.outline.is_none() => i32::from(n.level),
            (indent, _) => indent / 284,
        };
        if steps > 0 {
            let _ = write!(class, " i{}", steps.min(8));
            if p.indent == 0 {
                // A table cell has no room for the steps.
                class.push_str(" step");
            }
        }
        let heading = p
            .outline
            .map_or_else(String::new, |level| format!(r#" role="heading" aria-level="{}""#, (level + 2).min(9)));
        let _ = write!(out, r#"<div class="{class}"{heading}>"#);
        let edited = is_numbered(p) && flow.renumbered.binary_search(&flow.numbered).is_ok();
        flow.numbered += usize::from(is_numbered(p));
        if !p.label().is_empty() {
            let left_out = self.sides[flow.side].omitted_numbers.contains(&flow.spot);
            let automatic = !edited && !left_out && twin.is_some_and(|t| t.label() != p.label());
            let _ = write!(
                out,
                r#"<span class="no{}"{}>{}</span>"#,
                if edited {
                    " edited"
                } else if automatic {
                    " auto"
                } else {
                    ""
                },
                if automatic { r#" title="앞 문단에 따라 자동으로 바뀐 번호""# } else { "" },
                esc(p.label())
            );
        }
        out.push_str(r#"<span class="t">"#);
        let tag = if flow.side == BASE { "del" } else { "ins" };
        let all = [(0, u32::MAX)];
        let marks: &[(u32, u32)] = if !flow.counts(p) {
            &[]
        } else if flow.whole {
            &all
        } else {
            flow.marks
        };
        if flow.fields {
            push_text(out, p, &computed_units(p), 0, tag);
        } else {
            push_text(out, p, marks, flow.at, tag);
        }
        if flow.counts(p) {
            flow.at += units(&p.text) + 1;
        }
        for r in &p.notes {
            let Some(&n) = self.sides[flow.side].notes.get(&(r.kind, r.id.as_str())) else { continue };
            let word = if r.kind == NoteKind::Footnote { "각주" } else { "미주" };
            let _ = match self.unit_at.get(&(flow.side, Part::Note(r.kind, n))) {
                Some(unit) => {
                    write!(out, r##" <a class="nr" href="#u{unit}">{word} {n}</a>"##)
                }
                None => write!(out, r#" <span class="nr">{word} {n}</span>"#),
            };
        }
        out.push_str("</span></div>");
        for image in &p.pictures {
            self.picture(out, image, flow);
        }
        for text_box in &p.text_boxes {
            flow.boxes += 1;
            if flow.unit {
                out.push_str(r#"<div class="box">"#);
                self.blocks(out, &text_box.blocks, flow);
                out.push_str("</div>");
                continue;
            }
            let spot = Spot { textbox: Some(flow.boxes), ..flow.spot };
            let _ = write!(
                out,
                "<div{}><small>글상자 {}</small>",
                self.target("box", self.sides[flow.side].at(spot)),
                flow.boxes
            );
            let mut inner = self.flow(flow.side, spot, true);
            self.blocks(out, &text_box.blocks, &mut inner);
            self.details(out, &inner, &all_paragraphs(&text_box.blocks));
            out.push_str("</div>");
        }
    }

    fn blocks(&self, out: &mut String, blocks: &[Block], flow: &mut Flow<'a>) {
        for block in blocks {
            match block {
                Block::Paragraph(p) => self.paragraph(out, p, flow, None),
                Block::Table(t) => {
                    let rows = self.nested_rows(t, flow);
                    self.table(out, t, &rows, None, flow);
                }
            }
        }
    }

    /// The rows drawn of a table inside a cell or unit: up to the cap, and
    /// those holding a marked word, a changed number, or a changed picture or
    /// text box.
    fn nested_rows(&self, t: &Table, flow: &Flow<'a>) -> Vec<Drawn> {
        let most = self.caps.lone_rows;
        if t.rows.len() <= most {
            return (0..t.rows.len()).map(Drawn::Row).collect();
        }
        let found = &self.sides[flow.side].found;
        let mut ahead = Flow { ..*flow };
        let mut out = Vec::new();
        for (r, row) in t.rows.iter().enumerate() {
            let (at, numbered, pictures, boxes) = (ahead.at, ahead.numbered, ahead.pictures, ahead.boxes);
            row.cells.iter().for_each(|c| ahead.skip(c));
            let marked = flow.marks.get(flow.marks.partition_point(|m| m.1 <= at));
            let renumbered = flow.renumbered.get(flow.renumbered.partition_point(|k| *k < numbered));
            // Where all the text or every field is marked, there are no
            // ranges to look in.
            let holds = |what: fn(&Paragraph) -> bool| {
                let paragraphs = if flow.unit { all_paragraphs } else { cell_paragraphs };
                row.cells.iter().any(|c| paragraphs(&c.blocks).into_iter().any(what))
            };
            let keep = r < most
                || marked.is_some_and(|m| m.0 < ahead.at)
                || renumbered.is_some_and(|k| *k < ahead.numbered)
                || (flow.whole && holds(|p| !p.text.trim().is_empty()))
                || (flow.fields && holds(|p| !p.computed.is_empty()))
                || (pictures..ahead.pictures).any(|k| found.contains_key(&Spot { picture: Some(k + 1), ..flow.spot }))
                || (!flow.unit
                    && (boxes..ahead.boxes).any(|k| found.contains_key(&Spot { textbox: Some(k + 1), ..flow.spot })));
            if keep { out.push(Drawn::Row(r)) } else { leave_out(&mut out, r) }
        }
        out
    }

    /// What changed and its text does not show: the fields, and how the
    /// paragraphs are numbered.
    fn details(&self, out: &mut String, flow: &Flow<'_>, paragraphs: &[&Paragraph]) {
        if flow.fields {
            let fields = paragraphs.iter().flat_map(|p| &p.fields).filter(|f| f.computed);
            let codes: Vec<&str> = fields.map(|f| f.instruction.trim()).collect();
            let codes = if codes.is_empty() { "필드 없음".to_owned() } else { short(&codes.join(", "), 300) };
            let _ = write!(out, r#"<div class="nf"><small>필드 지정 변경</small><span>{}</span></div>"#, esc(&codes));
        }
        let here = self.sides[flow.side].at(flow.spot);
        if !here.iter().any(|&n| self.changes[n].kind == Kind::Numbering) {
            return;
        }
        out.push_str(r#"<div class="nf"><small>번호 형식</small>"#);
        let mut none = true;
        let numbered = paragraphs.iter().filter(|p| is_numbered(p)).filter_map(|p| p.numbering.as_deref());
        for (_, n) in numbered.enumerate().filter(|(k, _)| flow.renumbered.binary_search(k).is_ok()) {
            none = false;
            let _ = write!(out, "<span>{}</span>", esc(&describe_numbering(n)));
        }
        out.push_str(if none { "<span>번호 없음</span></div>" } else { "</div>" });
    }

    /// A picture: what it is, and the picture itself where it changed.
    fn picture(&self, out: &mut String, image: &Image, flow: &mut Flow<'_>) {
        flow.pictures += 1;
        let list = self.sides[flow.side].at(Spot { picture: Some(flow.pictures), ..flow.spot });
        let _ = write!(out, "<figure{}>", self.target("pic", list));
        let mut facts = vec![format!("그림 {}", flow.pictures)];
        match image {
            Image::Embedded(hash) => {
                let part = self.sides[flow.side].doc.images.get(hash);
                if let Some(r) = part.and_then(|p| p.raster) {
                    facts.push(r.media.trim_start_matches("image/").to_uppercase());
                    facts.push(format!("{} × {} 픽셀", r.width, r.height));
                }
                if let Some(p) = part {
                    facts.push(format!("{}바이트", grouped(p.bytes)));
                }
                let data = part.and_then(|p| p.raster.zip(p.data.as_ref()));
                if list.is_empty() {
                    // Both sides show the same picture.
                } else if let Some((r, data)) = data.filter(|(_, d)| d.len() <= self.room.get()) {
                    self.room.set(self.room.get() - data.len());
                    let _ = write!(
                        out,
                        r#"<img alt="{}" width="{}" height="{}" src="data:{};base64,{}">"#,
                        facts[0],
                        r.width,
                        r.height,
                        r.media,
                        base64(data)
                    );
                } else {
                    facts.push("그림은 싣지 않음".to_owned());
                }
                facts.push(format!("식별값 {hash:016x}"));
            }
            Image::Linked(target) => facts.push(format!("연결된 그림: {}", short(target, 300))),
            Image::Missing => facts.push("파일에 그림이 없음".to_owned()),
        }
        let _ = write!(out, "<figcaption>{}</figcaption></figure>", esc(&facts.join(" · ")));
    }

    /// A table's `rows` as a grid. `top` is the table's number when its
    /// cells are compared one by one, and whether the rows left out have the
    /// same opposite them; otherwise its text is part of what `flow` draws.
    fn table(&self, out: &mut String, t: &Table, rows: &[Drawn], top: Option<(usize, bool)>, flow: &mut Flow<'a>) {
        let (top, same_rows) = (top.map(|t| t.0), top.is_some_and(|t| t.1));
        let side = flow.side;
        let grid = starts(t);
        let width = grid.iter().filter_map(|r| r.last()).map(|(at, c)| at + span(c)).max().unwrap_or(0);
        // Whether a cell continues the one above it at `column`: Word joins
        // cells with the same edges.
        let merged = |r: usize, column: usize, columns: usize| {
            let at = grid[r].binary_search_by_key(&column, |(at, _)| *at);
            at.is_ok_and(|k| grid[r][k].1.merged_up && span(grid[r][k].1) == columns)
        };
        // The next line that is not a gap, from each line on.
        let mut solid = vec![rows.len(); rows.len() + 1];
        for k in (0..rows.len()).rev() {
            solid[k] = if rows[k] == Drawn::Gap { solid[k + 1] } else { k };
        }
        // The cells reaching down past the line before, by their first
        // column: how many columns they cover, and the line they end at.
        let mut above: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        let mut labelled = HashSet::new();
        out.push_str(r#"<div class="tw"><table>"#);
        let mut line = 0;
        while line < rows.len() {
            above.retain(|_, (_, end)| *end > line);
            let r = match &rows[line] {
                Drawn::Row(r) => *r,
                Drawn::Gap => {
                    // One cell over a run of gaps: no cell ends inside it.
                    let end = solid[line].min(line + MAX_ROWSPAN);
                    let text = r#"<span class="sr">이 문서에 없는 행</span>"#;
                    free_cells(out, "gap", &above, width, end - line, text);
                    for _ in line + 1..end {
                        out.push_str(r#"<tr class="gap"></tr>"#);
                    }
                    line = end;
                    continue;
                }
                Drawn::Left(left) => {
                    self.trimmed.set(true);
                    let what = if same_rows { "같은" } else { "나머지" };
                    free_cells(out, "left", &above, width, 1, &format!("{what} 행 {}개 생략", left.len()));
                    if top.is_none() {
                        t.rows[left.clone()].iter().flat_map(|r| &r.cells).for_each(|c| flow.skip(c));
                    }
                    line += 1;
                    continue;
                }
            };
            let this = &self.sides[side];
            let on_row = top.map_or(&[][..], |n| this.at(Spot { row: Some(r + 1), ..Spot::of(Part::Table(n)) }));
            let _ = write!(out, "<tr{}>", self.target("", on_row));
            if let Some((first, _)) = grid[r].first().filter(|(first, _)| *first > 0) {
                let list: Vec<usize> = top.map_or_else(Vec::new, |n| this.on_columns(n, &(0..*first)).collect());
                let _ = write!(out, r#"<td{} colspan="{first}"></td>"#, self.target("void", &list));
            }
            let mut first = true;
            for &(column, cell) in &grid[r] {
                let columns = span(cell);
                if cell.merged_up && above.get(&column).is_some_and(|(covered, _)| *covered == columns) {
                    if top.is_none() {
                        flow.skip(cell);
                    }
                    continue;
                }
                // Down to the last line of a cell merged with this one,
                // over any lines drawn between.
                let (mut end, mut next) = (line + 1, r + 1);
                loop {
                    let k = solid[end];
                    match rows.get(k) {
                        Some(Drawn::Row(x)) if *x == next && merged(next, column, columns) => next += 1,
                        Some(Drawn::Left(left))
                            if left.start == next && left.clone().all(|x| merged(x, column, columns)) =>
                        {
                            next = left.end;
                        }
                        _ => break,
                    }
                    end = k + 1;
                }
                if end > line + 1 {
                    above.insert(column, (columns, end));
                }
                // What changed in the cell, wherever in it the comparison
                // places it. Only a column starting here colours it.
                let covers = column..column + columns;
                let (mut list, mut on_columns, mut starts) = (Vec::new(), Vec::new(), false);
                if let Some(n) = top {
                    starts = this.columns.contains_key(&(n, column + 1));
                    on_columns.extend(this.on_columns(n, &covers));
                    list.extend((r..next).flat_map(|x| this.on_cells(n, x, &covers)));
                }
                list.extend(&on_columns);
                list.sort_unstable();
                list.dedup();
                let mut attributes = self.target_as("", &list, starts);
                for (name, n) in [("colspan", columns), ("rowspan", (end - line).min(MAX_ROWSPAN))] {
                    if n > 1 {
                        let _ = write!(attributes, r#" {name}="{n}""#);
                    }
                }
                let _ = write!(out, "<td{attributes}>");
                on_columns.retain(|n| labelled.insert(*n));
                let on_row = if std::mem::take(&mut first) { on_row } else { &[] };
                for (what, changes) in [("행", on_row), ("열", on_columns.as_slice())] {
                    for &n in changes {
                        let status = self.changes[n].status;
                        let _ = write!(
                            out,
                            r#"<small class="chip {}">{what} {}</small>"#,
                            status_class(status),
                            status_word(status)
                        );
                    }
                }
                if cell.merged_up {
                    // Its first row was left out.
                    out.push_str(r#"<small class="chip">위 셀에서 이어짐</small>"#);
                }
                if let Some(n) = top {
                    let own = Spot { row: Some(r + 1), column: Some(column + 1), ..Spot::of(Part::Table(n)) };
                    let mut inner = self.flow(side, own, false);
                    self.blocks(out, &cell.blocks, &mut inner);
                    self.details(out, &inner, &cell_paragraphs(&cell.blocks));
                } else {
                    self.blocks(out, &cell.blocks, flow);
                }
                out.push_str("</td>");
            }
            out.push_str("</tr>");
            line += 1;
        }
        out.push_str("</table></div>");
    }

    /// The lines of a body table on one side: opposite its pair's, so a
    /// row only the other side has leaves a gap, or its own rows alone. A
    /// long table keeps its first rows and those with or near a change; what
    /// is left out is left out of both sides alike.
    fn table_lines(&self, side: usize, tables: [Option<usize>; 2], rows: usize) -> Vec<Drawn> {
        let paired = tables[BASE].zip(tables[OTHER]).and_then(|pair| self.pairing.tables.get(&pair));
        let alone = |r| {
            let (base, other) = if side == BASE { (Some(r), None) } else { (None, Some(r)) };
            Line { base, other, status: Status::Same, twin: None }
        };
        let (lines, most, head) = match paired {
            Some(lines) => (Cow::Borrowed(lines.as_slice()), self.caps.rows, HEAD_ROWS),
            None => (Cow::Owned((0..rows).map(alone).collect()), self.caps.lone_rows, self.caps.lone_rows),
        };
        let changed = |line: &Line| {
            line.status != Status::Same
                || [(BASE, line.base), (OTHER, line.other)].iter().any(|&(s, r)| {
                    r.zip(tables[s]).is_some_and(|(r, table)| self.sides[s].rows.contains(&(table, r + 1)))
                })
        };
        let keep = if lines.len() > most {
            let mut keep = near(&lines.iter().map(changed).collect::<Vec<_>>());
            keep[..head].fill(true);
            self.keep_columns(&mut keep, &lines, tables);
            keep
        } else {
            vec![true; lines.len()]
        };
        let mut out = Vec::new();
        for (line, keep) in lines.iter().zip(keep) {
            let row = if side == BASE { line.base } else { line.other };
            match row {
                Some(r) if keep => out.push(Drawn::Row(r)),
                Some(r) => leave_out(&mut out, r),
                None => out.push(Drawn::Gap),
            }
        }
        out
    }

    /// Keeps a row showing each changed column of a long table: the rows
    /// kept may all be too short to reach it.
    fn keep_columns(&self, keep: &mut [bool], lines: &[Line], tables: [Option<usize>; 2]) {
        for side in [BASE, OTHER] {
            let this = &self.sides[side];
            let Some(number) = tables[side] else { continue };
            let mut missing: BTreeSet<usize> =
                this.columns.range((number, 0)..(number + 1, 0)).map(|((_, column), _)| column - 1).collect();
            if missing.is_empty() {
                continue;
            }
            let at = this.parts.iter().position(|p| *p == Part::Table(number));
            let Some(Block::Table(t)) = at.map(|at| &this.doc.body[at]) else { continue };
            let grid = starts(t);
            for kept in [true, false] {
                for (k, line) in lines.iter().enumerate() {
                    let row = if side == BASE { line.base } else { line.other };
                    let Some(row) = row.filter(|_| keep[k] == kept) else { continue };
                    let void = grid[row].first().map_or(0, |(at, _)| *at);
                    let cells = grid[row].iter().map(|(at, c)| (*at, at + span(c)));
                    for (from, to) in std::iter::once((0, void)).chain(cells) {
                        while let Some(column) = missing.range(from..to).next().copied() {
                            missing.remove(&column);
                            keep[k] = true;
                        }
                    }
                }
            }
        }
    }

    /// A body block on one side. `tables` are the numbers of the two tables
    /// when it is one of a pair.
    fn body_block(
        &self,
        out: &mut String,
        side: usize,
        at: usize,
        twin: Option<&'a Block>,
        tables: [Option<usize>; 2],
    ) {
        let this = &self.sides[side];
        let spot = Spot::of(this.parts[at]);
        let _ = write!(out, "<div{}>", self.target(side_class(side), this.at(spot)));
        let mut flow = self.flow(side, spot, false);
        match &this.doc.body[at] {
            Block::Paragraph(p) => {
                let twin = twin.and_then(|b| if let Block::Paragraph(p) = b { Some(p) } else { None });
                self.paragraph(out, p, &mut flow, twin);
                self.details(out, &flow, &[p]);
            }
            Block::Table(t) => {
                let lines = self.table_lines(side, tables, t.rows.len());
                let same_rows =
                    [BASE, OTHER].iter().all(|&s| tables[s].is_some_and(|n| !self.sides[s].reshaped.contains(&n)));
                self.table(out, t, &lines, tables[side].map(|n| (n, same_rows)), &mut flow);
            }
        }
        out.push_str("</div>");
    }

    fn table_number(&self, side: usize, at: Option<usize>) -> Option<usize> {
        at.and_then(|at| if let Part::Table(n) = self.sides[side].parts[at] { Some(n) } else { None })
    }

    /// The gutter between the columns: a button for each change, or one for
    /// all of a table's.
    /// `omitted` says that others were left out of the list.
    fn tags(&self, out: &mut String, list: &[usize], table: bool, omitted: bool) {
        out.push_str(r#"<div class="mid">"#);
        let button = |out: &mut String, class: &str, list: &[usize], text: &str, title: &str| {
            let numbers: Vec<String> = list.iter().map(usize::to_string).collect();
            let _ = write!(
                out,
                r#"<button type="button" class="tag {class}" data-c="{}" title="{title}">{text}</button>"#,
                numbers.join(" ")
            );
        };
        if table && list.len() > TABLE_TAGS {
            let title = format!("{}–{}번째 차이", list[0] + 1, list[list.len() - 1] + 1);
            button(out, "chg", list, &format!("표 {}건", list.len()), &title);
        } else {
            for &n in list {
                let c = &self.changes[n];
                let (what, at) = label(c);
                let class = if c.kind == Kind::Numbering { "num" } else { status_class(c.status) };
                button(out, class, &[n], &what, format!("{}번째 차이 {at}", n + 1).trim_end());
            }
        }
        if omitted {
            out.push_str(
                r#"<small class="cut" title="고르지 않은 종류의 차이가 여기에 더 있습니다">표시 제외</small>"#,
            );
        }
        out.push_str("</div>");
    }

    /// The changes on a body line, in order.
    fn on_line(&self, line: &Line) -> Vec<usize> {
        let mut out: Vec<usize> = [(BASE, line.base), (OTHER, line.other)]
            .into_iter()
            .filter_map(|(s, at)| self.sides[s].by_block.get(&self.sides[s].parts[at?]))
            .flatten()
            .copied()
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// A line's block: the other side's, or the base's when only it has one.
    fn block(&self, line: &Line) -> &'a Block {
        match (line.base, line.other) {
            (_, Some(at)) => &self.sides[OTHER].doc.body[at],
            (Some(at), None) => &self.sides[BASE].doc.body[at],
            (None, None) => unreachable!("a line has a side"),
        }
    }

    /// Whether the list left out a change on this line.
    fn omits(&self, line: &Line) -> bool {
        [(BASE, line.base), (OTHER, line.other)].into_iter().any(|(s, at)| {
            let side = &self.sides[s];
            at.is_some_and(|at| side.omitted_in.contains(&(side.parts[at], None)))
        })
    }

    fn row_of(&self, line: &Line) -> Row {
        if !self.on_line(line).is_empty() {
            Row::Changed
        } else if self.omits(line) {
            Row::Filtered
        } else {
            Row::Same
        }
    }

    /// A line of the body as a row; `n` is its number, and `moved` the row
    /// its moved counterpart is.
    fn row(&self, out: &mut String, n: usize, line: &Line, row: Row, moved: Option<usize>) {
        let list = self.on_line(line);
        let class = match row {
            Row::Same => "same",
            Row::Filtered | Row::Changed => "dif",
        };
        let _ = write!(out, r#"<div class="row {class}" id="r{n}">"#);
        let at = [line.base, line.other];
        let tables = [self.table_number(BASE, line.base), self.table_number(OTHER, line.other)];
        let twin = |s: usize| line.twin.filter(|_| at[s].is_none()).map(|t| &self.sides[s].doc.body[t]);
        for side in [BASE, OTHER] {
            let opposite = 1 - side;
            if let Some(block) = at[side] {
                let facing = at[opposite].map(|t| &self.sides[opposite].doc.body[t]).or_else(|| twin(opposite));
                self.body_block(out, side, block, facing, tables);
            } else {
                self.gap(out, side, line, row, moved);
            }
            if side == BASE {
                self.tags(out, &list, matches!(self.block(line), Block::Table(_)), self.omits(line));
            }
        }
        out.push_str("</div>");
    }

    /// The side of a row that has no block of its own.
    fn gap(&self, out: &mut String, side: usize, line: &Line, row: Row, moved: Option<usize>) {
        let class = side_class(side);
        if let Some(to) = moved.filter(|_| row != Row::Same) {
            let _ = write!(
                out,
                r##"<div class="{class} gap"><a class="to" href="#r{to}">{}</a>"##,
                if side == BASE { "원래 위치로" } else { "옮긴 위치로" }
            );
            // A paragraph moved and edited shows its old words beside the
            // new ones, as a paragraph edited in place does.
            let from = line.twin.filter(|_| side == BASE);
            if let Some((at, Block::Paragraph(p))) = from.map(|at| (at, &self.sides[BASE].doc.body[at])) {
                let part = self.sides[BASE].parts[at];
                let flow = self.flow(BASE, Spot::of(part), false);
                if flow.whole || !flow.marks.is_empty() {
                    out.push_str(r#"<div class="echo"><small>옮기기 전 문구</small><div class="p"><span class="t">"#);
                    push_text(out, p, if flow.whole { &[(0, u32::MAX)] } else { flow.marks }, 0, "del");
                    out.push_str("</span></div></div>");
                }
            }
            out.push_str("</div>");
        } else if row == Row::Same {
            let _ = write!(out, r#"<div class="{class} none"><small>자동 생성 항목</small></div>"#);
        } else {
            let file = if side == BASE { "기준 문서에 없음" } else { "비교 문서에 없음" };
            let _ = write!(out, r#"<div class="{class} gap"><span class="sr">{file}</span></div>"#);
        }
    }

    /// A note, header, footer, or section that changed, with both values.
    fn unit(&self, out: &mut String, n: usize, unit: &Unit) {
        let _ = write!(out, r#"<div class="row dif" id="u{n}">"#);
        for side in [BASE, OTHER] {
            match unit.sides[side] {
                None => {
                    let file = if side == BASE { "기준 문서에 없음" } else { "비교 문서에 없음" };
                    let _ =
                        write!(out, r#"<div class="{} gap"><span class="sr">{file}</span></div>"#, side_class(side));
                }
                Some(Part::Section(k)) => self.section(out, side, k, unit),
                Some(part) => {
                    let spot = Spot { unit: Some(n), ..Spot::of(part) };
                    let _ = write!(
                        out,
                        "<div{}><small>{}</small>",
                        self.target(side_class(side), self.sides[side].at(spot)),
                        part_name(part)
                    );
                    let blocks = self.unit_blocks(side, part);
                    let mut flow = self.flow(side, spot, true);
                    self.blocks(out, blocks, &mut flow);
                    self.details(out, &flow, &all_paragraphs(blocks));
                    out.push_str("</div>");
                }
            }
            if side == BASE {
                let omits =
                    |s: usize| unit.sides[s].is_some_and(|part| self.sides[s].omitted_in.contains(&(part, Some(n))));
                self.tags(out, &unit.changes, false, omits(BASE) || omits(OTHER));
            }
        }
        out.push_str("</div>");
    }

    fn unit_blocks(&self, side: usize, part: Part) -> &'a [Block] {
        let doc = self.sides[side].doc;
        match part {
            Part::Note(NoteKind::Footnote, n) => doc.footnotes.get(n - 1).map_or(&[], |x| &x.blocks),
            Part::Note(NoteKind::Endnote, n) => doc.endnotes.get(n - 1).map_or(&[], |x| &x.blocks),
            Part::Header { footer, section, slot } => {
                let stories = if footer { &doc.footers } else { &doc.headers };
                let story = doc.header_in(footer, section - 1, slot).and_then(|k| stories.get(k));
                story.map_or(&[], |s| &s.blocks)
            }
            _ => &[],
        }
    }

    /// A section's page setup: what differs from the other side's, or all
    /// of it when only one side has the section.
    fn section(&self, out: &mut String, side: usize, k: usize, unit: &Unit) {
        let setup = |side: usize| {
            let section = unit.sides[side].and(self.sides[side].doc.sections.get(k - 1));
            section.map(page_setup).unwrap_or_default()
        };
        let (here, there) = (setup(side), setup(1 - side));
        let tag = if side == BASE { "del" } else { "ins" };
        let _ = write!(
            out,
            "<div{}><small>{}</small><dl>",
            self.target(side_class(side), &unit.changes),
            part_name(Part::Section(k))
        );
        for (name, value) in &here {
            if there.iter().any(|(n, v)| n == name && v == value) {
                continue;
            }
            let value = esc(value);
            let _ = if there.is_empty() {
                write!(out, "<dt>{name}</dt><dd>{value}</dd>")
            } else {
                write!(out, "<dt>{name}</dt><dd><{tag}>{value}</{tag}></dd>")
            };
        }
        out.push_str("</dl></div>");
    }
}

const fn side_class(side: usize) -> &'static str {
    if side == BASE { "side b" } else { "side o" }
}

fn span(cell: &Cell) -> usize {
    (cell.span as usize).clamp(1, MAX_SPAN)
}

/// Leaves out row `r`, with the rows just before it if those are too.
fn leave_out(out: &mut Vec<Drawn>, r: usize) {
    let end = r + 1;
    match out.last_mut() {
        Some(Drawn::Left(left)) if left.end == r => left.end = end,
        _ => out.push(Drawn::Left(r..end)),
    }
}

/// Each row's cells with the grid column they start in.
fn starts(t: &Table) -> Vec<Vec<(usize, &Cell)>> {
    t.rows
        .iter()
        .map(|r| {
            let mut column = (r.before as usize).min(MAX_SPAN);
            let place = |c| {
                let at = column;
                column += span(c);
                (at, c)
            };
            r.cells.iter().map(place).collect()
        })
        .collect()
}

/// A table row of cells over the columns no cell in `above` covers, the
/// first with `text`.
fn free_cells(
    out: &mut String,
    class: &str,
    above: &BTreeMap<usize, (usize, usize)>,
    width: usize,
    rows: usize,
    text: &str,
) {
    let _ = write!(out, r#"<tr class="{class}">"#);
    let (mut from, mut text) = (0, text);
    for (column, columns) in above.iter().map(|(at, (n, _))| (*at, *n)).chain([(width, 0)]) {
        while column > from {
            let rowspan = if rows > 1 { format!(r#" rowspan="{rows}""#) } else { String::new() };
            let columns = (column - from).min(MAX_COLSPAN);
            let _ = write!(out, r#"<td colspan="{columns}"{rowspan}>{}</td>"#, std::mem::take(&mut text));
            from += columns;
        }
        from = column + columns;
    }
    out.push_str("</tr>");
}

/// The computed results of a paragraph, in UTF-16 units of its text.
fn computed_units(p: &Paragraph) -> Vec<(u32, u32)> {
    let (mut at, mut unit) = (0, 0);
    let mut to = |byte: usize| {
        unit += units(&p.text[at..byte]);
        at = byte;
        unit
    };
    p.computed.iter().map(|r| (to(r.start), to(r.end))).collect()
}

/// Which items are marked or within [`CONTEXT`] of one that is.
fn near(marked: &[bool]) -> Vec<bool> {
    let mut out = marked.to_vec();
    for (k, _) in marked.iter().enumerate().filter(|(_, m)| **m) {
        out[k.saturating_sub(CONTEXT)..(k + CONTEXT + 1).min(marked.len())].fill(true);
    }
    out
}

/// A number with its thousands apart.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (k, c) in digits.chars().enumerate() {
        if k > 0 && (digits.len() - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn part_name(part: Part) -> String {
    match part {
        Part::Note(NoteKind::Footnote, n) => format!("각주 {n}"),
        Part::Note(NoteKind::Endnote, n) => format!("미주 {n}"),
        Part::Header { footer, section, slot } => {
            let slot = match slot {
                HeaderType::Default => "기본",
                HeaderType::First => "첫 쪽",
                HeaderType::Even => "짝수 쪽",
            };
            format!("{} · {section}구역 · {slot}", if footer { "바닥글" } else { "머리글" })
        }
        Part::Section(n) => format!("{n}구역"),
        Part::Paragraph(n) => format!("문단 {n}"),
        Part::Table(n) => format!("표 {n}"),
    }
}

/// What [`Section::describe`] compares, one property at a time: lengths in
/// points, exact, with millimetres beside them.
fn page_setup(s: &Section) -> Vec<(&'static str, String)> {
    let points = |twips: i64| {
        let text = format!("{:.2}", twips as f64 / 20.0);
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    let mm = |twips: i64| format!("{:.1}", twips as f64 * 25.4 / 1440.0);
    let mut out = vec![("방향", if s.landscape { "가로" } else { "세로" }.to_owned())];
    out.push((
        "용지",
        s.page.map_or_else(
            || "지정 안 함".to_owned(),
            |(w, h)| {
                let (w, h) = (i64::from(w), i64::from(h));
                format!("{} × {} pt ({} × {} mm)", points(w), points(h), mm(w), mm(h))
            },
        ),
    ));
    let names = ["위 여백", "오른쪽 여백", "아래 여백", "왼쪽 여백", "머리글 위치", "바닥글 위치", "제본 여백"];
    for (k, name) in names.into_iter().enumerate() {
        let value = s.margins.map(|m| i64::from(m[k]));
        out.push((name, value.map_or_else(|| "지정 안 함".to_owned(), |v| format!("{} pt ({} mm)", points(v), mm(v)))));
    }
    out.push((
        "단",
        match (s.columns, s.column_space) {
            (1, _) => "1단".to_owned(),
            (n, Some(space)) => format!("{n}단, 간격 {} pt", points(space.into())),
            (n, None) => format!("{n}단"),
        },
    ));
    out.push(("첫 쪽 머리글·바닥글", if s.title_page { "다르게" } else { "같게" }.to_owned()));
    out.push(("구역 시작", s.start.as_deref().unwrap_or("nextPage").to_owned()));
    out
}

/// The notes, headers, footers, and sections with changes, in the order the
/// comparison lists them.
struct Units<'a> {
    list: Vec<Unit>,
    by_name: HashMap<&'a str, usize>,
}

impl<'a> Units<'a> {
    fn new(changes: &'a [Change]) -> Self {
        let mut out = Units { list: Vec::new(), by_name: HashMap::new() };
        for (n, c) in changes.iter().enumerate() {
            let Some(name) = unit_name(&c.id) else { continue };
            let mut parts = name.split(':');
            let (Some(part), Some(base), Some(other)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let k = *out.by_name.entry(name).or_insert_with(|| {
                out.list.push(Unit { sides: [base, other].map(|side| Spot::named(part, side)), changes: Vec::new() });
                out.list.len() - 1
            });
            out.list[k].changes.push(n);
        }
        out
    }

    /// The number of the unit a change is in, if it has a listed change.
    fn of(&self, id: &str) -> Option<usize> {
        unit_name(id).and_then(|name| self.by_name.get(name)).copied()
    }
}

/// A unit's changes' ids share all but the last part (`note:f1:f1:`), which
/// names the unit on each side.
fn unit_name(id: &str) -> Option<&str> {
    id.rsplit_once(':').map(|(name, _)| name).filter(|name| !name.starts_with("body:"))
}

/// An outline entry: a heading, or a group after the body.
struct Entry {
    href: String,
    level: u8,
    title: String,
    changes: usize,
}

fn render_within(
    comparison: &Comparison,
    base: &Document,
    other: &Document,
    report: &Report<'_>,
    caps: Caps,
) -> String {
    let changes = &comparison.changes;
    let units = Units::new(changes);
    let omitted = &comparison.pairing.omitted;
    let mut unit_at = HashMap::new();
    for (n, unit) in units.list.iter().enumerate() {
        for side in [BASE, OTHER] {
            if let Some(part) = unit.sides[side] {
                unit_at.entry((side, part)).or_insert(n);
            }
        }
    }
    let page = Page {
        changes,
        pairing: &comparison.pairing,
        sides: [(base, BASE), (other, OTHER)].map(|(doc, side)| Side::new(doc, changes, omitted, &units, side)),
        unit_at,
        caps,
        room: Counter::new(caps.pictures),
        trimmed: Counter::new(false),
    };

    let mut main = String::new();
    let mut outline = body(&mut main, &page, &comparison.pairing.body);
    groups(&mut main, &page, &units.list, &mut outline);

    let title = format!("{} ↔ {}", report.base, report.other);
    let mut out = String::with_capacity(main.len() + STYLE.len() + SCRIPT.len() + (1 << 14));
    let _ = write!(
        out,
        concat!(
            r#"<!doctype html><html lang="ko"><head><meta charset="utf-8">"#,
            r#"<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; "#,
            r#"style-src 'sha256-{}'; script-src 'sha256-{}'; base-uri 'none'; form-action 'none'">"#,
            r#"<meta name="viewport" content="width=device-width,initial-scale=1"><title>{}</title><style>{}</style></head>"#
        ),
        STYLE_HASH,
        SCRIPT_HASH,
        esc(&title),
        STYLE
    );
    // The script's words for each change: `label`'s, never a document's.
    let labels: Vec<String> = changes.iter().map(label).map(|(what, at)| format!("{what} {at}")).collect();
    let labels: Vec<&str> = labels.iter().map(|l| l.trim_end()).collect();
    let _ = write!(out, r#"<body data-l="{}">"#, labels.join("|"));
    header(&mut out, comparison, report);
    out.push_str(r#"<div class="work"><nav id="toc" aria-label="목차">"#);
    for e in &outline {
        let _ = write!(
            out,
            r#"<a href="{}" class="l{}{}"><span>{}</span>{}</a>"#,
            e.href,
            e.level.min(5),
            if e.changes == 0 { "" } else { " has" },
            esc(&e.title),
            if e.changes == 0 { String::new() } else { format!(r#"<b title="차이 {0}건">{0}</b>"#, e.changes) }
        );
    }
    let _ = write!(
        out,
        concat!(
            r#"</nav><main><div class="names"><div class="b"><small>기준</small>{}{}</div><div class="mid"></div>"#,
            r#"<div class="o"><small>비교</small>{}{}</div></div>"#
        ),
        esc(report.base),
        view_note(base),
        esc(report.other),
        view_note(other)
    );
    if changes.is_empty() && comparison.omitted.is_empty() {
        let _ = write!(
            out,
            r#"<p class="clean"><b>차이가 없습니다.</b> 두 문서의 내용이 같습니다.{}</p>"#,
            if comparison.summary.computed > 0 { " Word가 자동으로 계산한 값만 다릅니다." } else { "" }
        );
    }
    out.push_str(&main);
    let _ = write!(
        out,
        concat!(
            r#"<footer>빈 문단과 {} 각주·미주, 머리글·바닥글, 쪽 설정은 싣지 않습니다. "#,
            r#"서식은 글에 직접 준 굵게·기울임·밑줄만 보이며 비교하지 않습니다.{}</footer></main></div>"#,
            "<script>{}</script></body></html>\n"
        ),
        if omitted.is_empty() { "바뀌지 않은" } else { "바뀌지 않았거나 표시에서 제외한" },
        if page.trimmed.get() {
            " 파일이 커지지 않도록 내용 일부를 생략했고, 생략한 자리에 표시했습니다."
        } else {
            ""
        },
        SCRIPT
    );
    out
}

/// Which text of a document with tracked changes is shown.
fn view_note(doc: &Document) -> String {
    if doc.revisions.is_empty() {
        return String::new();
    }
    let view = match doc.view {
        View::Accept => "추적된 변경 적용 후",
        View::Reject => "추적된 변경 적용 전",
    };
    format!(r#" <span class="view">({view})</span>"#)
}

/// The body's rows: changed ones with a little around them and the heading
/// above, and the rest in folds. Returns the outline.
fn body(out: &mut String, page: &Page<'_>, lines: &[Line]) -> Vec<Entry> {
    let rows: Vec<Row> = lines.iter().map(|l| page.row_of(l)).collect();
    // Where each block is drawn, for the links between the two places of a
    // moved one.
    let at = |side: usize| -> HashMap<usize, usize> {
        let place = |l: &Line| if side == BASE { l.base } else { l.other };
        lines.iter().enumerate().filter_map(|(n, l)| place(l).map(|at| (at, n))).collect()
    };
    let drawn = [at(BASE), at(OTHER)];
    let moved = |l: &Line| {
        l.twin.and_then(|t| if l.base.is_some() { drawn[OTHER].get(&t) } else { drawn[BASE].get(&t) }).copied()
    };
    let heading = |l: &Line| match page.block(l) {
        Block::Paragraph(p) if !p.text.trim().is_empty() => p.outline.map(|level| (level, p.title())),
        _ => None,
    };
    let titles: Vec<Option<(u8, String)>> = lines.iter().map(heading).collect();

    let mut open = near(&rows.iter().map(|r| *r != Row::Same).collect::<Vec<_>>());
    let mut above = None;
    for n in 0..lines.len() {
        if titles[n].is_some() {
            above = Some(n);
        } else if let Some(h) = above.filter(|_| rows[n] != Row::Same) {
            open[h] = true;
        }
    }
    // A short run stays open: its fold would take as much room.
    for run in open.chunk_by_mut(|a, b| a == b) {
        if run.len() < MIN_FOLD {
            run.fill(true);
        }
    }
    // The element an outline link leads to: a row, or the note standing for
    // rows left out.
    let mut targets: Vec<usize> = (0..lines.len()).collect();
    let mut n = 0;
    while n < lines.len() {
        if open[n] {
            page.row(out, n, &lines[n], rows[n], moved(&lines[n]));
            n += 1;
            continue;
        }
        let end = (n..lines.len()).find(|&k| open[k]).unwrap_or(lines.len());
        let mut inside = titles[n..end].iter().flatten().map(|(_, t)| esc(&short(t, 40)));
        let first = inside.next();
        let range = match (first, inside.next_back()) {
            (Some(a), Some(b)) => format!(" <span>{a} – {b}</span>"),
            (Some(a), None) => format!(" <span>{a}</span>"),
            (None, _) => String::new(),
        };
        if out.len() >= page.caps.page {
            page.trimmed.set(true);
            targets[n..end].fill(n);
            let count = end - n;
            let _ = write!(out, r#"<p class="omit" id="r{n}">바뀌지 않은 문단·표 {count}개 생략{range}</p>"#);
        } else {
            let _ = write!(out, r#"<details class="fold"><summary>바뀌지 않은 문단·표 {}개{range}</summary>"#, end - n);
            for k in n..end {
                page.row(out, k, &lines[k], rows[k], moved(&lines[k]));
            }
            out.push_str("</details>");
        }
        n = end;
    }

    let mut outline: Vec<Entry> = Vec::new();
    // A moved block counts, and a moved heading stands, where it went.
    let left = |l: &Line| l.status == Status::Moved && l.other.is_none();
    let opening = lines.iter().zip(&titles).take_while(|(l, title)| title.is_none() || left(l)).count();
    if opening > 0 {
        outline
            .push(Entry { href: format!("#r{}", targets[0]), level: 0, title: "문서 시작".to_owned(), changes: 0 });
    }
    let lowest = titles.iter().flatten().map(|(level, _)| *level).min().unwrap_or(0);
    for (n, line) in lines.iter().enumerate() {
        if let Some((level, title)) = titles[n].as_ref().filter(|_| !left(line)) {
            outline.push(Entry {
                href: format!("#r{}", targets[n]),
                level: level - lowest,
                title: short(title, 120),
                changes: 0,
            });
        }
        // A moved table may also have lost a cell or picture, shown only
        // where it was.
        let counted = |n: &&usize| !left(line) || page.changes[**n].other.is_none();
        if let Some(entry) = outline.last_mut() {
            entry.changes += page.on_line(line).iter().filter(counted).count();
        }
    }
    outline
}

/// What follows the body: each kind of unit under its own title.
fn groups(out: &mut String, page: &Page<'_>, units: &[Unit], outline: &mut Vec<Entry>) {
    for (id, title) in [(0, "각주·미주"), (1, "머리글·바닥글"), (2, "쪽 설정")] {
        let mine = |u: &&(usize, &Unit)| match u.1.sides[BASE].or(u.1.sides[OTHER]) {
            Some(Part::Note(..)) => id == 0,
            Some(Part::Header { .. }) => id == 1,
            _ => id == 2,
        };
        let all: Vec<(usize, &Unit)> = units.iter().enumerate().collect();
        let here: Vec<&(usize, &Unit)> = all.iter().filter(mine).collect();
        if here.is_empty() {
            continue;
        }
        let _ = write!(out, r#"<h2 class="group" id="g{id}">{title}</h2>"#);
        for (n, unit) in &here {
            page.unit(out, *n, unit);
        }
        outline.push(Entry {
            href: format!("#g{id}"),
            level: 0,
            title: title.to_owned(),
            changes: here.iter().map(|(_, u)| u.changes.len()).sum(),
        });
    }
}

/// A warning's title for the codes the CLI gives; another shows its code.
fn warning_word(code: &str) -> &str {
    match code {
        "tracked_changes" => "변경 내용 추적",
        "not_compared" => "비교하지 않은 내용",
        "numbering_unknown" => "알 수 없는 번호 형식",
        "alignment_fallback" => "짝 맞추기 제한",
        code => code,
    }
}

fn header(out: &mut String, comparison: &Comparison, report: &Report<'_>) {
    let total = comparison.changes.len();
    let _ = write!(
        out,
        concat!(
            r#"<header class="bar"><h1><span>{}</span><i>↔</i><span>{}</span></h1><p class="tally">"#,
            "<span><b>차이 {}건</b></span>"
        ),
        esc(report.base),
        esc(report.other),
        total
    );
    for kind in Kind::ALL {
        let n = comparison.changes.iter().filter(|c| c.kind == kind).count();
        if n > 0 {
            let _ = write!(out, "<span>{} {n}</span>", kind_word(kind));
        }
    }
    if comparison.summary.computed > 0 {
        let _ = write!(
            out,
            r#"<span title="쪽 번호, 목차, 상호 참조, 날짜와 앞 문단에 따라 바뀐 번호는 차이로 세지 않습니다">자동 계산만 다름 {}</span>"#,
            comparison.summary.computed
        );
    }
    let off = if total == 0 { " disabled" } else { "" };
    let _ = write!(
        out,
        concat!(
            r#"</p><div class="ctl"><button type="button" id="tocbtn" aria-expanded="false" aria-controls="toc">목차</button>"#,
            r#"<button type="button" id="prev" title="이전 차이 (P 또는 K)"{off}>이전<kbd>P</kbd></button>"#,
            r#"<span id="at" aria-live="polite"><b id="pos">{pos}</b><span id="what"></span></span>"#,
            r#"<button type="button" id="next" class="primary" title="다음 차이 (N 또는 J)"{off}>다음<kbd>N</kbd></button>"#,
            r#"<label class="check"><input type="checkbox" id="only" checked> 변경만 보기</label></div>"#,
            r#"<div class="legend"><span class="lb">기준·삭제</span><span class="lo">비교·추가</span><span class="lm">이동</span>"#,
            r#"<span class="ln">번호 변경</span><span class="lf">자동 계산</span></div></header>"#
        ),
        off = off,
        pos = match total {
            0 if comparison.omitted.is_empty() => "차이 없음".to_owned(),
            0 => "표시할 차이 없음".to_owned(),
            _ => format!("– / {total}"),
        }
    );
    let filtered: Vec<String> = Kind::ALL
        .into_iter()
        .filter_map(|k| comparison.omitted.get(k.as_str()).map(|n| format!("{} {n}건", kind_word(k))))
        .collect();
    if report.warnings.is_empty() && filtered.is_empty() {
        return;
    }
    out.push_str(r#"<div class="warn" role="note">"#);
    if !filtered.is_empty() {
        let _ = write!(
            out,
            "<p><b>일부만 표시</b> 고른 종류의 차이만 표시했습니다. 표시하지 않은 차이: {}</p>",
            filtered.join(", ")
        );
    }
    for (code, message) in report.warnings {
        let _ = write!(out, "<p><b>{}</b> {}</p>", esc(warning_word(code)), esc(message));
    }
    out.push_str("</div>");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docx::diff::{CompareOptions, compare};
    use crate::docx::model::Emphasis;

    #[test]
    fn base64_matches_the_rfc_vectors() {
        for (text, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(text.as_bytes()), coded);
        }
    }

    #[test]
    fn the_policy_names_the_style_and_script_by_their_hashes() {
        use sha2::Digest as _;
        let hash = |text: &str| base64(&sha2::Sha256::digest(text.as_bytes()));
        assert_eq!((STYLE_HASH, SCRIPT_HASH), (hash(STYLE).as_str(), hash(SCRIPT).as_str()), "the constants are stale");
    }

    #[test]
    fn controls_are_dropped_and_markup_escaped() {
        assert_eq!(esc("a\u{0}\u{1b}<\"'&>\t\n"), "a&lt;&quot;&#39;&amp;&gt;\t\n");
    }

    #[test]
    fn a_mark_is_one_element_over_formatting_and_computed_text() {
        let bold = Look { bold: true, ..Look::default() };
        let p = Paragraph {
            text: "😀가나다라".to_owned(),
            emphasis: vec![Emphasis { range: 7..10, look: bold }],
            computed: std::iter::once(10..13).collect(),
            ..Paragraph::default()
        };
        let drawn = |marks: &[(u32, u32)], from| {
            let mut out = String::new();
            push_text(&mut out, &p, marks, from, "ins");
            out.replace(r#" title="Word가 자동으로 계산한 값""#, "")
        };
        assert_eq!(drawn(&[(2, 5)], 0), r#"😀<ins>가<b>나</b><span class="f">다</span></ins>라"#);
        // A later paragraph of a longer text: its marks start at `from`.
        assert_eq!(drawn(&[(0, 4), (15, 16)], 10), r#"😀가<b>나</b><span class="f">다</span><ins>라</ins>"#);
    }

    /// A long unchanged document with one change, under a page cap: the
    /// change stays, folds are counted, and outline links still lead
    /// somewhere.
    #[test]
    fn a_page_over_its_cap_counts_unchanged_blocks_instead() {
        let build = |changed: &str| {
            let paragraph = |n: usize| Paragraph {
                text: if n == 50 { changed.to_owned() } else { format!("Clause {n} stands.") },
                outline: n.is_multiple_of(10).then_some(0),
                ..Paragraph::default()
            };
            (0..100).map(paragraph).map(Block::Paragraph).collect::<Vec<_>>()
        };
        let doc = |body| Document { body, ..empty() };
        let (a, b) = (doc(build("The fee is 10.")), doc(build("The fee is 20.")));
        let c = compare(&a, &b, &CompareOptions::default());
        let html = render_within(&c, &a, &b, &Report::default(), Caps { page: 0, ..Caps::default() });
        assert!(html.contains("<ins>20</ins>") && !html.contains("Clause 30 stands.</span></div>"));
        assert!(html.contains("생략") && html.contains("일부를 생략했고"));
        for link in html.split("href=\"#").skip(1) {
            let id = link.split('"').next().unwrap();
            assert!(html.contains(&format!(" id=\"{id}\"")), "{id}");
        }
    }

    #[test]
    fn pictures_stop_at_the_cap() {
        let room = Caps { pictures: 0, ..Caps::default() };
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0";
        let doc = |hash| {
            let p = Paragraph { text: "See.".into(), pictures: vec![Image::Embedded(hash)], ..Paragraph::default() };
            let part = super::super::model::ImagePart::new(png, &mut 1000);
            Document { body: vec![Block::Paragraph(p)], images: [(hash, part)].into(), ..empty() }
        };
        let (a, b) = (doc(1), doc(2));
        let c = compare(&a, &b, &CompareOptions::default());
        assert!(render(&c, &a, &b, &Report::default()).contains("<img"));
        let html = render_within(&c, &a, &b, &Report::default(), room);
        assert!(!html.contains("<img") && html.contains("그림은 싣지 않음"));
    }

    fn empty() -> Document {
        crate::docx::read_bytes(docdif_fixtures::basic().to_bytes(), View::Accept).unwrap()
    }
}
