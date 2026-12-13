//! The label Word shows for each numbered paragraph (`제3조`, `1.1`,
//! `(a)`), computed from `numbering.xml` and the styles.
//!
//! The rules are Word's as `ListFormat.ListString` reports them (Word 16,
//! 2026-12-13; TODO.md "Verification"), not always the specification's:
//!
//! - **Which list and level.** `w:numId` and `w:ilvl` inherit apart, from
//!   the paragraph, its style, and the styles that one is based on; `numId`
//!   0 removes numbering and a missing level is the first. A level's
//!   `w:pStyle` does not choose the level, but only one style may number at
//!   each level of a list ([`Definitions::style_numbers`]).
//! - **Counters** belong to the abstract list, so every `w:num` over it
//!   continues one count. `w:startOverride` restarts it once, where its
//!   `w:num` is first used at a level it overrides. A paragraph clears the
//!   counts of the levels below its own, but for `w:lvlRestart`; a level
//!   skipped over counts as started.
//! - **What counts.** Empty paragraphs count. A paragraph wholly hidden, an
//!   empty one that only ends a section, and those of an empty cell merged
//!   into the one above do not, and have no label. Table cells count with
//!   the text around them, in reading order.
//! - **Stories** count apart: the body, its text boxes (together, in the
//!   order of their anchors), headers and footers (together, by section),
//!   their text boxes, footnotes (in reference order), and endnotes.
//!
//! A number format docdif does not know gives no label, and the document's
//! warnings count it (`Document::unlabelled`).

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::rc::Rc;

use super::model::{
    Block, Document, HeaderType, NoteKind, Numbering, NumberingProperties, Paragraph, Rule, Start, Style,
    all_paragraphs,
};
use super::reader::{ends_early, is_on};
use crate::xml::{Element, Event, Parser};
use crate::{Error, ErrorCode};

/// Word's list levels.
const LEVELS: usize = 9;
/// The most characters (UTF-16 units, a number being one) Word keeps of a
/// level's text.
const MAX_TEXT: usize = 31;
/// The most characters kept of a number format's name, which every level
/// naming it repeats: more than any docdif knows has.
const MAX_FORMAT: usize = 32;
/// The most label text a document's paragraphs hold together, far beyond a
/// real document: one level's text can make a label of a thousand letters.
const MAX_LABELS: usize = 64 << 20;
/// How many styles a style's chain of `w:basedOn` is followed through.
const MAX_BASES: usize = 64;

/// One piece of a level's text.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Text(String),
    /// `%1` to `%9`: the number of that level, 0-based here.
    Number(usize),
}

/// A `w:lvl`.
#[derive(Debug, Clone, Default)]
struct Level {
    start: Option<i64>,
    /// `w:numFmt`, decimal when absent; a custom one is its pattern.
    format: Option<String>,
    /// `w:lvlRestart`: 0 never restarts, n restarts after level n (1-based)
    /// or one above it.
    restart: Option<usize>,
    /// `w:isLgl`: every number in the text is decimal.
    legal: bool,
    /// The paragraph style linked to the level (`w:pStyle`).
    style: Option<String>,
    text: Vec<Piece>,
    /// Word shows nothing at this level.
    broken: bool,
}

impl Level {
    /// Whether a paragraph at level `above` (0-based, above this one)
    /// restarts this level's count.
    fn restarts_after(&self, above: usize) -> bool {
        self.restart.is_none_or(|n| above < n)
    }

    fn format(&self) -> &str {
        self.format.as_deref().unwrap_or("decimal")
    }
}

type Levels = [Option<Rc<Level>>; LEVELS];

/// The format of level `n` as numbers naming it are shown.
fn format_of(levels: &Levels, n: usize) -> &str {
    levels[n].as_ref().map_or("decimal", |l| l.format())
}

/// A `w:abstractNum`.
#[derive(Debug, Clone, Default)]
struct Abstract {
    levels: Levels,
    /// `w:multiLevelType` is `singleLevel`: every paragraph is at level 0.
    single: bool,
    /// `w15:restartNumberingAfterBreak`: counts start over in each section.
    restarts_in_sections: bool,
    /// `w:styleLink`: the list style this list defines.
    defines: Option<String>,
    /// `w:numStyleLink`: the list style whose levels these are.
    linked: Option<String>,
}

/// A `w:lvlOverride`.
#[derive(Debug, Clone, Default)]
struct Override {
    start: Option<i64>,
    level: Option<Rc<Level>>,
}

/// A `w:num`.
#[derive(Debug, Clone, Default)]
struct Num {
    abstract_id: String,
    overrides: BTreeMap<usize, Override>,
}

/// A list as a paragraph uses it: a `w:num` with what it stands for.
struct List {
    /// The abstract list that counts: the `w:num`'s own, even when a list
    /// style defines its levels.
    counter: usize,
    levels: Levels,
    /// Where each level starts by the abstract list alone.
    starts: [i64; LEVELS],
    /// Where each level starts in this `w:num`.
    own_starts: [i64; LEVELS],
    /// The levels with a `w:startOverride`.
    overridden: [bool; LEVELS],
    single: bool,
    restarts_in_sections: bool,
    /// Each level's format as a change shows it, once asked for.
    formats: [OnceCell<Rc<str>>; LEVELS],
    /// Each level's [`Numbering::rules`], once asked for.
    rules: [OnceCell<Rc<[Rule]>>; LEVELS],
}

/// The numbering part, read: its lists by `w:numId`.
#[derive(Default)]
pub(super) struct Definitions {
    lists: BTreeMap<i32, List>,
}

impl NumberingProperties {
    /// Reads a `w:numId` or `w:ilvl`.
    pub(super) fn read(&mut self, e: &Element) {
        match e.name.as_str() {
            "numId" => self.num = e.attr("val").and_then(|v| v.parse().ok()),
            "ilvl" => self.level = e.attr("val").and_then(|v| v.parse().ok()),
            _ => {}
        }
    }

    pub(super) fn is_empty(self) -> bool {
        self.num.is_none() && self.level.is_none()
    }

    /// These properties, with what they leave out taken from `base`.
    #[must_use]
    pub(super) fn or(self, base: Self) -> Self {
        Self { num: self.num.or(base.num), level: self.level.or(base.level) }
    }

    /// The numbering they give a paragraph, not labelled yet.
    pub(super) fn resolve(self) -> Option<Box<Numbering>> {
        // numId 0 removes numbering.
        let num = self.num.filter(|id| *id != 0)?;
        Some(Box::new(Numbering { num, level: self.level.unwrap_or(0), ..Numbering::default() }))
    }
}

impl Definitions {
    /// Reads a numbering part. Also returns how many lists and levels it
    /// holds, which may be at most `max`.
    pub fn read(text: &str, part: &str, max: usize) -> Result<(Self, usize), Error> {
        let mut p = Parser::new(text, part);
        let mut abstracts: Vec<Abstract> = Vec::new();
        // An id written twice means the later one. Abstract lists with one
        // w:nsid are one list to Word: the first.
        let mut by_id: HashMap<String, usize> = HashMap::new();
        let mut by_nsid: HashMap<String, usize> = HashMap::new();
        let mut nums: BTreeMap<i32, Num> = BTreeMap::new();
        let mut records = 0usize;
        loop {
            match p.next()? {
                Event::Start(e) if e.name == "abstractNum" => {
                    let (list, nsid, levels) = read_abstract(&mut p, &e)?;
                    records += 1 + levels;
                    let next = abstracts.len();
                    let index = nsid.map_or(next, |id| *by_nsid.entry(id).or_insert(next));
                    if index == next {
                        abstracts.push(list);
                    }
                    by_id.insert(e.attr("abstractNumId").unwrap_or_default().to_owned(), index);
                }
                Event::Start(e) if e.name == "num" => {
                    let num = read_num(&mut p)?;
                    // A list keeps every level, as it is in that list.
                    records += LEVELS + num.overrides.len();
                    if let Some(id) = e.attr("numId").and_then(|v| v.parse().ok()) {
                        nums.insert(id, num);
                    }
                }
                Event::Eof => break,
                _ => {}
            }
            if records > max {
                return Err(Error::new(
                    ErrorCode::InvalidArchive,
                    format!("{part} holds more than {max} lists and list levels"),
                ));
            }
        }
        // The abstract list defining each list style, the last if several do.
        let styled: HashMap<&str, &Abstract> =
            abstracts.iter().filter_map(|a| Some((a.defines.as_deref()?, a))).collect();
        let defining = |a: usize| match &abstracts[a].linked {
            Some(style) => styled.get(style.as_str()).copied().filter(|a| a.linked.is_none()),
            None => Some(&abstracts[a]),
        };
        let lists = nums
            .iter()
            .filter_map(|(id, num)| {
                let counter = *by_id.get(&num.abstract_id)?;
                Some((*id, List::new(counter, defining(counter)?, num)))
            })
            .collect();
        Ok((Self { lists }, records))
    }

    /// The numbering of each paragraph style, by id: its own, and what it
    /// inherits.
    ///
    /// Word lets one style number at each level of a list: the one the
    /// level names (`w:pStyle`), when that style numbers in the list, or
    /// else the first in the styles part. Another style set to that level,
    /// unless based on that one, numbers nothing, and neither do styles
    /// based on it; a paragraph naming the list itself is not held back.
    ///
    /// Every style ends on the document's `defaults`, which Word treats as
    /// the default paragraph style's own when it picks the one style.
    pub fn style_numbers(
        &self,
        styles: &[Style],
        defaults: NumberingProperties,
    ) -> HashMap<String, NumberingProperties> {
        // The first style of an id, as elsewhere.
        let index: HashMap<&str, usize> = styles.iter().enumerate().rev().map(|(k, s)| (s.id.as_str(), k)).collect();
        let chain = |k: usize| {
            let base = |k: &usize| styles[*k].based_on.as_deref().and_then(|b| index.get(b).copied());
            std::iter::successors(Some(k), base).take(MAX_BASES)
        };
        let inherited: Vec<NumberingProperties> = (0..styles.len())
            .map(|k| {
                chain(k).fold(NumberingProperties::default(), |found, b| found.or(styles[b].numbering)).or(defaults)
            })
            .collect();
        let own = |k: usize| !styles[k].numbering.is_empty();
        let list_of = |k: usize| inherited[k].num.and_then(|n| self.lists.get(&n));
        // The style that numbers at each level of each list.
        let mut owners: HashMap<(usize, usize), usize> = HashMap::new();
        for list in self.lists.values() {
            for (l, level) in list.levels.iter().enumerate() {
                let linked = level.as_ref().and_then(|v| v.style.as_deref()).and_then(|s| index.get(s).copied());
                if let Some(k) =
                    linked.filter(|&k| own(k) && list_of(k).is_some_and(|found| found.counter == list.counter))
                {
                    owners.entry((list.counter, l)).or_insert(k);
                }
            }
        }
        if let Some(list) = defaults.num.and_then(|n| self.lists.get(&n)) {
            let default = styles.iter().position(|s| s.default).unwrap_or(usize::MAX);
            owners.entry((list.counter, usize::from(defaults.level.unwrap_or(0)))).or_insert(default);
        }
        let mut held = vec![false; styles.len()];
        for k in (0..styles.len()).filter(|&k| own(k)) {
            let Some(list) = list_of(k) else { continue };
            let level = usize::from(inherited[k].level.unwrap_or(0));
            let owner = *owners.entry((list.counter, level)).or_insert(k);
            held[k] = !chain(k).any(|b| b == owner);
        }
        let mut out = HashMap::new();
        for (k, mut numbering) in inherited.iter().copied().enumerate().rev() {
            // The nearest style with numbering properties decides.
            if chain(k).find(|&b| own(b)).is_some_and(|b| held[b]) {
                numbering.num = None;
            }
            out.insert(styles[k].id.clone(), numbering);
        }
        out
    }

    /// Labels every numbered paragraph, in every story, and removes the
    /// numbering of those Word does not number. Returns what left a
    /// paragraph without its label, with how many it did.
    pub fn number(&self, doc: &mut Document) -> Result<Vec<(String, usize)>, Error> {
        let mut unknown = BTreeMap::new();
        let mut written = 0;
        let mut count = |mut stories: Vec<&mut Vec<Block>>| -> Result<(), Error> {
            let mut counter = Counter::new(&self.lists, &mut unknown, &mut written);
            for blocks in &mut stories {
                counter.blocks(blocks)?;
            }
            let mut counter = Counter::new(&self.lists, &mut unknown, &mut written);
            for blocks in stories {
                counter.text_boxes(blocks)?;
            }
            Ok(())
        };
        count(vec![&mut doc.body])?;
        // Each header and footer part once, where a section first shows
        // it, in Word's order within a section.
        let mut rank: HashMap<(bool, usize), usize> = HashMap::new();
        for s in &doc.sections {
            for (footer, slot) in [
                (false, HeaderType::Even),
                (false, HeaderType::Default),
                (true, HeaderType::Even),
                (true, HeaderType::Default),
                (false, HeaderType::First),
                (true, HeaderType::First),
            ] {
                if let Some(k) = if footer { s.footers.get(slot) } else { s.headers.get(slot) } {
                    let next = rank.len();
                    rank.entry((footer, k)).or_insert(next);
                }
            }
        }
        let mut stories: Vec<(Option<&usize>, &mut Vec<Block>)> = Vec::new();
        for (footer, list) in [(false, &mut doc.headers), (true, &mut doc.footers)] {
            stories.extend(list.iter_mut().enumerate().map(|(k, s)| (rank.get(&(footer, k)), &mut s.blocks)));
        }
        stories.sort_by_key(|(rank, _)| *rank);
        count(stories.into_iter().map(|(_, blocks)| blocks).collect())?;
        for (kind, notes) in [(NoteKind::Footnote, &mut doc.footnotes), (NoteKind::Endnote, &mut doc.endnotes)] {
            let references = all_paragraphs(&doc.body).into_iter().flat_map(|p| &p.notes).filter(|r| r.kind == kind);
            let mut first: HashMap<&str, usize> = HashMap::new();
            for (k, r) in references.enumerate() {
                first.entry(r.id.as_str()).or_insert(k);
            }
            let mut stories: Vec<(usize, &mut Vec<Block>)> = notes
                .iter_mut()
                .map(|n| (first.get(n.id.as_str()).copied().unwrap_or(usize::MAX), &mut n.blocks))
                .collect();
            stories.sort_by_key(|(at, _)| *at);
            count(stories.into_iter().map(|(_, blocks)| blocks).collect())?;
        }
        Ok(unknown.into_iter().collect())
    }
}

impl List {
    fn new(counter: usize, definition: &Abstract, num: &Num) -> Self {
        let mut levels = definition.levels.clone();
        let starts: [i64; LEVELS] =
            std::array::from_fn(|l| levels[l].as_ref().and_then(|level| level.start).unwrap_or(0));
        let (mut own_starts, mut overridden) = (starts, [false; LEVELS]);
        for (&l, o) in &num.overrides {
            overridden[l] = o.start.is_some();
            // A replaced level's own start wins over the w:startOverride
            // beside it.
            own_starts[l] = match &o.level {
                Some(level) => level.start.or(o.start).unwrap_or(0),
                None => o.start.unwrap_or(starts[l]),
            };
            if let Some(level) = &o.level {
                levels[l] = Some(Rc::clone(level));
            }
        }
        List {
            counter,
            levels,
            starts,
            own_starts,
            overridden,
            single: definition.single,
            restarts_in_sections: definition.restarts_in_sections,
            formats: std::array::from_fn(|_| OnceCell::new()),
            rules: std::array::from_fn(|_| OnceCell::new()),
        }
    }

    /// The label at `level` when each level's number is in `values`; for a
    /// number format docdif does not know, its name.
    fn label(&self, level: usize, values: &[i64; LEVELS]) -> Result<String, &str> {
        let Some(l) = self.levels[level].as_ref().filter(|l| !l.broken) else { return Ok(String::new()) };
        let mut out = String::new();
        for piece in &l.text {
            match piece {
                // A symbol font's bullet is a private-use character, which
                // no other font shows.
                Piece::Text(t) => out.extend(t.chars().map(|c| if is_private(c) { '\u{2022}' } else { c })),
                // A level Word shows nothing at adds nothing below it either.
                Piece::Number(n) if self.levels[*n].as_ref().is_some_and(|l| l.broken) => {}
                Piece::Number(n) => {
                    let format = format_of(&self.levels, *n);
                    // Legal numbering keeps zero padding and what is no
                    // number at all.
                    let decimal = l.legal && !matches!(format, "decimalZero" | "none" | "bullet");
                    out.push_str(&number(if decimal { "decimal" } else { format }, values[*n]).ok_or(format)?);
                }
            }
        }
        Ok(out)
    }

    /// How `level` and those above it count.
    fn rules(&self, level: usize) -> &Rc<[Rule]> {
        self.rules[level].get_or_init(|| {
            (0..=level)
                .map(|l| Rule {
                    start: self.own_starts[l],
                    // Nothing is above the first level.
                    restart: self.levels[l].as_ref().and_then(|v| v.restart).filter(|_| l > 0),
                })
                .collect()
        })
    }

    /// A level's format as a change shows it, and as two levels compare:
    /// its text, the format of each number in it, and whether it is legal.
    fn format(&self, level: usize) -> &Rc<str> {
        self.formats[level].get_or_init(|| {
            let Some(l) = &self.levels[level] else { return "no format".into() };
            let mut out = String::from("\"");
            let mut formats = Vec::new();
            for piece in &l.text {
                // Writing to a String cannot fail.
                let _ = match piece {
                    Piece::Text(t) => t.chars().try_for_each(|c| {
                        if is_private(c) { write!(out, "U+{:04X}", u32::from(c)) } else { write!(out, "{c}") }
                    }),
                    Piece::Number(n) => {
                        formats.push(format_of(&self.levels, *n));
                        write!(out, "%{}", n + 1)
                    }
                };
            }
            if formats.is_empty() {
                formats.push(l.format());
            }
            let _ = write!(out, "\" {}{}", formats.join(", "), if l.legal { ", legal" } else { "" });
            out.into()
        })
    }
}

const fn is_private(c: char) -> bool {
    matches!(c, '\u{E000}'..='\u{F8FF}')
}

/// A level's last number: the one the count goes on from, and the one shown
/// in the labels of the levels below.
#[derive(Clone, Copy)]
struct Count {
    last: i64,
    shown: i64,
}

/// One abstract list's counts in a story.
struct Counts {
    /// The last number at each level, none since it was cleared.
    values: [Option<Count>; LEVELS],
    /// Where each cleared level starts.
    starts: [i64; LEVELS],
    /// The section, counted from 0, the counts are from.
    section: usize,
    /// The run of the list they are in ([`Numbering::run`]).
    run: usize,
}

/// Counts the paragraphs of one kind of story, in order.
struct Counter<'d> {
    lists: &'d BTreeMap<i32, List>,
    unknown: &'d mut BTreeMap<String, usize>,
    /// Bytes of labels given so far in the document.
    written: &'d mut usize,
    counts: HashMap<usize, Counts>,
    /// The lists whose `w:startOverride`s have restarted their count, and
    /// the run that began.
    restarted: HashMap<i32, usize>,
    section: usize,
    /// The runs of lists begun so far.
    runs: usize,
}

impl<'d> Counter<'d> {
    fn new(lists: &'d BTreeMap<i32, List>, unknown: &'d mut BTreeMap<String, usize>, written: &'d mut usize) -> Self {
        Counter { lists, unknown, written, counts: HashMap::new(), restarted: HashMap::new(), section: 0, runs: 0 }
    }

    /// The paragraphs of `blocks`, table cells included, not those in text
    /// boxes.
    fn blocks(&mut self, blocks: &mut [Block]) -> Result<(), Error> {
        for block in blocks {
            match block {
                Block::Paragraph(p) => {
                    self.paragraph(p)?;
                    self.section += usize::from(p.ends_section);
                }
                Block::Table(t) => {
                    for cell in t.rows.iter_mut().flat_map(|r| &mut r.cells) {
                        if cell.merged_up && all_paragraphs(&cell.blocks).iter().all(|p| p.is_blank()) {
                            unnumber(&mut cell.blocks);
                        } else {
                            self.blocks(&mut cell.blocks)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The paragraphs of the text boxes in `blocks`.
    fn text_boxes(&mut self, blocks: &mut [Block]) -> Result<(), Error> {
        for block in blocks {
            match block {
                Block::Paragraph(p) => {
                    for t in &mut p.text_boxes {
                        self.blocks(&mut t.blocks)?;
                        self.text_boxes(&mut t.blocks)?;
                    }
                }
                Block::Table(t) => {
                    for cell in t.rows.iter_mut().flat_map(|r| &mut r.cells) {
                        self.text_boxes(&mut cell.blocks)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn paragraph(&mut self, p: &mut Paragraph) -> Result<(), Error> {
        if p.ends_section && p.is_blank() {
            p.numbering = None;
        }
        let Some(n) = &mut p.numbering else { return Ok(()) };
        let lists = self.lists;
        let Some(list) = lists.get(&n.num) else {
            n.format = "undefined list".into();
            self.count_unknown("undefined list");
            return Ok(());
        };
        if list.single {
            n.level = 0;
        }
        let level = usize::from(n.level);
        if level >= LEVELS {
            p.numbering = None;
            return Ok(());
        }
        let values = self.advance(n, list, level);
        n.format = Rc::clone(list.format(level));
        n.rules = Rc::clone(list.rules(level));
        match list.label(level, &values) {
            Ok(label) => n.label = label,
            Err(format) => self.count_unknown(&format!("number format {format}")),
        }
        *self.written += n.label.len();
        if *self.written > MAX_LABELS {
            return Err(Error::new(ErrorCode::InvalidArchive, "the document's list labels are too long to show"));
        }
        Ok(())
    }

    /// Counts a paragraph, `n`, of `list` at `level`: sets where its count
    /// started, if it did not go on, and the run of the list it is in.
    /// Returns the number to show for each level up to it.
    fn advance(&mut self, n: &mut Numbering, list: &List, level: usize) -> [i64; LEVELS] {
        let section = self.section;
        if list.restarts_in_sections && self.counts.get(&list.counter).is_some_and(|c| c.section != section) {
            self.counts.remove(&list.counter);
        }
        let fresh = !self.counts.contains_key(&list.counter);
        let counts = self.counts.entry(list.counter).or_insert_with(|| Counts {
            values: [None; LEVELS],
            starts: list.starts,
            section,
            run: 0,
        });
        let restarted = list.overridden[level] && !self.restarted.contains_key(&n.num);
        if fresh || restarted {
            self.runs += 1;
            counts.run = self.runs;
        }
        if restarted {
            self.restarted.insert(n.num, self.runs);
        }
        let start = if restarted {
            Some(list.own_starts[level])
        } else if counts.values[level].is_none() {
            Some(counts.starts[level])
        } else {
            None
        };
        n.start = start.map(|at| Start { at, list: fresh || restarted });
        n.run = counts.run;
        n.counter = list.counter;
        n.restarted = self.restarted.get(&n.num).copied().filter(|_| list.overridden[level]);
        let value = start.unwrap_or_else(|| counts.values[level].map_or(0, |c| c.last).saturating_add(1));
        let mut shown = [0; LEVELS];
        for (above, shown) in shown.iter_mut().enumerate().take(level) {
            // A level skipped over counts as started. Where the whole list
            // starts, Word shows the abstract list's start but goes on from
            // this w:num's.
            let starts = counts.starts[above];
            let last = if fresh { list.own_starts[above] } else { starts };
            *shown = counts.values[above].get_or_insert(Count { last, shown: starts }).shown;
        }
        shown[level] = value;
        counts.values[level] = Some(Count { last: value, shown: value });
        for below in level + 1..LEVELS {
            if list.levels[below].as_ref().is_none_or(|l| l.restarts_after(level)) {
                counts.values[below] = None;
                counts.starts[below] = list.own_starts[below];
            }
        }
        shown
    }

    /// Counts a paragraph left without its label. What is missing is named
    /// in the file's own words, so the names are kept few.
    fn count_unknown(&mut self, what: &str) {
        let known = self.unknown.len() < 10 || self.unknown.contains_key(what);
        *self.unknown.entry(if known { what } else { "other number formats" }.to_owned()).or_default() += 1;
    }
}

/// Removes the numbering of every paragraph in `blocks`, not those in text
/// boxes.
fn unnumber(blocks: &mut [Block]) {
    for block in blocks {
        match block {
            Block::Paragraph(p) => p.numbering = None,
            Block::Table(t) => {
                for cell in t.rows.iter_mut().flat_map(|r| &mut r.cells) {
                    unnumber(&mut cell.blocks);
                }
            }
        }
    }
}

/// A `w:abstractNum` (just started), its `w:nsid`, and how many levels it
/// holds.
fn read_abstract(p: &mut Parser<'_>, e: &Element) -> Result<(Abstract, Option<String>, usize), Error> {
    let mut out = Abstract {
        restarts_in_sections: matches!(e.attr("restartNumberingAfterBreak"), Some("1" | "true" | "on")),
        ..Abstract::default()
    };
    let (mut nsid, mut levels) = (None, 0);
    loop {
        match p.next()? {
            Event::Start(c) if c.name == "lvl" => {
                levels += 1;
                if let Some((at, level)) = read_level(p, &c)? {
                    out.levels[at] = Some(Rc::new(level));
                }
            }
            Event::Start(c) => {
                let value = c.attr("val").map(str::to_owned);
                match c.name.as_str() {
                    "nsid" => nsid = value,
                    "multiLevelType" => out.single = value.as_deref() == Some("singleLevel"),
                    "styleLink" => out.defines = value,
                    "numStyleLink" => out.linked = value,
                    _ => {}
                }
                p.skip_element()?;
            }
            Event::End(_) => return Ok((out, nsid, levels)),
            Event::Text(_) => {}
            Event::Eof => return Err(ends_early()),
        }
    }
}

/// A `w:num`, just started.
fn read_num(p: &mut Parser<'_>) -> Result<Num, Error> {
    let mut out = Num::default();
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "lvlOverride" => {
                let found = read_override(p)?;
                if let Some(at) = level_index(&e) {
                    out.overrides.insert(at, found);
                }
            }
            Event::Start(e) => {
                if e.name == "abstractNumId" {
                    e.attr("val").unwrap_or_default().clone_into(&mut out.abstract_id);
                }
                p.skip_element()?;
            }
            Event::End(_) => return Ok(out),
            Event::Text(_) => {}
            Event::Eof => return Err(ends_early()),
        }
    }
}

/// A `w:lvlOverride`, just started.
fn read_override(p: &mut Parser<'_>) -> Result<Override, Error> {
    let mut out = Override::default();
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "lvl" => {
                out.level = read_level(p, &e)?.map(|(_, level)| Rc::new(level));
            }
            Event::Start(e) => {
                if e.name == "startOverride" {
                    out.start = start_value(&e);
                }
                p.skip_element()?;
            }
            Event::End(_) => return Ok(out),
            Event::Text(_) => {}
            Event::Eof => return Err(ends_early()),
        }
    }
}

/// The `w:ilvl` of a level or override, 0 to 8.
fn level_index(e: &Element) -> Option<usize> {
    e.attr("ilvl").and_then(|v| v.parse().ok()).filter(|l| *l < LEVELS)
}

fn start_value(e: &Element) -> Option<i64> {
    e.attr("val").and_then(|v| v.parse::<i32>().ok()).map(i64::from)
}

/// A `w:lvl` (just started) and its index; `None` for one outside Word's
/// nine.
fn read_level(p: &mut Parser<'_>, e: &Element) -> Result<Option<(usize, Level)>, Error> {
    let mut out = Level::default();
    let mut depth = 1usize;
    while depth > 0 {
        match p.next()? {
            Event::Start(c) => {
                depth += 1;
                match c.name.as_str() {
                    "start" => out.start = start_value(&c),
                    // A custom pattern comes in a markup-compatibility
                    // choice, with a fallback: the first one read stands.
                    "numFmt" if out.format.is_none() => {
                        let name = c.attr("val").unwrap_or("decimal");
                        let pattern = c.attr("format").filter(|_| name == "custom");
                        out.format = Some(pattern.unwrap_or(name).chars().take(MAX_FORMAT).collect());
                    }
                    "lvlRestart" => out.restart = c.attr("val").and_then(|v| v.parse().ok()),
                    "isLgl" => out.legal = is_on(&c),
                    "pStyle" => out.style = c.attr("val").map(str::to_owned),
                    "lvlText" => (out.text, out.broken) = level_text(c.attr("val").unwrap_or_default()),
                    "pPr" | "rPr" => {
                        p.skip_element()?;
                        depth -= 1;
                    }
                    _ => {}
                }
            }
            Event::End(_) => depth -= 1,
            Event::Text(_) => {}
            Event::Eof => return Err(ends_early()),
        }
    }
    let Some(at) = level_index(e) else { return Ok(None) };
    // Word shows nothing at a level whose text names one below it, or whose
    // w:lvlRestart names the level above it (the default, which Word leaves
    // out), itself, or one below.
    out.broken |= out.text.iter().any(|piece| matches!(piece, Piece::Number(n) if *n > at));
    out.broken |= at > 0 && out.restart.is_some_and(|n| n >= at);
    Ok(Some((at, out)))
}

/// A level's text in pieces, cut where Word cuts it, and whether it names
/// level 0, which Word shows nothing for. A `%` before anything but a
/// digit is text.
fn level_text(text: &str) -> (Vec<Piece>, bool) {
    let (mut out, mut broken) = (Vec::new(), false);
    let mut plain = String::new();
    let mut left = MAX_TEXT;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let digit = if c == '%' { chars.peek().and_then(|d| d.to_digit(10)) } else { None };
        let width = if digit.is_some() { 1 } else { c.len_utf16() };
        if width > left {
            break;
        }
        left -= width;
        let Some(digit) = digit else {
            plain.push(c);
            continue;
        };
        chars.next();
        let Some(level) = (digit as usize).checked_sub(1) else {
            broken = true;
            continue;
        };
        if !plain.is_empty() {
            out.push(Piece::Text(std::mem::take(&mut plain)));
        }
        out.push(Piece::Number(level));
    }
    if !plain.is_empty() {
        out.push(Piece::Text(plain));
    }
    (out, broken)
}

// ---------------------------------------------------------------------------
// Number formats

/// `n` in a `w:numFmt` as Word writes it; `None` for a format docdif does
/// not know. Word shows nothing for a number a format cannot show, and a
/// space for 0 in letters and Roman numerals.
fn number(format: &str, n: i64) -> Option<String> {
    Some(match format {
        "decimal" | "decimalHalfWidth" if n < 0 => n.to_string(),
        "decimal" | "decimalHalfWidth" => plain(n, |n| n.to_string()),
        "none" | "bullet" => String::new(),
        "decimalZero" => plain(n, |n| format!("{n:02}")),
        // The custom patterns Word offers, for more zeros.
        "001, 002, 003, ..." => plain(n, |n| format!("{n:03}")),
        "0001, 0002, 0003, ..." => plain(n, |n| format!("{n:04}")),
        "00001, 00002, 00003, ..." => plain(n, |n| format!("{n:05}")),
        "decimalFullWidth" | "decimalFullWidth2" => digits(n, "０１２３４５６７８９"),
        "hex" if n > 0xFFFF => String::new(),
        "hex" => plain(n, |n| format!("{n:X}")),
        "numberInDash" => plain(n, |n| format!("- {n} -")),
        "upperLetter" => letters(n),
        "lowerLetter" => letters(n).to_lowercase(),
        "upperRoman" => roman(n),
        "lowerRoman" => roman(n).to_lowercase(),
        "ordinal" => ordinal(n),
        // Word 16 on a Korean Windows circles up to 15, as KS X 1001 does.
        "decimalEnclosedCircle" => listed(n, "①②③④⑤⑥⑦⑧⑨⑩⑪⑫⑬⑭⑮"),
        "decimalEnclosedCircleChinese" => listed(n, "①②③④⑤⑥⑦⑧⑨⑩"),
        "decimalEnclosedFullstop" => listed(n, "⒈⒉⒊⒋⒌⒍⒎⒏⒐⒑⒒⒓⒔⒕⒖⒗⒘⒙⒚⒛"),
        "decimalEnclosedParen" => listed(n, "⑴⑵⑶⑷⑸⑹⑺⑻⑼⑽⑾⑿⒀⒁⒂⒃⒄⒅⒆⒇"),
        "ideographEnclosedCircle" => listed(n, "㈠㈡㈢㈣㈤㈥㈦㈧㈨㈩"),
        "ideographTraditional" => listed(n, "甲乙丙丁戊己庚辛壬癸"),
        "ideographZodiac" => listed(n, "子丑寅卯辰巳午未申酉戍亥"),
        "ganada" => cycled(n, "가나다라마바사아자차카타파하"),
        "chosung" => cycled(n, "ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ"),
        "koreanDigital" => digits(n, "영일이삼사오육칠팔구"),
        // Word writes a compatibility character for 0 alone.
        "koreanDigital2" if n == 0 => "\u{f9b2}".to_owned(),
        "koreanDigital2" if n >= 1_000_000 => String::new(),
        "koreanDigital2" => digits(n, "零一二三四五六七八九"),
        "koreanCounting" => counted(n, &KOREAN),
        "koreanLegal" => korean_legal(n),
        "japaneseDigitalTenThousand" if n >= 10_000 => String::new(),
        "ideographDigital" | "japaneseDigitalTenThousand" => digits(n, "〇一二三四五六七八九"),
        "chineseCounting" | "taiwaneseCounting" if n < 100 => counted(n, &CHINESE),
        "taiwaneseDigital" | "chineseCounting" | "taiwaneseCounting" => digits(n, "○一二三四五六七八九"),
        "chineseCountingThousand" => counted(n, &Counted { digits: "〇一二三四五六七八九", ..CHINESE }),
        "taiwaneseCountingThousand" => counted(n, &Counted { digits: "零一二三四五六七八九", myriad: '萬', ..CHINESE }),
        "ideographLegalTraditional" => counted(n, &LEGAL),
        "chineseLegalSimplified" => counted(n, &Counted { digits: "零壹贰叁肆伍陆柒捌玖", ..LEGAL }),
        "japaneseCounting" => counted(n, &JAPANESE),
        "japaneseLegal" => {
            let units = ['拾', '百', '阡'];
            counted(n, &Counted { digits: "〇壱弐参四伍六七八九", units, zeros: false, limit: i64::MAX, ..LEGAL })
        }
        _ => return None,
    })
}

/// `f` of a number Word can count to; nothing for one below 0 or beyond.
fn plain(n: i64, f: impl Fn(usize) -> String) -> String {
    i32::try_from(n).ok().and_then(|n| usize::try_from(n).ok()).map(f).unwrap_or_default()
}

/// The `n`th character of `table`; decimal outside it.
fn listed(n: i64, table: &str) -> String {
    plain(n, |n| {
        let found = n.checked_sub(1).and_then(|k| table.chars().nth(k));
        found.map_or_else(|| n.to_string(), String::from)
    })
}

/// The `n`th character of `table`, and round again after the last.
fn cycled(n: i64, table: &str) -> String {
    plain(n, |n| match n.checked_sub(1) {
        Some(k) => table.chars().nth(k % table.chars().count()).map(String::from).unwrap_or_default(),
        None => "0".to_owned(),
    })
}

/// `n` digit by digit in `table`, the ten digits from 0.
fn digits(n: i64, table: &str) -> String {
    plain(n, |n| n.to_string().bytes().filter_map(|d| table.chars().nth(usize::from(d - b'0'))).collect())
}

/// A to Z, then AA to ZZ, up to thirty letters, and round again.
fn letters(n: i64) -> String {
    plain(n, |n| {
        let Some(k) = n.checked_sub(1).map(|k| k % 780) else { return " ".to_owned() };
        ('A'..='Z').nth(k % 26).into_iter().flat_map(|c| std::iter::repeat_n(c, k / 26 + 1)).collect()
    })
}

/// Roman numerals to 32767, and round again.
fn roman(n: i64) -> String {
    const PARTS: [(usize, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    plain(n, |n| {
        if n == 0 {
            return " ".to_owned();
        }
        let mut left = (n - 1) % 32767 + 1;
        let mut out = String::new();
        for (value, text) in PARTS {
            while left >= value {
                out.push_str(text);
                left -= value;
            }
        }
        out
    })
}

/// English ordinals. Word follows the language of the text (2e in French),
/// which docdif does not read.
fn ordinal(n: i64) -> String {
    plain(n, |n| {
        let suffix = match (n % 10, n % 100) {
            (_, 11..=13) => "th",
            (1, _) => "st",
            (2, _) => "nd",
            (3, _) => "rd",
            _ => "th",
        };
        format!("{n}{suffix}")
    })
}

/// A system with names for tens, hundreds, thousands, and ten thousands.
struct Counted {
    /// The ten digits from 0.
    digits: &'static str,
    /// Ten, hundred, thousand.
    units: [char; 3],
    myriad: char,
    ones: Ones,
    /// Places passed over are said as a zero (一百〇一).
    zeros: bool,
    /// Word shows nothing from this number up.
    limit: i64,
}

/// Which units are said with "one" before them, as Word 16 has it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ones {
    /// All: 壹拾, 壹佰.
    All,
    /// All but a ten the number begins with: 十, 一百一十, 一十万.
    Chinese,
    /// Only ten thousand, and a thousand after it: 十, 百, 千, 一万一千.
    Japanese,
    /// Only a thousand after ten thousand (만일천), and a ten after a
    /// hundred counting ten thousands (백일십만). A one that ends the ten
    /// thousands goes unsaid, also where Korean needs it: Word writes
    /// 110000 as 십만, the same as 100000. Seemingly its mistake, followed
    /// here because the label is what the reader sees.
    Korean,
}

const KOREAN: Counted = Counted {
    digits: "영일이삼사오육칠팔구",
    units: ['십', '백', '천'],
    myriad: '만',
    ones: Ones::Korean,
    zeros: false,
    limit: 1_000_000,
};
const JAPANESE: Counted = Counted {
    digits: "〇一二三四五六七八九",
    units: ['十', '百', '千'],
    myriad: '万',
    ones: Ones::Japanese,
    zeros: false,
    limit: 1_000_000,
};
const CHINESE: Counted = Counted {
    digits: "○一二三四五六七八九",
    units: ['十', '百', '千'],
    myriad: '万',
    ones: Ones::Chinese,
    zeros: true,
    limit: 1_000_000,
};
const LEGAL: Counted = Counted {
    digits: "零壹貳參肆伍陸柒捌玖",
    units: ['拾', '佰', '仟'],
    myriad: '萬',
    ones: Ones::All,
    zeros: true,
    limit: 1_000_000,
};

/// `n` in `system`.
fn counted(n: i64, system: &Counted) -> String {
    let digit = |d: usize| system.digits.chars().nth(d).unwrap_or_default();
    let limit = system.limit.min(i64::from(i32::MAX) + 1);
    let Some(n) = usize::try_from(n).ok().filter(|_| n < limit) else { return String::new() };
    if n == 0 {
        return digit(0).to_string();
    }
    let mut out = String::new();
    let mut gap = false;
    for (scale, big) in [(100_000_000, Some('億')), (10_000, Some(system.myriad)), (1, None)] {
        let group = n / scale % 10_000;
        if group == 0 {
            continue;
        }
        for (value, unit) in [(1000, Some(2)), (100, Some(1)), (10, Some(0)), (1, None)] {
            let d = group / value % 10;
            if d == 0 {
                gap = true;
                continue;
            }
            if gap && system.zeros && !out.is_empty() {
                out.push(digit(0));
            }
            gap = false;
            let one_is_said = match (system.ones, unit) {
                (Ones::All, _) | (Ones::Chinese, Some(1 | 2)) | (Ones::Chinese | Ones::Japanese, None) => true,
                (Ones::Chinese, Some(_)) => big.is_some() || !out.is_empty(),
                (Ones::Japanese | Ones::Korean, Some(2)) => !out.is_empty(),
                (Ones::Korean, Some(0)) => big.is_some() && group >= 100,
                (Ones::Korean, None) => big.is_none(),
                (Ones::Japanese | Ones::Korean, Some(_)) => false,
            };
            if d > 1 || one_is_said {
                out.push(digit(d));
            }
            out.extend(unit.map(|u: usize| system.units[u]));
        }
        out.extend(big);
    }
    out
}

/// 하나, 둘, up to 아흔아홉, and Sino-Korean from 100.
fn korean_legal(n: i64) -> String {
    const TENS: [&str; 10] = ["", "열", "스물", "서른", "마흔", "쉰", "예순", "일흔", "여든", "아흔"];
    const ONES: [&str; 10] = ["", "하나", "둘", "셋", "넷", "다섯", "여섯", "일곱", "여덟", "아홉"];
    match usize::try_from(n) {
        Ok(0) => "0".to_owned(),
        Ok(n @ 1..100) => [TENS[n / 10], ONES[n % 10]].concat(),
        _ => counted(n, &Counted { limit: 10_000_000, ..KOREAN }),
    }
}

#[cfg(test)]
mod tests {
    use super::{Piece, level_text, number};

    #[test]
    fn numbers_are_written_as_word_writes_them() {
        // ListFormat.ListString of Word 16 at these numbers.
        let values = [0, 1, 2, 3, 10, 11, 15, 16, 20, 21, 27, 99, 101, 110, 1010, 12_345];
        let formats = [
            (
                "decimal",
                ["0", "1", "2", "3", "10", "11", "15", "16", "20", "21", "27", "99", "101", "110", "1010", "12345"],
            ),
            (
                "upperRoman",
                [
                    " ",
                    "I",
                    "II",
                    "III",
                    "X",
                    "XI",
                    "XV",
                    "XVI",
                    "XX",
                    "XXI",
                    "XXVII",
                    "XCIX",
                    "CI",
                    "CX",
                    "MX",
                    "MMMMMMMMMMMMCCCXLV",
                ],
            ),
            (
                "lowerRoman",
                [
                    " ",
                    "i",
                    "ii",
                    "iii",
                    "x",
                    "xi",
                    "xv",
                    "xvi",
                    "xx",
                    "xxi",
                    "xxvii",
                    "xcix",
                    "ci",
                    "cx",
                    "mx",
                    "mmmmmmmmmmmmcccxlv",
                ],
            ),
            (
                "upperLetter",
                [
                    " ",
                    "A",
                    "B",
                    "C",
                    "J",
                    "K",
                    "O",
                    "P",
                    "T",
                    "U",
                    "AA",
                    "UUUU",
                    "WWWW",
                    "FFFFF",
                    "VVVVVVVVV",
                    "UUUUUUUUUUUUUUUUUUUUUUUUU",
                ],
            ),
            (
                "lowerLetter",
                [
                    " ",
                    "a",
                    "b",
                    "c",
                    "j",
                    "k",
                    "o",
                    "p",
                    "t",
                    "u",
                    "aa",
                    "uuuu",
                    "wwww",
                    "fffff",
                    "vvvvvvvvv",
                    "uuuuuuuuuuuuuuuuuuuuuuuuu",
                ],
            ),
            (
                "ordinal",
                [
                    "0th", "1st", "2nd", "3rd", "10th", "11th", "15th", "16th", "20th", "21st", "27th", "99th",
                    "101st", "110th", "1010th", "12345th",
                ],
            ),
            ("hex", ["0", "1", "2", "3", "A", "B", "F", "10", "14", "15", "1B", "63", "65", "6E", "3F2", "3039"]),
            (
                "ideographDigital",
                [
                    "〇",
                    "一",
                    "二",
                    "三",
                    "一〇",
                    "一一",
                    "一五",
                    "一六",
                    "二〇",
                    "二一",
                    "二七",
                    "九九",
                    "一〇一",
                    "一一〇",
                    "一〇一〇",
                    "一二三四五",
                ],
            ),
            (
                "japaneseCounting",
                [
                    "〇",
                    "一",
                    "二",
                    "三",
                    "十",
                    "十一",
                    "十五",
                    "十六",
                    "二十",
                    "二十一",
                    "二十七",
                    "九十九",
                    "百一",
                    "百十",
                    "千十",
                    "一万二千三百四十五",
                ],
            ),
            (
                "decimalFullWidth",
                [
                    "０",
                    "１",
                    "２",
                    "３",
                    "１０",
                    "１１",
                    "１５",
                    "１６",
                    "２０",
                    "２１",
                    "２７",
                    "９９",
                    "１０１",
                    "１１０",
                    "１０１０",
                    "１２３４５",
                ],
            ),
            (
                "decimalHalfWidth",
                ["0", "1", "2", "3", "10", "11", "15", "16", "20", "21", "27", "99", "101", "110", "1010", "12345"],
            ),
            (
                "japaneseLegal",
                [
                    "〇",
                    "壱",
                    "弐",
                    "参",
                    "壱拾",
                    "壱拾壱",
                    "壱拾伍",
                    "壱拾六",
                    "弐拾",
                    "弐拾壱",
                    "弐拾七",
                    "九拾九",
                    "壱百壱",
                    "壱百壱拾",
                    "壱阡壱拾",
                    "壱萬弐阡参百四拾伍",
                ],
            ),
            (
                "japaneseDigitalTenThousand",
                [
                    "〇",
                    "一",
                    "二",
                    "三",
                    "一〇",
                    "一一",
                    "一五",
                    "一六",
                    "二〇",
                    "二一",
                    "二七",
                    "九九",
                    "一〇一",
                    "一一〇",
                    "一〇一〇",
                    "",
                ],
            ),
            (
                "decimalEnclosedCircle",
                ["0", "①", "②", "③", "⑩", "⑪", "⑮", "16", "20", "21", "27", "99", "101", "110", "1010", "12345"],
            ),
            (
                "decimalFullWidth2",
                [
                    "０",
                    "１",
                    "２",
                    "３",
                    "１０",
                    "１１",
                    "１５",
                    "１６",
                    "２０",
                    "２１",
                    "２７",
                    "９９",
                    "１０１",
                    "１１０",
                    "１０１０",
                    "１２３４５",
                ],
            ),
            (
                "decimalZero",
                ["00", "01", "02", "03", "10", "11", "15", "16", "20", "21", "27", "99", "101", "110", "1010", "12345"],
            ),
            ("bullet", ["", "", "", "", "", "", "", "", "", "", "", "", "", "", "", ""]),
            ("ganada", ["0", "가", "나", "다", "차", "카", "가", "나", "바", "사", "파", "가", "다", "타", "나", "카"]),
            (
                "chosung",
                ["0", "ㄱ", "ㄴ", "ㄷ", "ㅊ", "ㅋ", "ㄱ", "ㄴ", "ㅂ", "ㅅ", "ㅍ", "ㄱ", "ㄷ", "ㅌ", "ㄴ", "ㅋ"],
            ),
            (
                "decimalEnclosedFullstop",
                ["0", "⒈", "⒉", "⒊", "⒑", "⒒", "⒖", "⒗", "⒛", "21", "27", "99", "101", "110", "1010", "12345"],
            ),
            (
                "decimalEnclosedParen",
                ["0", "⑴", "⑵", "⑶", "⑽", "⑾", "⒂", "⒃", "⒇", "21", "27", "99", "101", "110", "1010", "12345"],
            ),
            (
                "decimalEnclosedCircleChinese",
                ["0", "①", "②", "③", "⑩", "11", "15", "16", "20", "21", "27", "99", "101", "110", "1010", "12345"],
            ),
            (
                "ideographEnclosedCircle",
                ["0", "㈠", "㈡", "㈢", "㈩", "11", "15", "16", "20", "21", "27", "99", "101", "110", "1010", "12345"],
            ),
            (
                "ideographTraditional",
                ["0", "甲", "乙", "丙", "癸", "11", "15", "16", "20", "21", "27", "99", "101", "110", "1010", "12345"],
            ),
            (
                "ideographZodiac",
                ["0", "子", "丑", "寅", "酉", "戍", "15", "16", "20", "21", "27", "99", "101", "110", "1010", "12345"],
            ),
            (
                "taiwaneseCounting",
                [
                    "○",
                    "一",
                    "二",
                    "三",
                    "十",
                    "十一",
                    "十五",
                    "十六",
                    "二十",
                    "二十一",
                    "二十七",
                    "九十九",
                    "一○一",
                    "一一○",
                    "一○一○",
                    "一二三四五",
                ],
            ),
            (
                "ideographLegalTraditional",
                [
                    "零",
                    "壹",
                    "貳",
                    "參",
                    "壹拾",
                    "壹拾壹",
                    "壹拾伍",
                    "壹拾陸",
                    "貳拾",
                    "貳拾壹",
                    "貳拾柒",
                    "玖拾玖",
                    "壹佰零壹",
                    "壹佰壹拾",
                    "壹仟零壹拾",
                    "壹萬貳仟參佰肆拾伍",
                ],
            ),
            (
                "taiwaneseCountingThousand",
                [
                    "零",
                    "一",
                    "二",
                    "三",
                    "十",
                    "十一",
                    "十五",
                    "十六",
                    "二十",
                    "二十一",
                    "二十七",
                    "九十九",
                    "一百零一",
                    "一百一十",
                    "一千零一十",
                    "一萬二千三百四十五",
                ],
            ),
            (
                "taiwaneseDigital",
                [
                    "○",
                    "一",
                    "二",
                    "三",
                    "一○",
                    "一一",
                    "一五",
                    "一六",
                    "二○",
                    "二一",
                    "二七",
                    "九九",
                    "一○一",
                    "一一○",
                    "一○一○",
                    "一二三四五",
                ],
            ),
            (
                "chineseCounting",
                [
                    "○",
                    "一",
                    "二",
                    "三",
                    "十",
                    "十一",
                    "十五",
                    "十六",
                    "二十",
                    "二十一",
                    "二十七",
                    "九十九",
                    "一○一",
                    "一一○",
                    "一○一○",
                    "一二三四五",
                ],
            ),
            (
                "chineseLegalSimplified",
                [
                    "零",
                    "壹",
                    "贰",
                    "叁",
                    "壹拾",
                    "壹拾壹",
                    "壹拾伍",
                    "壹拾陆",
                    "贰拾",
                    "贰拾壹",
                    "贰拾柒",
                    "玖拾玖",
                    "壹佰零壹",
                    "壹佰壹拾",
                    "壹仟零壹拾",
                    "壹萬贰仟叁佰肆拾伍",
                ],
            ),
            (
                "chineseCountingThousand",
                [
                    "〇",
                    "一",
                    "二",
                    "三",
                    "十",
                    "十一",
                    "十五",
                    "十六",
                    "二十",
                    "二十一",
                    "二十七",
                    "九十九",
                    "一百〇一",
                    "一百一十",
                    "一千〇一十",
                    "一万二千三百四十五",
                ],
            ),
            (
                "koreanDigital",
                [
                    "영",
                    "일",
                    "이",
                    "삼",
                    "일영",
                    "일일",
                    "일오",
                    "일육",
                    "이영",
                    "이일",
                    "이칠",
                    "구구",
                    "일영일",
                    "일일영",
                    "일영일영",
                    "일이삼사오",
                ],
            ),
            (
                "koreanCounting",
                [
                    "영",
                    "일",
                    "이",
                    "삼",
                    "십",
                    "십일",
                    "십오",
                    "십육",
                    "이십",
                    "이십일",
                    "이십칠",
                    "구십구",
                    "백일",
                    "백십",
                    "천십",
                    "만이천삼백사십오",
                ],
            ),
            (
                "koreanLegal",
                [
                    "0",
                    "하나",
                    "둘",
                    "셋",
                    "열",
                    "열하나",
                    "열다섯",
                    "열여섯",
                    "스물",
                    "스물하나",
                    "스물일곱",
                    "아흔아홉",
                    "백일",
                    "백십",
                    "천십",
                    "만이천삼백사십오",
                ],
            ),
            (
                "koreanDigital2",
                [
                    "\u{f9b2}",
                    "一",
                    "二",
                    "三",
                    "一零",
                    "一一",
                    "一五",
                    "一六",
                    "二零",
                    "二一",
                    "二七",
                    "九九",
                    "一零一",
                    "一一零",
                    "一零一零",
                    "一二三四五",
                ],
            ),
            ("none", ["", "", "", "", "", "", "", "", "", "", "", "", "", "", "", ""]),
            (
                "numberInDash",
                [
                    "- 0 -",
                    "- 1 -",
                    "- 2 -",
                    "- 3 -",
                    "- 10 -",
                    "- 11 -",
                    "- 15 -",
                    "- 16 -",
                    "- 20 -",
                    "- 21 -",
                    "- 27 -",
                    "- 99 -",
                    "- 101 -",
                    "- 110 -",
                    "- 1010 -",
                    "- 12345 -",
                ],
            ),
        ];
        for (format, expected) in formats {
            for (n, expected) in values.iter().zip(expected) {
                assert_eq!(number(format, *n).as_deref(), Some(expected), "{format} {n}");
            }
        }
    }

    #[test]
    fn numbers_beyond_a_format_wrap_or_show_nothing_as_in_word() {
        for (format, n, expected) in [
            ("decimal", -5, "-5"),
            ("decimal", i64::from(i32::MAX), "2147483647"),
            ("decimal", i64::from(i32::MAX) + 1, ""),
            ("upperRoman", -5, ""),
            ("lowerLetter", 780, "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"),
            ("lowerLetter", 781, "a"),
            ("upperRoman", 32768, "I"),
            ("upperRoman", i64::MAX, ""),
            ("koreanCounting", 1_234_567, ""),
            // Word's own, though 십일만 is meant.
            ("koreanCounting", 110_000, "십만"),
            ("koreanCounting", 11_000, "만일천"),
            ("koreanCounting", 211_000, "이십만일천"),
            ("koreanCounting", 120_000, "십이만"),
            ("koreanLegal", 110_000, "십만"),
            ("koreanLegal", 1_000_000, "백만"),
            ("koreanLegal", 1_110_000, "백일십만"),
            ("koreanLegal", 9_999_999, "구백구십구만구천구백구십구"),
            ("koreanLegal", 10_000_000, ""),
            ("japaneseCounting", 11_000, "一万一千"),
            ("japaneseCounting", 111_111, "十一万一千百十一"),
            ("japaneseCounting", 1_000_000, ""),
            ("japaneseLegal", 1_000_000, "壱百萬"),
            ("japaneseLegal", 110_000_000, "壱億壱阡萬"),
            ("japaneseLegal", i64::from(i32::MAX), "弐拾壱億四阡七百四拾八萬参阡六百四拾七"),
            ("japaneseLegal", i64::from(i32::MAX) + 1, ""),
            ("chineseCountingThousand", 100_000, "一十万"),
            ("chineseCountingThousand", 101_000, "一十万〇一千"),
            ("chineseCountingThousand", 110_000, "一十一万"),
            ("taiwaneseCountingThousand", 100_000, "一十萬"),
            ("ideographLegalTraditional", 101_000, "壹拾萬零壹仟"),
            ("hex", 0xFFFF, "FFFF"),
            ("hex", 0x1_0000, ""),
            ("koreanDigital2", 999_999, "九九九九九九"),
            ("koreanDigital2", 1_000_000, ""),
            ("001, 002, 003, ...", 7, "007"),
            ("001, 002, 003, ...", 1000, "1000"),
        ] {
            assert_eq!(number(format, n).as_deref(), Some(expected), "{format} {n}");
        }
        assert_eq!(number("hebrew1", 1), None);
    }

    #[test]
    fn a_levels_text_names_levels_and_is_cut_where_word_cuts_it() {
        let text = |t: &str| Piece::Text(t.to_owned());
        assert_eq!(level_text("제%1조"), (vec![text("제"), Piece::Number(0), text("조")], false));
        // %10 is level 1, then a zero; a % before no digit is itself.
        assert_eq!(level_text("%10"), (vec![Piece::Number(0), text("0")], false));
        assert_eq!(level_text("%%2 %a %"), (vec![text("%"), Piece::Number(1), text(" %a %")], false));
        assert!(level_text("%0").1);
        // 31 characters, a number being one.
        assert_eq!(level_text(&"x".repeat(40)).0, [text(&"x".repeat(31))]);
        assert_eq!(level_text(&"%1".repeat(40)).0.len(), 31);
    }
}
