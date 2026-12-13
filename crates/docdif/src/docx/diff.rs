//! The comparison of two documents: the body, then notes, headers and
//! footers, and sections.
//!
//! - **Blocks** (paragraphs and tables) align as one sequence
//!   ([`crate::align`]). A heading's label is its normalized text with any
//!   typed number (제3조, 1.1, (a)) dropped; every block's tokens are its
//!   words as compared (computed results as their instructions) and, for a
//!   paragraph, its note references by kind. Blank paragraphs (no text,
//!   object, note reference, or computed field) are not compared. Blocks
//!   left unpaired on both sides then pair by similarity wherever they sit,
//!   so a paragraph moved and edited is one paragraph. A pair outside the
//!   longest in-order run moved.
//! - **Tables** that pair align their columns by header and content, then
//!   their rows the same way as blocks, each row described by its cells in
//!   aligned columns, so reordered columns are one moved column and leave
//!   the rows' pairing alone; cells then compare by content, as paragraphs
//!   do. A blank table, row, or column pairs with a blank one.
//! - **Text** compares exactly; a changed paragraph or cell carries both
//!   texts and the changed words ([`crate::textdiff`]). A computed field's
//!   result (a page number, a table of contents) compares by the field's
//!   instruction ([`Paragraph::content`]): a pair that differs only there,
//!   and a paragraph only one side has (or that meets a table by position)
//!   that is all computed results, is counted in `summary.computed` and not
//!   listed.
//! - **Numbering**: paired paragraphs at another list level, in another
//!   number format or label text, numbered on one side only, or put in
//!   another list, restarted, or counted by another rule
//!   ([`renumbered_in_place`]) are a `numbering` change. A label that
//!   differs for any other reason follows from the paragraphs before it, or
//!   from its own having moved, and is counted in `summary.computed`. A
//!   cell's, note's, header's, footer's, or text box's paragraphs compare
//!   one by one, by level and format alone: a list begun, restarted, or
//!   counted otherwise there counts as computed. Labels take no part in the
//!   pairing, and blank paragraphs none in the body's comparison.
//! - **Pictures and text boxes** hang off a paragraph or cell and compare
//!   on its pair: equal ones pair first, in order, and the rest by
//!   position. Pictures compare by image, text boxes by their content. Those
//!   of a block, row, column, or cell with no counterpart are listed apart.
//! - **Notes** pair through their references: the notes referenced from a
//!   pair of paragraphs, table cells, or text boxes pair in reference
//!   order (one file's, whichever is the base), and the rest by similarity.
//!   **Headers and footers** pair by section and slot, a section taking the
//!   previous one's when it names none; each pairing of two parts is
//!   compared once. A section only one file has compares with the other
//!   file's last, but for a first-page part when the section shows none.
//!   **Sections** pair by index and compare their page setup.
//!
//! Every pairing runs in a fixed orientation (by a content hash of the two
//! sides) and is turned round when that is not the order given, so swapping
//! the files mirrors the result. Ties break by index, never by hash order.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;

use serde::Serialize;

use super::model::{
    Block, Cell, Document, HeaderType, Image, Note, NoteKind, NoteRef, Numbering, Paragraph, Story, Table, TextBox,
    all_paragraphs, cell_paragraphs,
};
use crate::align::{self, Item, MIN_SIMILARITY, Options, fnv, longest_increasing};
use crate::textdiff::{Marker, Marks};

/// One vocabulary for `--kind` and the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// A body paragraph inserted, deleted, or moved.
    Paragraph,
    /// A paired paragraph's text.
    Text,
    /// A table inserted, deleted, or moved, or its rows, columns, and cells.
    Table,
    /// A footnote or endnote inserted, deleted, or changed.
    Note,
    /// A header inserted, deleted, or changed.
    Header,
    /// A footer inserted, deleted, or changed.
    Footer,
    /// A picture inserted, deleted, or replaced.
    Picture,
    /// A text box inserted, deleted, or changed.
    Textbox,
    /// A section's page setup, or a section inserted or deleted.
    Section,
    /// A paired paragraph's list level, number format, restart, or whether
    /// it is numbered.
    Numbering,
}

impl Kind {
    pub const ALL: [Kind; 10] = [
        Kind::Paragraph,
        Kind::Text,
        Kind::Table,
        Kind::Note,
        Kind::Header,
        Kind::Footer,
        Kind::Picture,
        Kind::Textbox,
        Kind::Section,
        Kind::Numbering,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Kind::Paragraph => "paragraph",
            Kind::Text => "text",
            Kind::Table => "table",
            Kind::Note => "note",
            Kind::Header => "header",
            Kind::Footer => "footer",
            Kind::Picture => "picture",
            Kind::Textbox => "textbox",
            Kind::Section => "section",
            Kind::Numbering => "numbering",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Same,
    Changed,
    OnlyBase,
    OnlyOther,
    Moved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignMode {
    /// Pair blocks by content.
    #[default]
    Content,
    /// Pair block n with block n.
    Position,
}

#[derive(Debug, Clone, Default)]
pub struct CompareOptions {
    /// Only these kinds of change; empty lists every kind.
    pub kinds: Vec<Kind>,
    /// The most changes to list; 0 lists every change.
    pub limit: usize,
    /// Also list block pairs with no changes.
    pub all: bool,
    pub align: AlignMode,
}

/// Where one side of a change is, and what it holds there. Indices are
/// 1-based: `paragraph` and `table` count the body's paragraphs and tables
/// in the view read (for a note, the body paragraph referencing it, or
/// anchoring the text box that does, or the table cell referencing it);
/// `row` and `column` count a table's rows and grid columns; `footnote` and
/// `endnote` count notes in their part's order; `section` counts sections,
/// and `type` is a header's or footer's slot (`default`, `first`, `even`);
/// `textbox` and `picture` count those of the paragraph, cell, text box,
/// note, header, or footer holding them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paragraph: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub footnote: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endnote: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<usize>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub slot: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub textbox: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<usize>,
    /// A picture's image: `fnv1a64:<hex>` (a hash of its bytes),
    /// `link:<target>`, or `missing`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The list label Word shows at the paragraph or cell named (a cell's
    /// paragraphs' labels joined by newlines), when it shows one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// For a `numbering` change, each paragraph's label, level, and format
    /// (`1.2 (level 2, "%1.%2" decimal, decimal)`), joined by newlines,
    /// empty for one not numbered; left out when none is. Also for a note,
    /// header, footer, or text box that only one file has and that shows
    /// labels without text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub numbering: Option<String>,
    /// The text there: a paragraph's, a cell's, or a note's, header's,
    /// footer's, or text box's paragraphs joined by newlines; a section's
    /// page setup; empty for a picture.
    pub text: String,
}

impl Place {
    fn with_text(&self, text: String) -> Place {
        Place { text, ..self.clone() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// Built from location and kind, never from list order or text.
    pub id: String,
    pub kind: Kind,
    pub status: Status,
    /// The headings above the change, outermost first, in the other file
    /// (the base file for what only it has).
    pub heading: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<Place>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<Place>,
    /// Changed parts of the two texts, as UTF-16 ranges.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marks: Option<Marks>,
}

/// One block pair, for `--all`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockPair {
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<BlockRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<BlockRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BlockRef {
    Paragraph(usize),
    Table(usize),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusCounts {
    pub same: usize,
    pub changed: usize,
    pub only_base: usize,
    pub only_other: usize,
    pub moved: usize,
}

impl StatusCounts {
    fn add(&mut self, status: Status) {
        match status {
            Status::Same => self.same += 1,
            Status::Changed => self.changed += 1,
            Status::OnlyBase => self.only_base += 1,
            Status::OnlyOther => self.only_other += 1,
            Status::Moved => self.moved += 1,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Block pairs by status: paragraphs and tables together.
    pub blocks: StatusCounts,
    /// Changes by kind, before `--kind` and `--limit`.
    pub changes: BTreeMap<&'static str, usize>,
    /// Pairs (paragraphs, cells, notes, headers, footers, text boxes) with a
    /// difference only in computed field results, or only in the number of
    /// their list labels, and paragraphs only one file has that hold
    /// nothing but computed results: not listed as changes. A pair counts
    /// once, also when another difference in it is listed.
    pub computed: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub summary: Summary,
    pub changes: Vec<Change>,
    /// How many changes are listed.
    pub listed: usize,
    /// Changes left out by `--kind` or `--limit`, by kind.
    pub omitted: BTreeMap<&'static str, usize>,
    /// Every block pair, with `--all`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<BlockPair>>,
    /// An alignment ran out of work and settled for less than the best.
    pub fell_back: bool,
    /// Every pairing made, for the report to draw.
    #[serde(skip)]
    pub pairing: Pairing,
}

/// The pairings behind a comparison, laid out side by side.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pairing {
    /// The body's blocks, by position in [`Document::body`]. Blank
    /// paragraphs, which are not compared, are left out.
    pub body: Vec<Line>,
    /// The rows of each pair of tables, by the tables' 1-based numbers
    /// among the body's.
    pub tables: HashMap<(usize, usize), Vec<Line>>,
    /// The changes `--kind` or `--limit` left out, in order: what they are
    /// on is not the same on both sides, and the report must not say so.
    pub omitted: Vec<Change>,
    /// The paragraphs a numbering change is about, by its id: on each side,
    /// their places among those [`is_numbered`] says of its paragraph,
    /// cell, or unit.
    pub numbered: HashMap<String, [Vec<usize>; 2]>,
}

/// One line of two sequences side by side: a pair, or what stands on one
/// side alone. Both sides read downwards in their own order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub base: Option<usize>,
    pub other: Option<usize>,
    /// [`Status::Moved`] for each of the two lines of a moved pair, whose
    /// two sides stand at their own places. For a body block, what the
    /// comparison says of it ([`Status::Same`] for one only one file has
    /// that is all computed results); for a table row, a pair is
    /// [`Status::Same`] whatever its cells hold.
    pub status: Status,
    /// A moved item's place on the side this line does not show.
    pub twin: Option<usize>,
}

/// Lays out two sequences of `na` and `nb` items side by side: pairs that
/// kept their order on one line, the rest on their own, in the other side's
/// order with the base's after the pair before them, as changes are listed.
fn side_by_side(na: usize, nb: usize, matched: &Matched) -> Vec<Line> {
    let kept: Vec<(usize, usize)> = matched.pairs.iter().filter(|p| !matched.moved.contains(p)).copied().collect();
    let anchor = anchors_after(&kept);
    let (mut to_b, mut to_a) = (vec![None; na], vec![None; nb]);
    for &(i, j) in &matched.pairs {
        (to_b[i], to_a[j]) = (Some(j), Some(i));
    }
    let in_place = |i: Option<usize>, j: Option<usize>| i.zip(j).is_some_and(|p| !matched.moved.contains(&p));
    let mut lines: Vec<((usize, usize), Line)> = Vec::new();
    for (i, &j) in to_b.iter().enumerate().filter(|&(i, &j)| !in_place(Some(i), j)) {
        let status = if j.is_some() { Status::Moved } else { Status::OnlyBase };
        lines.push(((anchor(i), i), Line { base: Some(i), other: None, status, twin: j }));
    }
    for (j, &i) in to_a.iter().enumerate() {
        let line = if in_place(i, Some(j)) {
            Line { base: i, other: Some(j), status: Status::Same, twin: None }
        } else {
            let status = if i.is_some() { Status::Moved } else { Status::OnlyOther };
            Line { base: None, other: Some(j), status, twin: i }
        };
        lines.push(((j * 2 + 1, 0), line));
    }
    lines.sort_by_key(|(at, _)| *at);
    lines.into_iter().map(|(_, line)| line).collect()
}

pub fn compare(base: &Document, other: &Document, options: &CompareOptions) -> Comparison {
    let a = Side::new(base);
    let b = Side::new(other);
    let mut work = Work {
        fell_back: false,
        to_mark: Vec::new(),
        computed: 0,
        references: Vec::new(),
        renumbered: HashSet::new(),
        tables: HashMap::new(),
        numbered: HashMap::new(),
    };
    let matched = match options.align {
        AlignMode::Position => positional(a.blocks.len(), b.blocks.len()),
        AlignMode::Content => {
            let ia: Vec<Item> = a.blocks.iter().map(|blk| block_item(blk.block)).collect();
            let ib: Vec<Item> = b.blocks.iter().map(|blk| block_item(blk.block)).collect();
            pair(&ia, &ib, false, true, &mut work)
        }
    };

    work.renumbered = renumbered_in_place(&steps(&a, &b, &matched));

    let mut changes = Vec::new();
    // The block pair, by index into `pairs`, each body change was found in.
    let mut owner: Vec<usize> = Vec::new();
    let mut pairs = Vec::new();
    let mut summary = Summary::default();
    let (mut used_a, mut used_b) = (HashSet::new(), HashSet::new());
    for &(i, j) in &matched.pairs {
        used_a.insert(i);
        used_b.insert(j);
        let moved = matched.moved.contains(&(i, j));
        let status = compare_blocks(&a.blocks[i], &b.blocks[j], moved, &mut changes, &mut work);
        owner.resize(changes.len(), pairs.len());
        pairs.push((Some(i), Some(j), status));
    }
    // A paragraph only one file has that is all computed results (an entry
    // of a table of contents) is counted apart, not as a block.
    for i in (0..a.blocks.len()).filter(|i| !used_a.contains(i)) {
        if a.blocks[i].computed_only() {
            work.computed += 1;
            continue;
        }
        lone(&a.blocks[i], true, &mut changes, &mut work);
        owner.resize(changes.len(), pairs.len());
        pairs.push((Some(i), None, Status::OnlyBase));
    }
    for j in (0..b.blocks.len()).filter(|j| !used_b.contains(j)) {
        if b.blocks[j].computed_only() {
            work.computed += 1;
            continue;
        }
        lone(&b.blocks[j], false, &mut changes, &mut work);
        owner.resize(changes.len(), pairs.len());
        pairs.push((None, Some(j), Status::OnlyOther));
    }
    // After the body, in this order.
    compare_notes(base, other, (&a, &b), &mut changes, &mut work);
    compare_headers(base, other, &mut changes, &mut work);
    compare_sections(base, other, &mut changes, &mut work);
    mark(&mut changes, &mut work.to_mark, Marker::new());
    // In the other file's order, base-only blocks where they stood: after
    // the nearest block before them that kept its place. A moved block's
    // new place says nothing about where its old neighbours were.
    let kept: Vec<(usize, usize)> = matched.pairs.iter().filter(|p| !matched.moved.contains(p)).copied().collect();
    let anchor = anchors_after(&kept);
    let mut order: Vec<usize> = (0..pairs.len()).collect();
    order.sort_by_key(|&k| {
        let (i, j, _) = pairs[k];
        (j.map_or_else(|| anchor(i.unwrap_or(0)), |j| j * 2 + 1), i)
    });
    let mut rank = vec![0; pairs.len()];
    for (r, &k) in order.iter().enumerate() {
        rank[k] = r;
    }
    let pairs: Vec<(Option<usize>, Option<usize>, Status)> = order.iter().map(|&k| pairs[k]).collect();
    // Every body change sorts with the block pair it was found in, a pair
    // of a paragraph and a table included; the rest follow the body.
    // Stable: changes within one block pair keep the order they were found
    // in.
    owner.resize(changes.len(), usize::MAX);
    let mut owned: Vec<(usize, Change)> =
        owner.into_iter().map(|k| rank.get(k).copied().unwrap_or(usize::MAX)).zip(changes).collect();
    owned.sort_by_key(|(r, _)| *r);
    let changes: Vec<Change> = owned.into_iter().map(|(_, c)| c).collect();

    for (_, _, status) in &pairs {
        summary.blocks.add(*status);
    }
    let found: HashMap<(Option<usize>, Option<usize>), Status> = pairs.iter().map(|&(i, j, s)| ((i, j), s)).collect();
    let mut body = side_by_side(a.blocks.len(), b.blocks.len(), &matched);
    for line in &mut body {
        if line.status != Status::Moved {
            // Only a block that is all computed results was not listed.
            line.status = found.get(&(line.base, line.other)).copied().unwrap_or(Status::Same);
        }
        line.twin = match line.base {
            Some(_) => line.twin.map(|j| b.blocks[j].at),
            None => line.twin.map(|i| a.blocks[i].at),
        };
        line.base = line.base.map(|i| a.blocks[i].at);
        line.other = line.other.map(|j| b.blocks[j].at);
    }
    for c in &changes {
        *summary.changes.entry(c.kind.as_str()).or_default() += 1;
    }
    summary.computed = work.computed;
    let blocks = options.all.then(|| {
        pairs
            .iter()
            .map(|(i, j, status)| BlockPair {
                status: *status,
                base: i.map(|i| a.blocks[i].reference()),
                other: j.map(|j| b.blocks[j].reference()),
            })
            .collect()
    });

    let mut omitted: BTreeMap<&'static str, usize> = BTreeMap::new();
    let (mut listed, mut left_out) = (Vec::new(), Vec::new());
    for c in changes {
        let wanted = options.kinds.is_empty() || options.kinds.contains(&c.kind);
        if wanted && (options.limit == 0 || listed.len() < options.limit) {
            listed.push(c);
        } else {
            *omitted.entry(c.kind.as_str()).or_default() += 1;
            left_out.push(c);
        }
    }
    Comparison {
        summary,
        listed: listed.len(),
        changes: listed,
        omitted,
        blocks,
        fell_back: work.fell_back,
        pairing: Pairing { body, tables: work.tables, omitted: left_out, numbered: work.numbered },
    }
}

/// Sort positions for base-only blocks: base index `i` goes just after
/// the other-file block paired with the nearest base block before it
/// among `pairs` (sorted by base index), or first when there is none.
/// One binary search per block, so many deletions after many kept blocks
/// cost no rescan.
fn anchors_after(pairs: &[(usize, usize)]) -> impl Fn(usize) -> usize + '_ {
    // The furthest other-file position among the pairs up to each one.
    let furthest: Vec<usize> = pairs
        .iter()
        .scan(0, |most, &(_, j)| {
            *most = (*most).max(j * 2 + 2);
            Some(*most)
        })
        .collect();
    move |i| match pairs.partition_point(|&(pi, _)| pi < i) {
        0 => 0,
        n => furthest[n - 1],
    }
}

struct Work<'d> {
    fell_back: bool,
    /// Changes, by index, whose two texts get marks once all are found.
    to_mark: Vec<usize>,
    /// Differences in computed field results alone.
    computed: usize,
    /// The note references of each pair of paragraphs, table cells, and
    /// text boxes, in the order the pairs are found: their notes pair in
    /// reference order.
    references: Vec<(Vec<&'d NoteRef>, Vec<&'d NoteRef>)>,
    /// [`renumbered_in_place`], for the body.
    renumbered: HashSet<usize>,
    /// [`Pairing::tables`].
    tables: HashMap<(usize, usize), Vec<Line>>,
    /// [`Pairing::numbered`].
    numbered: HashMap<String, [Vec<usize>; 2]>,
}

/// Two numbered paragraphs opposite each other in the body, at one level
/// and in one format.
struct Step<'d> {
    a: &'d Numbering,
    b: &'d Numbering,
    /// The base paragraph, as [`SideBlock::index`]; `None` for a blank
    /// one, which counts but is not compared.
    paragraph: Option<usize>,
}

/// The numbered paragraphs of the blocks paired in place, in order. Blank
/// ones have no pair of their own: those between two pairs are opposite
/// each other when both sides have as many.
fn steps<'d>(a: &Side<'d>, b: &Side<'d>, matched: &Matched) -> Vec<Step<'d>> {
    fn blanks<'s, 'd>(side: &'s Side<'d>, from: &mut usize, upto: usize) -> &'s [(usize, &'d Numbering)] {
        let rest = &side.blanks[*from..];
        let found = &rest[..rest.partition_point(|(before, _)| *before <= upto)];
        *from += found.len();
        found
    }
    let mut pairs: Vec<(usize, usize)> = matched.pairs.iter().filter(|p| !matched.moved.contains(p)).copied().collect();
    pairs.sort_unstable();
    pairs.push((a.blocks.len(), b.blocks.len()));
    let (mut from_a, mut from_b) = (0, 0);
    let mut out = Vec::new();
    for (i, j) in pairs {
        let (x, y) = (blanks(a, &mut from_a, i), blanks(b, &mut from_b, j));
        if x.len() == y.len() {
            out.extend(x.iter().zip(y).map(|(x, y)| Step { a: x.1, b: y.1, paragraph: None }));
        }
        if let (Some(x), Some(y)) = (a.blocks.get(i), b.blocks.get(j))
            && let (Block::Paragraph(p), Block::Paragraph(q)) = (x.block, y.block)
            && let (Some(p), Some(q)) = (&p.numbering, &q.numbering)
        {
            out.push(Step { a: p, b: q, paragraph: Some(x.index) });
        }
    }
    out.retain(|s| !s.a.differs(s.b));
    out
}

/// Which counting list ([`Numbering::counter`]) of one side is which of the
/// other's. Each goes with the one most of its paragraphs are opposite, one
/// to one; a list left over was split off or merged, and joins the list its
/// paragraphs are opposite most.
fn counterparts(steps: &[Step<'_>]) -> HashSet<(usize, usize)> {
    let mut met: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
    for (at, s) in steps.iter().enumerate() {
        met.entry((s.a.counter, s.b.counter)).or_insert((0, at)).0 += 1;
    }
    let mut met: Vec<_> = met.into_iter().collect();
    // The steps are in one order on both sides, so a tie is too.
    met.sort_unstable_by_key(|&(_, (count, first))| (Reverse(count), first));
    let (mut links, mut used_a, mut used_b) = (HashSet::new(), HashSet::new(), HashSet::new());
    for one_to_one in [true, false] {
        for &((a, b), _) in &met {
            let taken = (used_a.contains(&a), used_b.contains(&b));
            if taken == (false, false) || (!one_to_one && taken != (true, true)) {
                links.insert((a, b));
                used_a.insert(a);
                used_b.insert(b);
            }
        }
    }
    links
}

/// The base paragraphs, as [`SideBlock::index`], whose label differs because
/// their own numbering was edited, not only because other paragraphs came,
/// went, or were edited. Level and format aside, that is:
///
/// - a paragraph in another list than its neighbours say
///   ([`counterparts`]);
/// - the first of a list split off another, or merged into it;
/// - one the list restarts at on one side, where the other side goes
///   straight on from the paragraph before. Not when that side's restart
///   was used up by a paragraph this side does not have;
/// - the first whose level, or one above it, starts or restarts by another
///   rule.
///
/// Where the label is still the same, the next one that differs in the same
/// run of either list stands for it: once both lists have begun anew, the
/// edit bears on nothing more. An edit that changes no label is none.
fn renumbered_in_place(steps: &[Step<'_>]) -> HashSet<usize> {
    fn begins(n: &Numbering) -> bool {
        n.start.is_some_and(|s| s.list)
    }
    let counterparts = counterparts(steps);
    // The runs of the last step between two lists.
    let mut last: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
    let (mut seen_a, mut seen_b) = (HashSet::new(), HashSet::new());
    // The runs that begin at a step.
    let (mut begun_a, mut begun_b) = (HashSet::new(), HashSet::new());
    // The level rules found to differ, by the two lists.
    let mut told: HashSet<(i32, i32, usize)> = HashSet::new();
    // The last edit in each run, by its step, and those a label has shown.
    let (mut edits_a, mut edits_b) = (HashMap::new(), HashMap::new());
    let mut shown = HashSet::new();
    let mut out = HashSet::new();
    for (at, Step { a, b, paragraph }) in steps.iter().enumerate() {
        let counters = (a.counter, b.counter);
        if begins(a) {
            begun_a.insert(a.run);
        }
        if begins(b) {
            begun_b.insert(b.run);
        }
        let edited = !counterparts.contains(&counters) || {
            let before = last.insert(counters, (a.run, b.run));
            let (met_a, met_b) = (!seen_a.insert(a.counter), !seen_b.insert(b.counter));
            match before {
                None => met_a || met_b,
                Some((run_a, run_b)) => match (begins(a), begins(b)) {
                    (true, false) => b.run == run_b && b.restarted.is_none_or(|run| begun_b.contains(&run)),
                    (false, true) => a.run == run_a && a.restarted.is_none_or(|run| begun_a.contains(&run)),
                    _ => false,
                },
            }
        };
        if edited {
            edits_a.insert(a.run, at);
            edits_b.insert(b.run, at);
        }
        let Some(paragraph) = paragraph.filter(|_| a.label != b.label) else { continue };
        let mut changed = false;
        for edit in [edits_a.get(&a.run), edits_b.get(&b.run)].into_iter().flatten() {
            changed |= shown.insert(*edit);
        }
        for level in 0..a.rules.len().min(b.rules.len()) {
            if a.rules[level] != b.rules[level] {
                changed |= told.insert((a.num, b.num, level));
            }
        }
        if changed {
            out.insert(paragraph);
        }
    }
    out
}

/// Compares the numbering of two lists of paragraphs by themselves: whether
/// a paragraph is numbered differently, and whether one has only another
/// number, because of those before it.
///
/// Lists of different lengths compare the paragraphs at either end with the
/// same content. What is left between them differs in text, which is listed
/// as such, unless the whole texts are the `same`: then a numbered paragraph
/// became a line of another.
fn renumbered(a: &[&Paragraph], b: &[&Paragraph], same: bool) -> Renumbered {
    let alike = |(x, y): &(&&Paragraph, &&Paragraph)| x.content() == y.content();
    let (head, tail) = if a.len() == b.len() {
        (a.len(), 0)
    } else {
        let head = a.iter().zip(b).take_while(alike).count();
        (head, a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(alike).count())
    };
    let (end_a, end_b) = (a.len() - tail, b.len() - tail);
    let mut changed = same && a[head..end_a].iter().chain(&b[head..end_b]).any(|p| p.numbering.is_some());
    let mut computed = false;
    let mut at = if changed { [(head..end_a).collect(), (head..end_b).collect()] } else { [Vec::new(), Vec::new()] };
    for (i, j) in (0..head).map(|k| (k, k)).chain((end_a..a.len()).zip(end_b..)) {
        match (&a[i].numbering, &b[j].numbering) {
            (None, None) => {}
            (Some(x), Some(y)) if !x.differs(y) => computed |= x.label != y.label,
            _ => {
                changed = true;
                at[0].push(i);
                at[1].push(j);
            }
        }
    }
    Renumbered { changed, at, computed }
}

/// What [`renumbered`] finds of two lists of paragraphs.
struct Renumbered {
    /// A paragraph is numbered differently: those at `at` on each side.
    changed: bool,
    at: [Vec<usize>; 2],
    /// A label differs only because of the paragraphs before it.
    computed: bool,
}

/// Whether a paragraph counts in [`Pairing::numbered`]: it is numbered and
/// shows its label or a text.
pub(super) fn is_numbered(p: &Paragraph) -> bool {
    p.numbering.is_some() && (!p.label().is_empty() || is_worded(p))
}

/// Has text, or a computed field, whose saved result may be empty.
fn is_worded(p: &Paragraph) -> bool {
    !p.text.trim().is_empty() || p.has_computed_field()
}

/// Each paragraph's numbering, one a line; `None` when none has any.
fn describe_numbering(paragraphs: &[&Paragraph]) -> Option<String> {
    let each = |p: &&Paragraph| p.numbering.as_deref().map(Numbering::describe).unwrap_or_default();
    let numbered = paragraphs.iter().any(|p| p.numbering.is_some());
    numbered.then(|| paragraphs.iter().map(each).collect::<Vec<_>>().join("\n"))
}

/// Lists a pair's change in numbering, when its paragraphs' numbering
/// changed, and counts the pair once when a label or its text differs only
/// in what is computed. `places` hold the sides' texts; `id` is the pair's.
fn list_numbering(
    Renumbered { changed, at, computed }: Renumbered,
    id: &str,
    heading: &[String],
    places: impl FnOnce() -> (Place, Place),
    (a, b): (&[&Paragraph], &[&Paragraph]),
    out: &mut Vec<Change>,
    work: &mut Work<'_>,
) {
    work.computed += usize::from(computed);
    if !changed {
        return;
    }
    let (base, other) = places();
    let id = format!("{}:numbering", id.trim_end_matches(':'));
    let among = |paragraphs: &[&Paragraph], at: &[usize]| {
        let at: HashSet<usize> = at.iter().copied().collect();
        let numbered = paragraphs.iter().enumerate().filter(|(_, p)| is_numbered(p));
        numbered.enumerate().filter(|(_, (k, _))| at.contains(k)).map(|(n, _)| n).collect()
    };
    work.numbered.insert(id.clone(), [among(a, &at[0]), among(b, &at[1])]);
    out.push(Change {
        id,
        kind: Kind::Numbering,
        status: Status::Changed,
        heading: heading.to_vec(),
        base: Some(Place { numbering: describe_numbering(a), ..base }),
        other: Some(Place { numbering: describe_numbering(b), ..other }),
        marks: None,
    });
}

/// Marks the changes in `to_mark`. Marking shares one report-wide work
/// budget, so they are marked in an order set by their texts alone (each
/// pair as the lesser text and the greater): which file is the base, and
/// so the order changes were found in, cannot change which texts the
/// budget reaches. Identical pairs mark identically, so ties do not
/// matter.
fn mark(changes: &mut [Change], to_mark: &mut [usize], mut marker: Marker) {
    to_mark.sort_by(|&i, &j| {
        let (a, b) = (texts(&changes[i]), texts(&changes[j]));
        (a.0.min(a.1), a.0.max(a.1)).cmp(&(b.0.min(b.1), b.0.max(b.1)))
    });
    for &k in to_mark.iter() {
        let (x, y) = texts(&changes[k]);
        changes[k].marks = marker.marks(x, y);
    }
}

/// A change's base and other texts.
fn texts(c: &Change) -> (&str, &str) {
    fn text(p: Option<&Place>) -> &str {
        p.map_or("", |p| p.text.as_str())
    }
    (text(c.base.as_ref()), text(c.other.as_ref()))
}

/// A compared body block with what locates it.
struct SideBlock<'d> {
    block: &'d Block,
    /// Its position in the body.
    at: usize,
    /// 1-based among the body's paragraphs or tables.
    index: usize,
    /// Shared by the blocks under one heading path, and its texts by every
    /// path under that heading: owned copies are made only for changes.
    heading: Rc<[Rc<str>]>,
}

impl SideBlock<'_> {
    fn tag(&self) -> String {
        match self.block {
            Block::Paragraph(_) => format!("p{}", self.index),
            Block::Table(_) => format!("t{}", self.index),
        }
    }

    fn heading(&self) -> Vec<String> {
        owned(&self.heading)
    }

    fn reference(&self) -> BlockRef {
        match self.block {
            Block::Paragraph(_) => BlockRef::Paragraph(self.index),
            Block::Table(_) => BlockRef::Table(self.index),
        }
    }

    fn spot(&self) -> Spot {
        Spot { place: self.place(), heading: self.heading() }
    }

    fn computed_only(&self) -> bool {
        matches!(self.block, Block::Paragraph(p) if p.is_computed_only())
    }

    /// Where the block is, with nothing in it yet.
    fn place(&self) -> Place {
        match self.block {
            Block::Paragraph(p) => {
                let label = Some(p.label()).filter(|l| !l.is_empty()).map(str::to_owned);
                Place { paragraph: Some(self.index), label, ..Place::default() }
            }
            Block::Table(_) => Place { table: Some(self.index), ..Place::default() },
        }
    }
}

struct Side<'d> {
    blocks: Vec<SideBlock<'d>>,
    /// The numbering of each blank paragraph, which is not compared, with
    /// the index in `blocks` it stands before.
    blanks: Vec<(usize, &'d Numbering)>,
}

impl<'d> Side<'d> {
    fn new(doc: &'d Document) -> Self {
        let mut blocks = Vec::new();
        let (mut paragraphs, mut tables) = (0, 0);
        let mut blanks = Vec::new();
        let mut path: Vec<(u8, Rc<str>)> = Vec::new();
        let shared = |path: &[(u8, Rc<str>)]| -> Rc<[Rc<str>]> { path.iter().map(|(_, t)| Rc::clone(t)).collect() };
        let mut current = shared(&path);
        for (at, block) in doc.body.iter().enumerate() {
            match block {
                Block::Paragraph(p) => {
                    paragraphs += 1;
                    let heading = p.outline.filter(|_| !p.text.trim().is_empty());
                    if let Some(level) = heading {
                        path.retain(|(l, _)| *l < level);
                        current = shared(&path);
                    }
                    if !p.is_blank() {
                        blocks.push(SideBlock { block, at, index: paragraphs, heading: Rc::clone(&current) });
                    } else if let Some(n) = &p.numbering {
                        blanks.push((blocks.len(), n.as_ref()));
                    }
                    if let Some(level) = heading {
                        path.push((level, Rc::from(p.title())));
                        current = shared(&path);
                    }
                }
                Block::Table(_) => {
                    tables += 1;
                    blocks.push(SideBlock { block, at, index: tables, heading: Rc::clone(&current) });
                }
            }
        }
        Self { blocks, blanks }
    }
}

fn owned(heading: &[Rc<str>]) -> Vec<String> {
    heading.iter().map(ToString::to_string).collect()
}

/// The label of an item with no text (a blank table, row, or column), so
/// blank ones pair with each other. A normalized label never holds
/// whitespace, so this one meets no other.
const BLANK: &str = " blank";

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split_whitespace().map(str::to_lowercase)
}

/// Labels drop whitespace and case, so a heading re-spaced or re-cased
/// still pairs.
fn normalize(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

/// A heading's text without a typed number in front: 제3조, 제2장, 1.,
/// 1.1, (a), a), ①, 가. Renumbering then leaves the label alone.
pub fn strip_label(text: &str) -> &str {
    let t = text.trim_start();
    let rest = typed_label(t).map_or(t, |n| t[n..].trim_start());
    if rest.is_empty() { t } else { rest }
}

/// The byte length of a typed label at the start of `t`.
fn typed_label(t: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = t.char_indices().collect();
    let end = |k: usize| chars.get(k).map_or(t.len(), |(at, _)| *at);
    // 제3조, 제 2 장
    if t.starts_with('제') {
        let mut k = 1;
        while chars.get(k).is_some_and(|(_, c)| c.is_whitespace() || c.is_ascii_digit()) {
            k += 1;
        }
        if k > 1 && chars.get(k).is_some_and(|(_, c)| "조장절편관항호목".contains(*c)) {
            return Some(end(k + 1));
        }
        return None;
    }
    // ① to ⑳
    if chars.first().is_some_and(|(_, c)| ('\u{2460}'..='\u{2473}').contains(c)) {
        return Some(end(1));
    }
    // 1. 1.1 1.1.1 1) (1) (a) a) 가.
    let mut k = usize::from(chars.first().is_some_and(|(_, c)| *c == '('));
    let open = k == 1;
    let start = k;
    // A dotted number such as 1.1 is a label even without a closing dot.
    let mut dotted = false;
    if chars.get(k).is_some_and(|(_, c)| c.is_ascii_digit()) {
        while chars.get(k).is_some_and(|(_, c)| c.is_ascii_digit() || *c == '.') {
            dotted |= chars[k].1 == '.' && chars.get(k + 1).is_some_and(|(_, c)| c.is_ascii_digit());
            k += 1;
        }
    } else if chars.get(k).is_some_and(|(_, c)| c.is_alphabetic()) {
        k += 1;
    }
    if k == start {
        return None;
    }
    match chars.get(k).map(|(_, c)| *c) {
        Some(')') => Some(end(k + 1)),
        Some('.') if !open => Some(end(k + 1)),
        // A bare 1.1 or 1. needs a space after it, so 1.5% stays text.
        Some(c) if !open && c.is_whitespace() && (dotted || chars[k - 1].1 == '.') => Some(end(k)),
        _ => None,
    }
}

fn hash(text: &str) -> u64 {
    fnv(&[text.as_bytes()])
}

/// A paragraph's words as compared (computed results as their
/// instructions, so a recomputed page number does not part a pair), its
/// note references by kind (their ids are numbering, not content), its
/// pictures, and its text boxes' words.
fn paragraph_tokens(p: &Paragraph) -> Vec<u64> {
    let mut tokens: Vec<u64> = words(&p.content()).map(|w| fnv(&[b"p", w.as_bytes()])).collect();
    tokens.extend(p.notes.iter().map(|r| fnv(&[b"n", &[u8::from(r.kind == NoteKind::Endnote)]])));
    tokens.extend(p.pictures.iter().map(|i| fnv(&[b"i", i.id().as_bytes()])));
    for paragraph in p.text_boxes.iter().flat_map(|t| all_paragraphs(&t.blocks)) {
        tokens.extend(words(&paragraph.content()).map(|w| fnv(&[b"x", w.as_bytes()])));
    }
    tokens
}

fn block_item(block: &Block) -> Item {
    match block {
        Block::Paragraph(p) => {
            let mut tokens = paragraph_tokens(p);
            tokens.sort_unstable();
            Item {
                key: p.outline.map(|_| normalize(strip_label(&p.text))),
                tokens,
                shape: fnv(&[b"paragraph", &[p.outline.unwrap_or(9)]]),
            }
        }
        Block::Table(t) => {
            let mut tokens: Vec<u64> = t
                .rows
                .iter()
                .flat_map(|r| &r.cells)
                .flat_map(|c| words(&c.text()).map(|w| fnv(&[b"t", w.as_bytes()])).collect::<Vec<_>>())
                .collect();
            tokens.sort_unstable();
            let key = tokens.is_empty().then(|| BLANK.to_owned());
            Item { key, tokens, shape: hash("table") }
        }
    }
}

fn items_hash(items: &[Item]) -> u64 {
    let mut parts: Vec<Vec<u8>> = Vec::new();
    for item in items {
        parts.push(item.key.clone().unwrap_or_default().into_bytes());
        parts.push(item.tokens.iter().flat_map(|t| t.to_le_bytes()).collect());
        parts.push(item.shape.to_le_bytes().to_vec());
    }
    let refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    fnv(&refs)
}

/// Paired items `(base, other)`, in base order, and which of them moved.
struct Matched {
    pairs: Vec<(usize, usize)>,
    moved: HashSet<(usize, usize)>,
}

fn positional(a: usize, b: usize) -> Matched {
    Matched { pairs: align::Alignment::positional(a, b).pairs, moved: HashSet::new() }
}

/// Aligns two sequences in a fixed orientation, pairs what is left by
/// similarity when `free` (moved and edited items), and marks pairs
/// outside the longest in-order run as moved.
fn pair(base: &[Item], other: &[Item], columns: bool, free: bool, work: &mut Work<'_>) -> Matched {
    let flip = items_hash(base) > items_hash(other);
    let (a, b) = if flip { (other, base) } else { (base, other) };
    let alignment = align::align(a, b, Options { positional_equal_gaps: columns });
    work.fell_back |= alignment.fell_back;
    let mut moves = alignment.moves;
    if free {
        // An exact copy of a block with near twins moved no more than an
        // edited one: it pairs only in order, like the rest below.
        if moves.len().saturating_mul(a.len() + b.len()) > MAX_PAIRING_WORK {
            work.fell_back = true;
        } else {
            moves.retain(|&(i, j)| !has_twin(a, i) && !has_twin(b, j));
        }
    }
    let mut pairs: Vec<(usize, usize)> = alignment.pairs.iter().chain(&moves).copied().collect();
    if free {
        let used_a: HashSet<usize> = pairs.iter().map(|p| p.0).collect();
        let used_b: HashSet<usize> = pairs.iter().map(|p| p.1).collect();
        // A block with a near twin on its own side (boilerplate such as a
        // notice clause repeated in every article) says nothing about which
        // of the twins' places it came from, so it pairs only in order.
        let free_a: Vec<usize> = (0..a.len()).filter(|i| !used_a.contains(i)).collect();
        let free_b: Vec<usize> = (0..b.len()).filter(|j| !used_b.contains(j)).collect();
        if !free_a.is_empty() && !free_b.is_empty() {
            let (free_a, free_b) = (without_twins(a, free_a, work), without_twins(b, free_b, work));
            pairs.extend(best_first(&free_a, &free_b, |i, j| align::similarity(&a[i], &b[j]), work));
        }
    }
    // Which of two crossing pairs moved depends on the orientation, so it
    // is settled before the pairs are turned round.
    pairs.sort_unstable();
    let order: Vec<usize> = pairs.iter().map(|p| p.1).collect();
    let in_order: HashSet<usize> = longest_increasing(&order).into_iter().collect();
    let mut moved: HashSet<(usize, usize)> =
        pairs.iter().enumerate().filter(|(k, _)| !in_order.contains(k)).map(|(_, p)| *p).collect();
    if flip {
        for p in &mut pairs {
            *p = (p.1, p.0);
        }
        moved = moved.into_iter().map(|(i, j)| (j, i)).collect();
        pairs.sort_unstable();
    }
    Matched { pairs, moved }
}

/// The `free` items with no other item on their own side similar enough
/// to pair with them. Beyond [`MAX_PAIRING_WORK`] comparisons nothing is
/// searched and every free item is kept.
fn without_twins(items: &[Item], free: Vec<usize>, work: &mut Work<'_>) -> Vec<usize> {
    if free.len().saturating_mul(items.len()) > MAX_PAIRING_WORK {
        work.fell_back = true;
        return free;
    }
    free.into_iter().filter(|&k| !has_twin(items, k)).collect()
}

/// Whether another item on its own side is similar enough to pair with
/// item `k`.
fn has_twin(items: &[Item], k: usize) -> bool {
    items.iter().enumerate().any(|(x, it)| x != k && align::similarity(&items[k], it) >= MIN_SIMILARITY)
}

/// The most item pairs an order-free pairing scores in full.
const MAX_PAIRING_WORK: usize = 4_000_000;

/// Pairs items greedily by similarity (at least [`MIN_SIMILARITY`]), the
/// most similar first, ties by index. Beyond [`MAX_PAIRING_WORK`] each
/// item is scored only against those near its own position.
fn best_first(a: &[usize], b: &[usize], sim: impl Fn(usize, usize) -> f64, work: &mut Work<'_>) -> Vec<(usize, usize)> {
    let band = if a.len().saturating_mul(b.len()) > MAX_PAIRING_WORK {
        work.fell_back = true;
        MAX_PAIRING_WORK / a.len().max(b.len()).max(1) / 2
    } else {
        usize::MAX
    };
    let mut candidates: Vec<(f64, usize, usize)> = Vec::new();
    for (x, &i) in a.iter().enumerate() {
        let centre = x * b.len() / a.len().max(1);
        let (lo, hi) = (centre.saturating_sub(band), centre.saturating_add(band).min(b.len().saturating_sub(1)));
        for &j in b.get(lo..=hi).unwrap_or_default() {
            let s = sim(i, j);
            if s >= MIN_SIMILARITY {
                candidates.push((s, i, j));
            }
        }
    }
    candidates.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    let (mut used_a, mut used_b) = (HashSet::new(), HashSet::new());
    let mut out = Vec::new();
    for (_, i, j) in candidates {
        if !used_a.contains(&i) && !used_b.contains(&j) {
            used_a.insert(i);
            used_b.insert(j);
            out.push((i, j));
        }
    }
    out
}

fn table_text(t: &Table) -> String {
    t.texts().iter().map(|r| r.join(" | ")).collect::<Vec<_>>().join("\n")
}

/// A block only one side has, and the pictures and text boxes of a
/// paragraph.
fn lone<'d>(blk: &SideBlock<'d>, base: bool, out: &mut Vec<Change>, work: &mut Work<'d>) {
    let (kind, text) = match blk.block {
        Block::Paragraph(p) => (Kind::Paragraph, p.text.clone()),
        Block::Table(t) => (Kind::Table, table_text(t)),
    };
    let place = blk.place().with_text(text);
    let tag = blk.tag();
    let heading = blk.heading();
    let (id, status, base_place, other_place) = if base {
        (format!("body:{tag}:-:"), Status::OnlyBase, Some(place), None)
    } else {
        (format!("body:-:{tag}:"), Status::OnlyOther, None, Some(place))
    };
    out.push(Change {
        id: format!("{id}{}", kind.as_str()),
        kind,
        status,
        heading: heading.clone(),
        base: base_place,
        other: other_place,
        marks: None,
    });
    match blk.block {
        Block::Paragraph(p) => {
            let (objects, none) = (Objects::of_paragraph(p), Objects::default());
            let spot = Spot { place: blk.place(), heading };
            if base {
                compare_objects((&objects, &spot), (&none, &spot), &id, out, work);
            } else {
                compare_objects((&none, &spot), (&objects, &spot), &id, out, work);
            }
        }
        Block::Table(t) => {
            let cells = layout(t, |c: &Cell| c);
            lone_cells((blk.index, &cells), &HashSet::new(), base, &id, &heading, out, work);
        }
    }
}

/// Compares the pictures and text boxes of a table's real cells against
/// nothing, but for those in `skip` (by row and grid column): the cells of
/// a table, row, or column only one side has, or with no cell opposite.
/// `base` says which side the table is on; `prefix` is its pair's id, which
/// the changes' ids extend with `r2-c3-` (a base cell) or `r-2c-3`.
fn lone_cells<'d>(
    (index, cells): (usize, &[Vec<Option<&'d Cell>>]),
    skip: &HashSet<(usize, usize)>,
    base: bool,
    prefix: &str,
    heading: &[String],
    out: &mut Vec<Change>,
    work: &mut Work<'d>,
) {
    let none = Objects::default();
    for (r, row) in cells.iter().enumerate() {
        for c in (0..row.len()).filter(|&c| !skip.contains(&(r, c))) {
            let Some(cell) = cell_at(cells, r, c) else { continue };
            let objects = Objects::of_blocks(&cell.blocks);
            if objects.pictures.is_empty() && objects.text_boxes.is_empty() {
                continue;
            }
            let place = Place {
                table: Some(index),
                row: Some(r + 1),
                column: Some(c + 1),
                label: cell.labels(),
                ..Place::default()
            };
            let spot = Spot { place, heading: heading.to_vec() };
            if base {
                let id = format!("{prefix}r{}-c{}-", r + 1, c + 1);
                compare_objects((&objects, &spot), (&none, &spot), &id, out, work);
            } else {
                let id = format!("{prefix}r-{}c-{}", r + 1, c + 1);
                compare_objects((&none, &spot), (&objects, &spot), &id, out, work);
            }
        }
    }
}

/// Compares a pair of blocks; returns the pair's status.
fn compare_blocks<'d>(
    a: &SideBlock<'d>,
    b: &SideBlock<'d>,
    moved: bool,
    out: &mut Vec<Change>,
    work: &mut Work<'d>,
) -> Status {
    let prefix = format!("body:{}:{}:", a.tag(), b.tag());
    let before = out.len();
    match (a.block, b.block) {
        (Block::Paragraph(pa), Block::Paragraph(pb)) => {
            // Entries of a table of contents: moved, added, or reworded,
            // they are Word's to recompute. Their numbering is not.
            let entries = pa.is_computed_only() && pb.is_computed_only();
            let same = entries || pa.content() == pb.content();
            let place = |blk: &SideBlock<'_>, text: &str| blk.place().with_text(text.to_owned());
            if moved && !entries {
                out.push(Change {
                    id: format!("{prefix}paragraph"),
                    kind: Kind::Paragraph,
                    status: Status::Moved,
                    heading: b.heading(),
                    base: Some(place(a, &pa.text)),
                    other: Some(place(b, &pb.text)),
                    marks: None,
                });
            }
            if !same {
                out.push(Change {
                    id: format!("{prefix}text"),
                    kind: Kind::Text,
                    status: Status::Changed,
                    heading: b.heading(),
                    base: Some(place(a, &pa.text)),
                    other: Some(place(b, &pb.text)),
                    marks: None,
                });
                work.to_mark.push(out.len() - 1);
            }
            let each = ([pa], [pb]);
            // A moved paragraph counts from another place, whatever begins
            // there.
            let mut numbers = if !moved && work.renumbered.contains(&a.index) {
                Renumbered { changed: true, computed: false, at: [vec![0], vec![0]] }
            } else {
                renumbered(&each.0, &each.1, same)
            };
            numbers.computed |= (same && pa.text != pb.text) || (entries && moved);
            let changed = numbers.changed;
            let places = || (place(a, &pa.text), place(b, &pb.text));
            list_numbering(numbers, &prefix, &b.heading(), places, (&each.0, &each.1), out, work);
            if entries {
                return if changed { Status::Changed } else { Status::Same };
            }
            work.references.push((pa.notes.iter().collect(), pb.notes.iter().collect()));
            let (spot_a, spot_b) = (a.spot(), b.spot());
            let (oa, ob) = (Objects::of_paragraph(pa), Objects::of_paragraph(pb));
            compare_objects((&oa, &spot_a), (&ob, &spot_b), &prefix, out, work);
        }
        (Block::Table(ta), Block::Table(tb)) => {
            if moved {
                out.push(Change {
                    id: format!("{prefix}table"),
                    kind: Kind::Table,
                    status: Status::Moved,
                    heading: b.heading(),
                    base: Some(a.place().with_text(table_text(ta))),
                    other: Some(b.place().with_text(table_text(tb))),
                    marks: None,
                });
            }
            compare_tables((a.index, ta), (b.index, tb), &prefix, &b.heading, out, work);
        }
        // Alignment keeps paragraphs and tables apart (their tokens never
        // meet); a positional pairing may still meet them. A paragraph that
        // is all computed results counts apart, as when it has no pair.
        _ => {
            for (blk, base) in [(a, true), (b, false)] {
                if blk.computed_only() {
                    work.computed += 1;
                } else {
                    lone(blk, base, out, work);
                }
            }
        }
    }
    if moved {
        Status::Moved
    } else if out.len() > before {
        Status::Changed
    } else {
        Status::Same
    }
}

/// Word's most grid columns in a table. The reader keeps spans within
/// it; this bound holds for any model, so a row is never wider than 63
/// columns per cell.
const MAX_SPAN: usize = 63;

/// A table's grid: each row's cells by starting grid column, with the
/// cells merged into the one above left empty. A row reaches only as far
/// as its own last cell, so a short row costs no memory for the columns
/// other rows have.
fn grid(t: &Table) -> Vec<Vec<Option<String>>> {
    layout(t, cell_text)
}

/// Each row's cells by starting grid column, as `f` gives them.
fn layout<'t, T: Clone>(t: &'t Table, f: impl Fn(&'t Cell) -> T) -> Vec<Vec<Option<T>>> {
    t.rows
        .iter()
        .map(|r| {
            let mut row = Vec::new();
            let mut col = (r.before as usize).min(MAX_SPAN);
            for c in &r.cells {
                row.resize(col, None);
                row.push(Some(f(c)));
                col += (c.span as usize).clamp(1, MAX_SPAN);
            }
            row.resize(col, None);
            row
        })
        .collect()
}

/// The text at a grid position; `None` for an empty one.
fn at_grid(g: &[Vec<Option<String>>], row: usize, col: usize) -> Option<&str> {
    g[row].get(col).and_then(Option::as_deref)
}

fn cell_text(c: &Cell) -> String {
    if c.merged_up { String::new() } else { c.text() }
}

fn cell_content(c: &Cell) -> String {
    if c.merged_up { String::new() } else { c.content() }
}

/// Every column of a grid as an item, with its header (the text of its
/// first cell): one pass over the cells there are, so a row much wider
/// than the rest costs nothing in the others.
fn columns(grid: &[Vec<Option<String>>]) -> (Vec<Item>, Vec<String>) {
    let width = grid.iter().map(Vec::len).max().unwrap_or(0);
    let mut tokens: Vec<Vec<u64>> = vec![Vec::new(); width];
    let mut first: Vec<Option<&str>> = vec![None; width];
    for row in grid {
        for (c, text) in row.iter().enumerate() {
            if let Some(text) = text.as_deref() {
                first[c].get_or_insert(text);
                tokens[c].extend(words(text).map(|w| hash(&w)));
            }
        }
    }
    let items = tokens
        .into_iter()
        .zip(&first)
        .map(|(mut tokens, first)| {
            tokens.sort_unstable();
            let key = first.map(normalize).filter(|k| !k.is_empty());
            let key = key.or_else(|| tokens.is_empty().then(|| BLANK.to_owned()));
            Item { key, tokens, shape: 0 }
        })
        .collect();
    (items, first.into_iter().map(|t| t.unwrap_or_default().to_owned()).collect())
}

/// Each side's columns named by their pairing, so a row's descriptor does
/// not change when its columns are reordered. A paired column takes the
/// index of its column in the first of the two sides in a fixed order
/// (the order `pair` aligns in), whichever file is the base; an unpaired
/// one is named apart by its side. `rank` orders the columns for a row's
/// label: paired columns in the first side's order, then the rest.
struct ColumnNames {
    /// `(name, rank)` by column index, for each side.
    a: Vec<(u64, usize)>,
    b: Vec<(u64, usize)>,
}

impl ColumnNames {
    fn new(cols: &Matched, (width_a, width_b): (usize, usize), a_first: bool) -> Self {
        let name = |tag: u8, n: usize| fnv(&[&[tag], &n.to_le_bytes()]);
        let (tag_a, tag_b) = if a_first { (b'x', b'y') } else { (b'y', b'x') };
        let mut a: Vec<(u64, usize)> = (0..width_a).map(|c| (name(tag_a, c), width_a + width_b + c)).collect();
        let mut b: Vec<(u64, usize)> = (0..width_b).map(|c| (name(tag_b, c), width_a + width_b + c)).collect();
        for &(ca, cb) in &cols.pairs {
            let first = if a_first { ca } else { cb };
            a[ca] = (name(b'p', first), first);
            b[cb] = (name(b'p', first), first);
        }
        Self { a, b }
    }
}

/// A row as an item: its words, each with its column's name; its label,
/// the first non-blank cell by column rank; and which columns it fills.
fn row_item(row: &[Option<String>], names: &[(u64, usize)]) -> Item {
    let mut tokens: Vec<u64> = Vec::new();
    let mut label: Option<(usize, &str)> = None;
    let mut filled: Vec<u64> = Vec::new();
    for (c, text) in row.iter().enumerate() {
        let Some(text) = text.as_deref() else { continue };
        let (name, rank) = names[c];
        filled.push(name);
        tokens.extend(words(text).map(|w| fnv(&[&name.to_le_bytes(), w.as_bytes()])));
        if !text.trim().is_empty() && label.is_none_or(|(r, _)| rank < r) {
            label = Some((rank, text));
        }
    }
    tokens.sort_unstable();
    filled.sort_unstable();
    let key = label.map_or_else(|| BLANK.to_owned(), |(_, t)| normalize(t));
    let shape: Vec<u8> = filled.iter().flat_map(|n| n.to_le_bytes()).collect();
    Item { key: Some(key), tokens, shape: fnv(&[&shape]) }
}

fn compare_tables<'d>(
    (ta_index, ta): (usize, &'d Table),
    (tb_index, tb): (usize, &'d Table),
    prefix: &str,
    heading: &[Rc<str>],
    out: &mut Vec<Change>,
    work: &mut Work<'d>,
) {
    let (ga, gb) = (grid(ta), grid(tb));
    // What each cell compares: its paragraphs' content.
    let (ka, kb) = (layout(ta, cell_content), layout(tb, cell_content));
    // The cells whose pictures and text boxes compare: not those merged
    // into the cell above. Those compared with a cell opposite are seen.
    let cells = |t| layout(t, |c: &Cell| c);
    let (cells_a, cells_b) = (cells(ta), cells(tb));
    let (mut seen_a, mut seen_b) = (HashSet::new(), HashSet::new());
    // Columns first: rows are then described by aligned columns, so a
    // column reorder does not change which row a row pairs with.
    let ((ia, headers_a), (ib, headers_b)) = (columns(&ga), columns(&gb));
    let cols = pair(&ia, &ib, true, false, work);
    let names = ColumnNames::new(&cols, (ia.len(), ib.len()), items_hash(&ia) <= items_hash(&ib));
    let rows = pair(
        &ga.iter().map(|r| row_item(r, &names.a)).collect::<Vec<_>>(),
        &gb.iter().map(|r| row_item(r, &names.b)).collect::<Vec<_>>(),
        false,
        false,
        work,
    );
    work.tables.insert((ta_index, tb_index), side_by_side(ga.len(), gb.len(), &rows));
    let row_text = |r: &[Option<String>]| r.iter().flatten().cloned().collect::<Vec<_>>().join(" | ");
    let at = |table: usize, row: Option<usize>, column: Option<usize>, text: String| Place {
        table: Some(table),
        row: row.map(|r| r + 1),
        column: column.map(|c| c + 1),
        text,
        ..Place::default()
    };
    let change = |id: String, status, base: Option<Place>, other: Option<Place>, marks| Change {
        id,
        kind: Kind::Table,
        status,
        heading: owned(heading),
        base,
        other,
        marks,
    };

    let (used_ra, used_rb): (HashSet<usize>, HashSet<usize>) =
        (rows.pairs.iter().map(|p| p.0).collect(), rows.pairs.iter().map(|p| p.1).collect());
    // The column pair, by index into `cols.pairs`, each column is in.
    let (mut pair_a, mut pair_b) = (vec![None; ia.len()], vec![None; ib.len()]);
    for (k, &(ca, cb)) in cols.pairs.iter().enumerate() {
        (pair_a[ca], pair_b[cb]) = (Some(k), Some(k));
        if cols.moved.contains(&(ca, cb)) {
            out.push(change(
                format!("{prefix}c{}-{}", ca + 1, cb + 1),
                Status::Moved,
                Some(at(ta_index, None, Some(ca), headers_a[ca].clone())),
                Some(at(tb_index, None, Some(cb), headers_b[cb].clone())),
                None,
            ));
        }
    }
    for c in (0..ia.len()).filter(|&c| pair_a[c].is_none()) {
        out.push(change(
            format!("{prefix}c{}-", c + 1),
            Status::OnlyBase,
            Some(at(ta_index, None, Some(c), headers_a[c].clone())),
            None,
            None,
        ));
    }
    for c in (0..ib.len()).filter(|&c| pair_b[c].is_none()) {
        out.push(change(
            format!("{prefix}c-{}", c + 1),
            Status::OnlyOther,
            None,
            Some(at(tb_index, None, Some(c), headers_b[c].clone())),
            None,
        ));
    }
    for &(ra, rb) in &rows.pairs {
        if rows.moved.contains(&(ra, rb)) {
            out.push(change(
                format!("{prefix}r{}-{}", ra + 1, rb + 1),
                Status::Moved,
                Some(at(ta_index, Some(ra), None, row_text(&ga[ra]))),
                Some(at(tb_index, Some(rb), None, row_text(&gb[rb]))),
                None,
            ));
        }
        // Only the column pairs either row reaches can differ, in column
        // pair order.
        let mut reached: Vec<usize> =
            pair_a[..ga[ra].len()].iter().chain(&pair_b[..gb[rb].len()]).flatten().copied().collect();
        reached.sort_unstable();
        reached.dedup();
        for (ca, cb) in reached.into_iter().map(|k| cols.pairs[k]) {
            let id = format!("{prefix}r{}-{}c{}-{}", ra + 1, rb + 1, ca + 1, cb + 1);
            let (cell_a, cell_b) = (cell_at(&cells_a, ra, ca), cell_at(&cells_b, rb, cb));
            let labelled = |cell: Option<&Cell>, place: Place| Place { label: cell.and_then(Cell::labels), ..place };
            // Compared by content (computed results as their
            // instructions), shown by text.
            if at_grid(&ka, ra, ca) != at_grid(&kb, rb, cb) {
                let (x, y) = (at_grid(&ga, ra, ca).unwrap_or_default(), at_grid(&gb, rb, cb).unwrap_or_default());
                out.push(change(
                    id.clone(),
                    Status::Changed,
                    Some(labelled(cell_a, at(ta_index, Some(ra), Some(ca), x.to_owned()))),
                    Some(labelled(cell_b, at(tb_index, Some(rb), Some(cb), y.to_owned()))),
                    None,
                ));
                work.to_mark.push(out.len() - 1);
            }
            // Only real cells, which are opposite each other, hold fields.
            let same = at_grid(&ka, ra, ca) == at_grid(&kb, rb, cb);
            let computed = same && at_grid(&ga, ra, ca) != at_grid(&gb, rb, cb);
            if let (Some(x), Some(y)) = (cell_a, cell_b) {
                let each = (cell_paragraphs(&x.blocks), cell_paragraphs(&y.blocks));
                let places = || {
                    let place =
                        |table, r, c, cell: &Cell| labelled(Some(cell), at(table, Some(r), Some(c), cell.text()));
                    (place(ta_index, ra, ca, x), place(tb_index, rb, cb, y))
                };
                let mut numbers = renumbered(&each.0, &each.1, same);
                numbers.computed |= computed;
                list_numbering(numbers, &id, &owned(heading), places, (&each.0, &each.1), out, work);
                seen_a.insert((ra, ca));
                seen_b.insert((rb, cb));
                work.references.push((note_refs(&x.blocks), note_refs(&y.blocks)));
                let spot = |table, r, c, cell| Spot {
                    place: labelled(Some(cell), at(table, Some(r), Some(c), String::new())),
                    heading: owned(heading),
                };
                let (oa, ob) = (Objects::of_blocks(&x.blocks), Objects::of_blocks(&y.blocks));
                compare_objects((&oa, &spot(ta_index, ra, ca, x)), (&ob, &spot(tb_index, rb, cb, y)), &id, out, work);
            }
        }
    }
    for r in (0..ga.len()).filter(|r| !used_ra.contains(r)) {
        out.push(change(
            format!("{prefix}r{}-", r + 1),
            Status::OnlyBase,
            Some(at(ta_index, Some(r), None, row_text(&ga[r]))),
            None,
            None,
        ));
    }
    for r in (0..gb.len()).filter(|r| !used_rb.contains(r)) {
        out.push(change(
            format!("{prefix}r-{}", r + 1),
            Status::OnlyOther,
            None,
            Some(at(tb_index, Some(r), None, row_text(&gb[r]))),
            None,
        ));
    }
    // Pictures and text boxes in cells with none opposite: in rows or
    // columns only one side has, or facing an empty grid position.
    lone_cells((ta_index, &cells_a), &seen_a, true, prefix, &owned(heading), out, work);
    lone_cells((tb_index, &cells_b), &seen_b, false, prefix, &owned(heading), out, work);
}

/// The cell at a grid position, if one starts there and is not merged
/// into the cell above.
fn cell_at<'t>(g: &[Vec<Option<&'t Cell>>], row: usize, col: usize) -> Option<&'t Cell> {
    g[row].get(col).copied().flatten().filter(|c| !c.merged_up)
}

/// The `k`th text box at `at`, as a unit to compare.
fn text_box_unit<'d>(text: Rc<UnitText<'d>>, at: &Spot, k: usize) -> Unit<'d> {
    let place = Place { textbox: Some(k + 1), ..at.place.clone() };
    Unit { text, spot: Spot { place, heading: at.heading.clone() } }
}

/// The note references in `blocks`, table cells included, not those in
/// text boxes (which pair with their text boxes).
fn note_refs(blocks: &[Block]) -> Vec<&NoteRef> {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            Block::Paragraph(p) => out.extend(&p.notes),
            Block::Table(t) => out.extend(t.rows.iter().flat_map(|r| &r.cells).flat_map(|c| note_refs(&c.blocks))),
        }
    }
    out
}

/// Every note reference in `blocks`, text boxes included.
fn all_note_refs(blocks: &[Block]) -> Vec<&NoteRef> {
    all_paragraphs(blocks).into_iter().flat_map(|p| &p.notes).collect()
}

/// One side's place and headings, for changes found there.
#[derive(Clone)]
struct Spot {
    place: Place,
    heading: Vec<String>,
}

/// The pictures and text boxes of a paragraph or a cell (not those inside
/// its text boxes, which belong to them).
#[derive(Default)]
struct Objects<'d> {
    pictures: Vec<&'d Image>,
    text_boxes: Vec<&'d TextBox>,
}

impl<'d> Objects<'d> {
    fn of_paragraph(p: &'d Paragraph) -> Self {
        Objects { pictures: p.pictures.iter().collect(), text_boxes: p.text_boxes.iter().collect() }
    }

    /// Those of a cell's paragraphs, nested tables included.
    fn of_blocks(blocks: &'d [Block]) -> Self {
        fn walk<'d>(blocks: &'d [Block], out: &mut Objects<'d>) {
            for block in blocks {
                match block {
                    Block::Paragraph(p) => {
                        out.pictures.extend(&p.pictures);
                        out.text_boxes.extend(&p.text_boxes);
                    }
                    Block::Table(t) => {
                        for cell in t.rows.iter().flat_map(|r| &r.cells) {
                            walk(&cell.blocks, out);
                        }
                    }
                }
            }
        }
        let mut out = Objects::default();
        walk(blocks, &mut out);
        out
    }
}

/// Pairs two lists by key: the k-th occurrence of a key on one side with
/// its k-th occurrence on the other. Returns those pairs and what is left
/// on each side, in order. Swapping the sides swaps the result.
fn pair_by_key<K: Eq + std::hash::Hash>(a: &[K], b: &[K]) -> (Vec<(usize, usize)>, Vec<usize>, Vec<usize>) {
    let mut waiting: HashMap<&K, VecDeque<usize>> = HashMap::new();
    for (j, k) in b.iter().enumerate() {
        waiting.entry(k).or_default().push_back(j);
    }
    let (mut pairs, mut rest_a) = (Vec::new(), Vec::new());
    for (i, k) in a.iter().enumerate() {
        match waiting.get_mut(k).and_then(VecDeque::pop_front) {
            Some(j) => pairs.push((i, j)),
            None => rest_a.push(i),
        }
    }
    let used: HashSet<usize> = pairs.iter().map(|p| p.1).collect();
    let rest_b = (0..b.len()).filter(|j| !used.contains(j)).collect();
    (pairs, rest_a, rest_b)
}

/// Pairs what equal keys did not pair by position; returns the pairs and
/// what is left over on each side.
fn by_position(rest_a: &[usize], rest_b: &[usize]) -> (Vec<(usize, usize)>, Vec<usize>, Vec<usize>) {
    let n = rest_a.len().min(rest_b.len());
    let pairs = rest_a[..n].iter().copied().zip(rest_b[..n].iter().copied()).collect();
    (pairs, rest_a[n..].to_vec(), rest_b[n..].to_vec())
}

/// Compares the pictures and text boxes of a pair of paragraphs or cells
/// (or of one, against nothing). `prefix` is the pair's id, which the
/// changes' ids extend: `i1-2` for a picture, `x1-2` for a text box.
fn compare_objects<'d>(
    (a, at_a): (&Objects<'d>, &Spot),
    (b, at_b): (&Objects<'d>, &Spot),
    prefix: &str,
    out: &mut Vec<Change>,
    work: &mut Work<'d>,
) {
    let pictures = |o: &Objects<'_>| o.pictures.iter().map(|&i| i.clone()).collect::<Vec<Image>>();
    compare_pictures(&pictures(a), &pictures(b), (at_a, at_b), prefix, out);
    // A text box's key is everything compared in it: its content (computed
    // results as their instructions, so boxes reordered and recomputed
    // still pair, and count as computed) and its pictures.
    let texts = |o: &Objects<'d>| -> Vec<Rc<UnitText<'d>>> {
        o.text_boxes.iter().map(|t| Rc::new(unit_text(&t.blocks))).collect()
    };
    let (ta, tb) = (texts(a), texts(b));
    let key = |t: &Rc<UnitText<'_>>| -> (String, Vec<String>) {
        let ids: Vec<String> = t.pictures.iter().map(Image::id).collect();
        (t.content.clone(), ids)
    };
    let (ka, kb): (Vec<_>, Vec<_>) = (ta.iter().map(key).collect(), tb.iter().map(key).collect());
    let (equal, rest_a, rest_b) = pair_by_key(&ka, &kb);
    let (pairs, only_a, only_b) = by_position(&rest_a, &rest_b);
    let unit = |texts: &[Rc<UnitText<'d>>], at: &Spot, k: usize| text_box_unit(Rc::clone(&texts[k]), at, k);
    let mut paired: Vec<(usize, usize)> = equal.into_iter().chain(pairs).collect();
    paired.sort_unstable();
    for &(x, y) in &paired {
        work.references.push((all_note_refs(&a.text_boxes[x].blocks), all_note_refs(&b.text_boxes[y].blocks)));
        let id = format!("{prefix}x{}-{}", x + 1, y + 1);
        compare_unit(Kind::Textbox, &id, &id, Some(unit(&ta, at_a, x)), Some(unit(&tb, at_b, y)), out, work);
    }
    for x in only_a {
        let id = format!("{prefix}x{}-", x + 1);
        compare_unit(Kind::Textbox, &id, &id, Some(unit(&ta, at_a, x)), None, out, work);
    }
    for y in only_b {
        let id = format!("{prefix}x-{}", y + 1);
        compare_unit(Kind::Textbox, &id, &id, None, Some(unit(&tb, at_b, y)), out, work);
    }
}

/// Compares two lists of pictures: equal images pair first, in order;
/// the rest pair by position as replaced, and what is left was inserted or
/// deleted.
fn compare_pictures(a: &[Image], b: &[Image], (at_a, at_b): (&Spot, &Spot), prefix: &str, out: &mut Vec<Change>) {
    let (_, rest_a, rest_b) = pair_by_key(a, b);
    let (pairs, only_a, only_b) = by_position(&rest_a, &rest_b);
    let place = |at: &Spot, k: usize, image: &Image| Place {
        picture: Some(k + 1),
        image: Some(image.id()),
        text: String::new(),
        ..at.place.clone()
    };
    let change = |id: String, status, base: Option<Place>, other: Option<Place>, heading: &[String]| Change {
        id,
        kind: Kind::Picture,
        status,
        heading: heading.to_vec(),
        base,
        other,
        marks: None,
    };
    for (x, y) in pairs {
        out.push(change(
            format!("{prefix}i{}-{}", x + 1, y + 1),
            Status::Changed,
            Some(place(at_a, x, &a[x])),
            Some(place(at_b, y, &b[y])),
            &at_b.heading,
        ));
    }
    for x in only_a {
        out.push(change(
            format!("{prefix}i{}-", x + 1),
            Status::OnlyBase,
            Some(place(at_a, x, &a[x])),
            None,
            &at_a.heading,
        ));
    }
    for y in only_b {
        out.push(change(
            format!("{prefix}i-{}", y + 1),
            Status::OnlyOther,
            None,
            Some(place(at_b, y, &b[y])),
            &at_b.heading,
        ));
    }
}

/// A note, header, footer, or text box: blocks compared as one text.
struct Unit<'d> {
    text: Rc<UnitText<'d>>,
    spot: Spot,
}

impl Unit<'_> {
    /// The place of a unit only one file has: its text, or without any the
    /// labels it shows.
    fn alone(&self) -> Place {
        let numbering = if self.text.text.is_empty() { describe_numbering(&self.text.paragraphs) } else { None };
        Place { numbering, ..self.spot.place.with_text(self.text.text.clone()) }
    }
}

/// What a unit compares: its text (its non-blank paragraphs joined by
/// newlines, table cells and text boxes included), the same with computed
/// results replaced by their instructions, its pictures, and the paragraphs
/// that show something: text, a label, or a computed field.
struct UnitText<'d> {
    text: String,
    content: String,
    paragraphs: Vec<&'d Paragraph>,
    pictures: Vec<Image>,
}

impl UnitText<'_> {
    /// Shows nothing and holds no computed field, as no unit does.
    fn is_blank(&self) -> bool {
        self.paragraphs.is_empty() && self.pictures.is_empty()
    }
}

/// The text of the paragraphs with text, and the content of those and of
/// the paragraphs whose computed fields have an empty saved result (so a
/// footer of an empty PAGE differs from one of an empty NUMPAGES).
fn unit_text(blocks: &[Block]) -> UnitText<'_> {
    let mut paragraphs = all_paragraphs(blocks);
    let pictures = paragraphs.iter().flat_map(|p| p.pictures.iter().cloned()).collect();
    let texts: Vec<&str> = paragraphs.iter().map(|p| p.text.as_str()).filter(|t| !t.trim().is_empty()).collect();
    let text = texts.join("\n");
    let content = paragraphs.iter().filter(|p| is_worded(p)).map(|p| p.content()).collect::<Vec<_>>().join("\n");
    paragraphs.retain(|p| is_worded(p) || !p.label().is_empty());
    UnitText { text, content, paragraphs, pictures }
}

/// Compares a unit with its counterpart, or lists it as only one file's:
/// `id` names the unit's change, and its pictures' and numbering's ids
/// extend `pictures_prefix`.
fn compare_unit(
    kind: Kind,
    id: &str,
    pictures_prefix: &str,
    a: Option<Unit<'_>>,
    b: Option<Unit<'_>>,
    out: &mut Vec<Change>,
    work: &mut Work<'_>,
) {
    let change = |status, base: Option<Place>, other: Option<Place>, heading: &[String]| Change {
        id: id.to_owned(),
        kind,
        status,
        heading: heading.to_vec(),
        base,
        other,
        marks: None,
    };
    match (a, b) {
        (Some(a), Some(b)) => {
            let (ta, tb) = (&a.text, &b.text);
            if ta.content != tb.content {
                let (base, other) = (a.spot.place.with_text(ta.text.clone()), b.spot.place.with_text(tb.text.clone()));
                out.push(change(Status::Changed, Some(base), Some(other), &b.spot.heading));
                work.to_mark.push(out.len() - 1);
            }
            let same = ta.content == tb.content;
            let computed = same && ta.text != tb.text;
            let places = || (a.spot.place.with_text(ta.text.clone()), b.spot.place.with_text(tb.text.clone()));
            let each = (ta.paragraphs.as_slice(), tb.paragraphs.as_slice());
            let mut numbers = renumbered(each.0, each.1, same);
            numbers.computed |= computed;
            list_numbering(numbers, pictures_prefix, &b.spot.heading, places, each, out, work);
            compare_pictures(&ta.pictures, &tb.pictures, (&a.spot, &b.spot), pictures_prefix, out);
        }
        (Some(a), None) => {
            let place = a.alone();
            out.push(change(Status::OnlyBase, Some(place), None, &a.spot.heading));
            compare_pictures(&a.text.pictures, &[], (&a.spot, &a.spot), pictures_prefix, out);
        }
        (None, Some(b)) => {
            let place = b.alone();
            out.push(change(Status::OnlyOther, None, Some(place), &b.spot.heading));
            compare_pictures(&[], &b.text.pictures, (&b.spot, &b.spot), pictures_prefix, out);
        }
        (None, None) => {}
    }
}

/// Footnotes, then endnotes. Notes referenced from a pair of body
/// paragraphs, table cells, or text boxes pair in reference order; the
/// rest pair by similarity of their words.
fn compare_notes(
    base: &Document,
    other: &Document,
    (a, b): (&Side<'_>, &Side<'_>),
    out: &mut Vec<Change>,
    work: &mut Work<'_>,
) {
    let mut references = std::mem::take(&mut work.references);
    // Two pairs may name the same note on one side and different notes on
    // the other; the first pair taken wins. They are taken in the order of
    // one file's references, the same file whichever is the base, so
    // swapping the files mirrors the result.
    let order = |d: &Document| -> HashMap<*const NoteRef, usize> {
        let refs = all_paragraphs(&d.body).into_iter().flat_map(|p| &p.notes);
        refs.enumerate().map(|(k, r)| (std::ptr::from_ref(r), k)).collect()
    };
    let (by_a, (order_a, order_b)) = (notes_hash(base) <= notes_hash(other), (order(base), order(other)));
    references.retain(|(x, y)| !x.is_empty() && !y.is_empty());
    references.sort_by_key(|(x, y)| {
        let (refs, order) = if by_a { (x, &order_a) } else { (y, &order_b) };
        order.get(&std::ptr::from_ref(refs[0])).copied()
    });
    for kind in [NoteKind::Footnote, NoteKind::Endnote] {
        let (na, nb) = (notes_of(base, kind), notes_of(other, kind));
        if na.is_empty() && nb.is_empty() {
            continue;
        }
        let (ra, rb) = (References::new(a, na, kind), References::new(b, nb, kind));
        let (mut used_a, mut used_b) = (vec![false; na.len()], vec![false; nb.len()]);
        let mut paired = Vec::new();
        for (refs_a, refs_b) in &references {
            for (x, y) in ra.among(refs_a).zip(rb.among(refs_b)) {
                if !used_a[x] && !used_b[y] {
                    (used_a[x], used_b[y]) = (true, true);
                    paired.push((x, y));
                }
            }
        }
        // The rest: equal notes first, in order, then by similarity.
        let free_a: Vec<usize> = (0..na.len()).filter(|&x| !used_a[x]).collect();
        let free_b: Vec<usize> = (0..nb.len()).filter(|&y| !used_b[y]).collect();
        let (ta, tb) = (unit_texts(na), unit_texts(nb));
        let ka: Vec<&str> = free_a.iter().map(|&x| ta[x].content.as_str()).collect();
        let kb: Vec<&str> = free_b.iter().map(|&y| tb[y].content.as_str()).collect();
        let (equal, rest_a, rest_b) = pair_by_key(&ka, &kb);
        for (x, y) in equal {
            (used_a[free_a[x]], used_b[free_b[y]]) = (true, true);
            paired.push((free_a[x], free_b[y]));
        }
        let free_a: Vec<usize> = rest_a.into_iter().map(|x| free_a[x]).collect();
        let free_b: Vec<usize> = rest_b.into_iter().map(|y| free_b[y]).collect();
        if !free_a.is_empty() && !free_b.is_empty() {
            let item = |t: &UnitText<'_>| {
                let mut tokens: Vec<u64> = words(&t.text).map(|w| fnv(&[b"n", w.as_bytes()])).collect();
                tokens.sort_unstable();
                Item { key: None, tokens, shape: 0 }
            };
            let ia: Vec<Item> = free_a.iter().map(|&x| item(&ta[x])).collect();
            let ib: Vec<Item> = free_b.iter().map(|&y| item(&tb[y])).collect();
            for (x, y) in pair(&ia, &ib, false, true, work).pairs {
                (used_a[free_a[x]], used_b[free_b[y]]) = (true, true);
                paired.push((free_a[x], free_b[y]));
            }
        }
        paired.sort_by_key(|&(x, y)| (y, x));
        let letter = if kind == NoteKind::Footnote { 'f' } else { 'e' };
        let tag = |n: Option<usize>| n.map_or_else(|| "-".to_owned(), |n| format!("{letter}{}", n + 1));
        let one = |x: Option<usize>, y: Option<usize>, out: &mut Vec<Change>, work: &mut Work<'_>| {
            let prefix = format!("note:{}:{}:", tag(x), tag(y));
            let ua = x.map(|x| Unit { text: Rc::clone(&ta[x]), spot: ra.spot(x) });
            let ub = y.map(|y| Unit { text: Rc::clone(&tb[y]), spot: rb.spot(y) });
            compare_unit(Kind::Note, &format!("{prefix}note"), &prefix, ua, ub, out, work);
        };
        for (x, y) in paired {
            one(Some(x), Some(y), out, work);
        }
        for x in (0..na.len()).filter(|&x| !used_a[x]) {
            one(Some(x), None, out, work);
        }
        for y in (0..nb.len()).filter(|&y| !used_b[y]) {
            one(None, Some(y), out, work);
        }
    }
}

/// A hash of a file's notes and the references to them in the body, to
/// choose an orientation by.
fn notes_hash(d: &Document) -> u64 {
    let mut parts: Vec<String> = Vec::new();
    for note in d.footnotes.iter().chain(&d.endnotes) {
        parts.push(unit_text(&note.blocks).content);
    }
    for r in all_paragraphs(&d.body).into_iter().flat_map(|p| &p.notes) {
        parts.push(format!("{:?}:{}", r.kind, r.id));
    }
    let refs: Vec<&[u8]> = parts.iter().map(String::as_bytes).collect();
    fnv(&refs)
}

fn unit_texts(notes: &[Note]) -> Vec<Rc<UnitText<'_>>> {
    notes.iter().map(|n| Rc::new(unit_text(&n.blocks))).collect()
}

fn notes_of(d: &Document, kind: NoteKind) -> &[Note] {
    match kind {
        NoteKind::Footnote => &d.footnotes,
        NoteKind::Endnote => &d.endnotes,
    }
}

/// One file's notes of one kind: their indices by id, and where each is
/// first referenced in the body.
struct References<'s> {
    kind: NoteKind,
    by_id: HashMap<&'s str, usize>,
    /// By note index: the referencing paragraph (or, for a text box, the
    /// paragraph anchoring it) or table cell, and the block holding it.
    at: Vec<Option<(Place, &'s SideBlock<'s>)>>,
}

impl<'s> References<'s> {
    fn new(side: &'s Side<'s>, notes: &'s [Note], kind: NoteKind) -> Self {
        let by_id: HashMap<&str, usize> = notes.iter().enumerate().map(|(k, n)| (n.id.as_str(), k)).rev().collect();
        let mut at = vec![None; notes.len()];
        let mut place = |blocks: &[Block], here: &Place, blk: &'s SideBlock<'s>| {
            for r in all_paragraphs(blocks).into_iter().flat_map(|p| &p.notes).filter(|r| r.kind == kind) {
                if let Some(&k) = by_id.get(r.id.as_str()) {
                    at[k].get_or_insert_with(|| (here.clone(), blk));
                }
            }
        };
        for blk in &side.blocks {
            match blk.block {
                Block::Paragraph(_) => place(std::slice::from_ref(blk.block), &blk.place(), blk),
                Block::Table(t) => {
                    for (r, row) in layout(t, |c: &Cell| c).iter().enumerate() {
                        for (c, cell) in row.iter().enumerate() {
                            if let Some(cell) = cell {
                                let label = cell.labels();
                                let here = Place { row: Some(r + 1), column: Some(c + 1), label, ..blk.place() };
                                place(&cell.blocks, &here, blk);
                            }
                        }
                    }
                }
            }
        }
        References { kind, by_id, at }
    }

    /// The notes `refs` name, by index, in order.
    fn among<'p>(&'p self, refs: &'p [&NoteRef]) -> impl Iterator<Item = usize> + 'p {
        refs.iter().filter(move |r| r.kind == self.kind).filter_map(|r| self.by_id.get(r.id.as_str()).copied())
    }

    fn spot(&self, k: usize) -> Spot {
        let (mut place, heading) = match &self.at[k] {
            Some((place, blk)) => (place.clone(), blk.heading()),
            None => (Place::default(), Vec::new()),
        };
        match self.kind {
            NoteKind::Footnote => place.footnote = Some(k + 1),
            NoteKind::Endnote => place.endnote = Some(k + 1),
        }
        Spot { place, heading }
    }
}

/// Headers, then footers, by section and slot. Each pairing of two parts
/// (or of a part and nothing) is compared once, at the first section and
/// slot showing it, so a header every section inherits is one change. The
/// parts each section shows are found in one pass, and each part's text
/// once.
fn compare_headers(base: &Document, other: &Document, out: &mut Vec<Change>, work: &mut Work<'_>) {
    let (na, nb) = (base.sections.len(), other.sections.len());
    if na == 0 || nb == 0 {
        return;
    }
    for (footer, kind) in [(false, Kind::Header), (true, Kind::Footer)] {
        fn texts(stories: &[Story]) -> Vec<Rc<UnitText<'_>>> {
            stories.iter().map(|s| Rc::new(unit_text(&s.blocks))).collect()
        }
        let (ta, tb) = (texts(stories_of(base, footer)), texts(stories_of(other, footer)));
        // A blank part shows nothing, as no part does.
        let shown = |d: &Document, texts: &[Rc<UnitText<'_>>]| -> Vec<[Option<usize>; 3]> {
            let visible = |x: Option<usize>| x.filter(|&x| texts.get(x).is_some_and(|t| !t.is_blank()));
            d.shown_headers(footer).iter().map(|s| HeaderType::ALL.map(|slot| visible(s.get(slot)))).collect()
        };
        let (sa, sb) = (shown(base, &ta), shown(other, &tb));
        let mut seen = HashSet::new();
        for k in 0..na.max(nb) {
            // A section only one file has compares with the other's last.
            let (ka, kb) = (k.min(na - 1), k.min(nb - 1));
            for (s, slot) in HeaderType::ALL.into_iter().enumerate() {
                let (mut ea, mut eb) = (sa[ka][s], sb[kb][s]);
                // A first-page part is shown only in a section that asks
                // for one: the last section's is no stand-in for a section
                // after it that shows none.
                if slot == HeaderType::First {
                    if k >= na && eb.is_none() {
                        ea = None;
                    }
                    if k >= nb && ea.is_none() {
                        eb = None;
                    }
                }
                if (ea.is_none() && eb.is_none()) || !seen.insert((ea, eb)) {
                    continue;
                }
                let tag = |e: Option<usize>, k: usize| {
                    e.map_or_else(|| "-".to_owned(), |_| format!("s{}.{}", k + 1, slot.as_str()))
                };
                let prefix = format!("{}:{}:{}:", kind.as_str(), tag(ea, ka), tag(eb, kb));
                let ua = ea.map(|x| header_unit(Rc::clone(&ta[x]), ka, slot));
                let ub = eb.map(|x| header_unit(Rc::clone(&tb[x]), kb, slot));
                compare_unit(kind, &format!("{prefix}{}", kind.as_str()), &prefix, ua, ub, out, work);
            }
        }
    }
}

fn stories_of(d: &Document, footer: bool) -> &[Story] {
    if footer { &d.footers } else { &d.headers }
}

/// A header or footer shown in `slot` of section `k` (0-based).
fn header_unit(text: Rc<UnitText<'_>>, k: usize, slot: HeaderType) -> Unit<'_> {
    let place = Place { section: Some(k + 1), slot: Some(slot.as_str()), ..Place::default() };
    Unit { text, spot: Spot { place, heading: Vec::new() } }
}

/// Sections by index: their page setup.
fn compare_sections(base: &Document, other: &Document, out: &mut Vec<Change>, work: &mut Work<'_>) {
    for k in 0..base.sections.len().max(other.sections.len()) {
        let place = |d: &Document| {
            d.sections.get(k).map(|s| Place { section: Some(k + 1), text: s.describe(), ..Place::default() })
        };
        let (a, b) = (place(base), place(other));
        let (id, status) = match (&a, &b) {
            (Some(x), Some(y)) if x.text == y.text => continue,
            (Some(_), Some(_)) => (format!("section:s{0}:s{0}:section", k + 1), Status::Changed),
            (Some(_), None) => (format!("section:s{}:-:section", k + 1), Status::OnlyBase),
            (None, Some(_)) => (format!("section:-:s{}:section", k + 1), Status::OnlyOther),
            (None, None) => continue,
        };
        let marked = status == Status::Changed;
        out.push(Change { id, kind: Kind::Section, status, heading: Vec::new(), base: a, other: b, marks: None });
        if marked {
            work.to_mark.push(out.len() - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use super::{Change, Kind, Place, Side, Status, mark, strip_label};
    use crate::docx::model::{Block, Document, Paragraph, Section, View};
    use crate::textdiff::Marker;

    #[test]
    fn blocks_under_one_heading_share_its_text() {
        let p = |outline: Option<u8>, text: &str| {
            Block::Paragraph(Paragraph { outline, text: text.to_owned(), ..Paragraph::default() })
        };
        let long = "Heading ".repeat(8 * 1024);
        let doc = Document {
            view: View::Accept,
            body: vec![p(Some(0), &long), p(None, "one"), p(None, "two"), p(Some(1), "Sub"), p(None, "three")],
            sections: vec![Section::default()],
            headers: Vec::new(),
            footers: Vec::new(),
            even_and_odd: false,
            footnotes: Vec::new(),
            endnotes: Vec::new(),
            styles: Vec::new(),
            revisions: Vec::new(),
            not_compared: Vec::new(),
            unlabelled: Vec::new(),
            comments: 0,
            macros: false,
            images: BTreeMap::new(),
        };
        let side = Side::new(&doc);
        let heading = |k: usize| &side.blocks[k].heading;
        // One path for the blocks under the heading, not a copy each.
        assert!(Rc::ptr_eq(heading(1), heading(2)));
        // A deeper path shares the text of the heading above it.
        assert_eq!(heading(4).len(), 2);
        assert!(Rc::ptr_eq(&heading(1)[0], &heading(4)[0]));
        assert_eq!(side.blocks[4].heading(), [long.trim().to_owned(), "Sub".to_owned()]);
    }

    #[test]
    fn marks_spend_their_budget_in_the_same_order_whichever_file_is_the_base() {
        let pairs = [
            ("red green blue cyan one two three four five six", "red green blue cyan one 2 three four 5 six"),
            ("alpha beta gamma delta one two three four five six", "alpha beta gamma delta one 2 three four 5 six"),
        ];
        let change = |base: &str, other: &str| Change {
            id: String::new(),
            kind: Kind::Text,
            status: Status::Changed,
            heading: Vec::new(),
            base: Some(Place { text: base.to_owned(), ..Place::default() }),
            other: Some(Place { text: other.to_owned(), ..Place::default() }),
            marks: None,
        };
        // Enough budget to mark one pair in full; the other keeps only
        // its shared ends.
        let mut given: Vec<Change> = pairs.iter().map(|(a, b)| change(a, b)).collect();
        mark(&mut given, &mut [0, 1], Marker::with_budget(60));
        // Swapped files: texts turned round and found in the other order.
        let mut swapped: Vec<Change> = pairs.iter().map(|(a, b)| change(b, a)).collect();
        mark(&mut swapped, &mut [1, 0], Marker::with_budget(60));
        for (g, s) in given.iter().zip(&swapped) {
            let (g, s) = (g.marks.as_ref().unwrap(), s.marks.as_ref().unwrap());
            assert_eq!((&g.base, &g.other), (&s.other, &s.base));
        }
        // The lesser texts ("alpha ...") are marked first, in full.
        let runs = |c: &Change| c.marks.as_ref().unwrap().base.len();
        assert_eq!((runs(&given[0]), runs(&given[1])), (1, 2));
    }

    #[test]
    fn typed_labels_are_dropped_from_heading_keys() {
        for (text, rest) in [
            ("제3조 (기간)", "(기간)"),
            ("제 12 조 목적", "목적"),
            ("1. Scope", "Scope"),
            ("1.1 Fees", "Fees"),
            ("2.3.4. Terms", "Terms"),
            ("(a) Notices", "Notices"),
            ("a) Notices", "Notices"),
            ("① 계약", "계약"),
            ("가. 목적", "목적"),
            ("3 Fees", "3 Fees"),
            ("Fees", "Fees"),
            ("2026 budget", "2026 budget"),
            ("Mr. Smith", "Mr. Smith"),
            ("제목", "제목"),
            ("1.", "1."),
            ("1.5% rise", "1.5% rise"),
            ("3.5 Fees", "Fees"),
        ] {
            assert_eq!(strip_label(text), rest, "{text}");
        }
    }
}
