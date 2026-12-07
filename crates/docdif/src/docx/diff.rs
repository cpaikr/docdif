//! The comparison of two documents' bodies.
//!
//! - **Blocks** (paragraphs and tables) align as one sequence
//!   ([`crate::align`]). A heading's label is its normalized text with any
//!   typed number (제3조, 1.1, (a)) dropped; every block's tokens are its
//!   words. Blank paragraphs are not compared. Blocks left unpaired on both
//!   sides then pair by similarity wherever they sit, so a paragraph moved
//!   and edited is one paragraph. A pair outside the longest in-order run
//!   moved.
//! - **Tables** that pair align their columns by header and content, then
//!   their rows the same way as blocks, each row described by its cells in
//!   aligned columns, so reordered columns are one moved column and leave
//!   the rows' pairing alone; cells then compare by text. A blank table,
//!   row, or column pairs with a blank one.
//! - **Text** compares exactly; a changed paragraph or cell carries both
//!   texts and the changed words ([`crate::textdiff`]).
//!
//! Every pairing runs in a fixed orientation (by a content hash of the two
//! sides) and is turned round when that is not the order given, so swapping
//! the files mirrors the result. Ties break by index, never by hash order.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use serde::Serialize;

use super::model::{Block, Cell, Document, Paragraph, Table};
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
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Paragraph, Kind::Text, Kind::Table];

    pub const fn as_str(self) -> &'static str {
        match self {
            Kind::Paragraph => "paragraph",
            Kind::Text => "text",
            Kind::Table => "table",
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
/// in the view read; `row` and `column` count a table's rows and grid
/// columns.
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
    pub text: String,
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
}

pub fn compare(base: &Document, other: &Document, options: &CompareOptions) -> Comparison {
    let a = Side::new(base);
    let b = Side::new(other);
    let mut work = Work { fell_back: false, to_mark: Vec::new() };
    let matched = match options.align {
        AlignMode::Position => positional(a.blocks.len(), b.blocks.len()),
        AlignMode::Content => {
            let ia: Vec<Item> = a.blocks.iter().map(|blk| block_item(blk.block)).collect();
            let ib: Vec<Item> = b.blocks.iter().map(|blk| block_item(blk.block)).collect();
            pair(&ia, &ib, false, true, &mut work)
        }
    };

    let mut changes = Vec::new();
    // The block pair, by index into `pairs`, each change was found in.
    let mut owner: Vec<usize> = Vec::new();
    let mut pairs = Vec::new();
    let mut summary = Summary::default();
    let (mut used_a, mut used_b) = (HashSet::new(), HashSet::new());
    for &(i, j) in &matched.pairs {
        used_a.insert(i);
        used_b.insert(j);
        let moved = matched.moved.contains(&(i, j));
        let before = changes.len();
        compare_blocks(&a.blocks[i], &b.blocks[j], moved, &mut changes, &mut work);
        owner.resize(changes.len(), pairs.len());
        let status = if moved {
            Status::Moved
        } else if changes.len() > before {
            Status::Changed
        } else {
            Status::Same
        };
        pairs.push((Some(i), Some(j), status));
    }
    for i in (0..a.blocks.len()).filter(|i| !used_a.contains(i)) {
        changes.push(lone(&a.blocks[i], true));
        owner.push(pairs.len());
        pairs.push((Some(i), None, Status::OnlyBase));
    }
    for j in (0..b.blocks.len()).filter(|j| !used_b.contains(j)) {
        changes.push(lone(&b.blocks[j], false));
        owner.push(pairs.len());
        pairs.push((None, Some(j), Status::OnlyOther));
    }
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
    // Every change sorts with the block pair it was found in, a pair of a
    // paragraph and a table included. Stable: changes within one block
    // pair keep the order they were found in.
    let mut owned: Vec<(usize, Change)> = owner.into_iter().map(|k| rank[k]).zip(changes).collect();
    owned.sort_by_key(|(r, _)| *r);
    let changes: Vec<Change> = owned.into_iter().map(|(_, c)| c).collect();

    for (_, _, status) in &pairs {
        summary.blocks.add(*status);
    }
    for c in &changes {
        *summary.changes.entry(c.kind.as_str()).or_default() += 1;
    }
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
    let mut listed = Vec::new();
    for c in changes {
        let wanted = options.kinds.is_empty() || options.kinds.contains(&c.kind);
        if wanted && (options.limit == 0 || listed.len() < options.limit) {
            listed.push(c);
        } else {
            *omitted.entry(c.kind.as_str()).or_default() += 1;
        }
    }
    Comparison { summary, listed: listed.len(), changes: listed, omitted, blocks, fell_back: work.fell_back }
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

struct Work {
    fell_back: bool,
    /// Changes, by index, whose two texts get marks once all are found.
    to_mark: Vec<usize>,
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
}

struct Side<'d> {
    blocks: Vec<SideBlock<'d>>,
}

impl<'d> Side<'d> {
    fn new(doc: &'d Document) -> Self {
        let mut blocks = Vec::new();
        let (mut paragraphs, mut tables) = (0, 0);
        let mut path: Vec<(u8, Rc<str>)> = Vec::new();
        let shared = |path: &[(u8, Rc<str>)]| -> Rc<[Rc<str>]> { path.iter().map(|(_, t)| Rc::clone(t)).collect() };
        let mut current = shared(&path);
        for block in &doc.body {
            match block {
                Block::Paragraph(p) => {
                    paragraphs += 1;
                    let heading = p.outline.filter(|_| !p.text.trim().is_empty());
                    if let Some(level) = heading {
                        path.retain(|(l, _)| *l < level);
                        current = shared(&path);
                    }
                    if !p.text.trim().is_empty() {
                        blocks.push(SideBlock { block, index: paragraphs, heading: Rc::clone(&current) });
                    }
                    if let Some(level) = heading {
                        path.push((level, Rc::from(p.text.trim())));
                        current = shared(&path);
                    }
                }
                Block::Table(_) => {
                    tables += 1;
                    blocks.push(SideBlock { block, index: tables, heading: Rc::clone(&current) });
                }
            }
        }
        Self { blocks }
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

fn paragraph_tokens(p: &Paragraph) -> Vec<u64> {
    words(&p.text).map(|w| fnv(&[b"p", w.as_bytes()])).collect()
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
fn pair(base: &[Item], other: &[Item], columns: bool, free: bool, work: &mut Work) -> Matched {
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
fn without_twins(items: &[Item], free: Vec<usize>, work: &mut Work) -> Vec<usize> {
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
fn best_first(a: &[usize], b: &[usize], sim: impl Fn(usize, usize) -> f64, work: &mut Work) -> Vec<(usize, usize)> {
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

/// A block only one side has.
fn lone(blk: &SideBlock<'_>, base: bool) -> Change {
    let (kind, tag) = match blk.block {
        Block::Paragraph(_) => (Kind::Paragraph, format!("p{}", blk.index)),
        Block::Table(_) => (Kind::Table, format!("t{}", blk.index)),
    };
    let doc_place = |s: &SideBlock<'_>| match s.block {
        Block::Paragraph(p) => Place { paragraph: Some(s.index), text: p.text.clone(), ..Place::default() },
        Block::Table(t) => Place { table: Some(s.index), text: table_text(t), ..Place::default() },
    };
    let (id, status, base_place, other_place) = if base {
        (format!("body:{tag}:-:{}", kind.as_str()), Status::OnlyBase, Some(doc_place(blk)), None)
    } else {
        (format!("body:-:{tag}:{}", kind.as_str()), Status::OnlyOther, None, Some(doc_place(blk)))
    };
    Change { id, kind, status, heading: blk.heading(), base: base_place, other: other_place, marks: None }
}

fn compare_blocks(a: &SideBlock<'_>, b: &SideBlock<'_>, moved: bool, out: &mut Vec<Change>, work: &mut Work) {
    let prefix = format!("body:{}:{}:", a.tag(), b.tag());
    match (a.block, b.block) {
        (Block::Paragraph(pa), Block::Paragraph(pb)) => {
            if moved {
                out.push(Change {
                    id: format!("{prefix}paragraph"),
                    kind: Kind::Paragraph,
                    status: Status::Moved,
                    heading: b.heading(),
                    base: Some(Place { paragraph: Some(a.index), text: pa.text.clone(), ..Place::default() }),
                    other: Some(Place { paragraph: Some(b.index), text: pb.text.clone(), ..Place::default() }),
                    marks: None,
                });
            }
            if pa.text != pb.text {
                out.push(Change {
                    id: format!("{prefix}text"),
                    kind: Kind::Text,
                    status: Status::Changed,
                    heading: b.heading(),
                    base: Some(Place { paragraph: Some(a.index), text: pa.text.clone(), ..Place::default() }),
                    other: Some(Place { paragraph: Some(b.index), text: pb.text.clone(), ..Place::default() }),
                    marks: None,
                });
                work.to_mark.push(out.len() - 1);
            }
        }
        (Block::Table(ta), Block::Table(tb)) => {
            if moved {
                out.push(Change {
                    id: format!("{prefix}table"),
                    kind: Kind::Table,
                    status: Status::Moved,
                    heading: b.heading(),
                    base: Some(Place { table: Some(a.index), text: table_text(ta), ..Place::default() }),
                    other: Some(Place { table: Some(b.index), text: table_text(tb), ..Place::default() }),
                    marks: None,
                });
            }
            compare_tables((a.index, ta), (b.index, tb), &prefix, &b.heading, out, work);
        }
        // Alignment keeps paragraphs and tables apart (their tokens never
        // meet); a positional pairing may still meet them.
        _ => {
            out.push(lone(a, true));
            out.push(lone(b, false));
        }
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
    t.rows
        .iter()
        .map(|r| {
            let mut row = Vec::new();
            let mut col = (r.before as usize).min(MAX_SPAN);
            for c in &r.cells {
                row.resize(col, None);
                row.push(Some(cell_text(c)));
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

fn compare_tables(
    (ta_index, ta): (usize, &Table),
    (tb_index, tb): (usize, &Table),
    prefix: &str,
    heading: &[Rc<str>],
    out: &mut Vec<Change>,
    work: &mut Work,
) {
    let (ga, gb) = (grid(ta), grid(tb));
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
            let (x, y) = (at_grid(&ga, ra, ca), at_grid(&gb, rb, cb));
            if x == y {
                continue;
            }
            let (x, y) = (x.unwrap_or_default(), y.unwrap_or_default());
            out.push(change(
                format!("{prefix}r{}-{}c{}-{}", ra + 1, rb + 1, ca + 1, cb + 1),
                Status::Changed,
                Some(at(ta_index, Some(ra), Some(ca), x.to_owned())),
                Some(at(tb_index, Some(rb), Some(cb), y.to_owned())),
                None,
            ));
            work.to_mark.push(out.len() - 1);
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
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::{Change, Kind, Place, Side, Status, mark, strip_label};
    use crate::docx::model::{Block, Document, Paragraph, View};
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
            sections: 1,
            styles: Vec::new(),
            revisions: Vec::new(),
            not_compared: Vec::new(),
            footnotes: 0,
            endnotes: 0,
            comments: 0,
            pictures: 0,
            macros: false,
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
