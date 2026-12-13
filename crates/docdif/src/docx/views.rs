//! The results of `inspect`, `text`, and `revisions`, and the plain-text
//! listings of every command.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

use super::diff::{BlockPair, BlockRef, Change, Comparison, Kind, Status};
use super::model::{Block, Document, Location, Revision, RevisionKind, Table, TextBox, all_paragraphs, joined_labels};

/// `inspect`: structure and counts, no document text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub format: &'static str,
    pub revisions: &'static str,
    pub paragraphs: usize,
    pub headings: usize,
    /// Paragraphs in a list, by their own properties or their style's.
    pub numbered: usize,
    pub tables: usize,
    pub sections: usize,
    /// Header and footer parts the sections name.
    pub headers: usize,
    pub footers: usize,
    pub footnotes: usize,
    pub endnotes: usize,
    pub comments: usize,
    /// Pictures and text boxes in the body, table cells and text boxes
    /// included.
    pub pictures: usize,
    pub text_boxes: usize,
    /// Fields in the body, and those of them whose results are computed.
    pub fields: usize,
    pub computed_fields: usize,
    pub tracked_changes: usize,
    pub macros: bool,
    /// Paragraph styles in use in the body, with their paragraph counts,
    /// most used first.
    pub styles: Vec<StyleUse>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleUse {
    pub name: String,
    pub paragraphs: usize,
}

pub fn inspect(doc: &Document) -> Inspection {
    let mut styles: BTreeMap<String, usize> = BTreeMap::new();
    for p in doc.paragraphs() {
        *styles.entry(doc.style_name(p).unwrap_or("(none)").to_owned()).or_default() += 1;
    }
    let mut styles: Vec<StyleUse> =
        styles.into_iter().map(|(name, paragraphs)| StyleUse { name, paragraphs }).collect();
    styles.sort_by(|a, b| b.paragraphs.cmp(&a.paragraphs).then_with(|| a.name.cmp(&b.name)));
    Inspection {
        format: "docx",
        revisions: doc.view.as_str(),
        paragraphs: doc.paragraphs().count(),
        headings: doc.paragraphs().filter(|p| p.outline.is_some() && !p.text.trim().is_empty()).count(),
        numbered: doc.paragraphs().filter(|p| p.numbering.is_some()).count(),
        tables: doc.tables().count(),
        sections: doc.sections.len(),
        headers: doc.headers.len(),
        footers: doc.footers.len(),
        footnotes: doc.footnotes.len(),
        endnotes: doc.endnotes.len(),
        comments: doc.comments,
        pictures: doc.body_pictures(),
        text_boxes: doc.body_text_boxes(),
        fields: doc.body_fields().0,
        computed_fields: doc.body_fields().1,
        tracked_changes: doc.revisions.len(),
        macros: doc.macros,
        styles,
    }
}

/// One entry of `text`: a paragraph or a table of the body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextBlock {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paragraph: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<usize>,
    /// The headings above, outermost first.
    pub heading: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// A heading's outline level, 1 for the top.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    /// The list label Word shows before the text (`제3조`, `1.1`), when it
    /// shows one. Not part of `text`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Vec<String>>>,
    /// The labels in each cell of `rows` (its paragraphs' joined by
    /// newlines, empty for none), when the table has any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_labels: Option<Vec<Vec<String>>>,
    /// A paragraph's pictures, when it has any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pictures: Option<usize>,
    /// The text of each text box a paragraph anchors (its paragraphs
    /// joined by newlines), when it anchors any. Not part of `text`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_boxes: Option<Vec<String>>,
    /// The labels in each of `textBoxes` (its paragraphs' joined by
    /// newlines, empty for none), when any has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_box_labels: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Text {
    pub format: &'static str,
    pub revisions: &'static str,
    pub blocks: Vec<TextBlock>,
}

/// Which blocks `text` lists.
#[derive(Debug, Clone, Default)]
pub struct TextFilter {
    /// Blocks under (or being) a heading containing this, case ignored.
    pub heading: Option<String>,
    /// Paragraphs in this 1-based inclusive range; tables are left out.
    pub paragraphs: Option<(usize, usize)>,
}

pub fn text(doc: &Document, filter: &TextFilter) -> Text {
    let wanted = filter.heading.as_deref().map(str::to_lowercase);
    let mut blocks = Vec::new();
    let mut path: Vec<(u8, String)> = Vec::new();
    let (mut paragraphs, mut tables) = (0, 0);
    for block in &doc.body {
        let heading_text = |path: &[(u8, String)]| path.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>();
        match block {
            Block::Paragraph(p) => {
                paragraphs += 1;
                let level = p.outline.filter(|_| !p.text.trim().is_empty());
                if let Some(l) = level {
                    path.retain(|(x, _)| *x < l);
                }
                let heading = heading_text(&path);
                if let Some(l) = level {
                    path.push((l, p.title()));
                }
                let under =
                    wanted.as_ref().is_none_or(|w| path.iter().any(|(_, t)| t.to_lowercase().contains(w.as_str())));
                let in_range = filter.paragraphs.is_none_or(|(lo, hi)| (lo..=hi).contains(&paragraphs));
                if under && in_range {
                    blocks.push(TextBlock {
                        paragraph: Some(paragraphs),
                        table: None,
                        heading,
                        style: doc.style_name(p).map(str::to_owned),
                        level: level.map(|l| l + 1),
                        label: Some(p.label()).filter(|l| !l.is_empty()).map(str::to_owned),
                        text: Some(p.text.clone()),
                        rows: None,
                        row_labels: None,
                        pictures: (!p.pictures.is_empty()).then_some(p.pictures.len()),
                        text_boxes: (!p.text_boxes.is_empty())
                            .then(|| p.text_boxes.iter().map(text_box_text).collect()),
                        text_box_labels: text_box_labels(&p.text_boxes),
                    });
                }
            }
            Block::Table(t) => {
                tables += 1;
                let under =
                    wanted.as_ref().is_none_or(|w| path.iter().any(|(_, t)| t.to_lowercase().contains(w.as_str())));
                if under && filter.paragraphs.is_none() {
                    blocks.push(TextBlock {
                        paragraph: None,
                        table: Some(tables),
                        heading: heading_text(&path),
                        style: None,
                        level: None,
                        label: None,
                        text: None,
                        rows: Some(t.texts()),
                        row_labels: t.labels(),
                        pictures: None,
                        text_boxes: None,
                        text_box_labels: None,
                    });
                }
            }
        }
    }
    Text { format: "docx", revisions: doc.view.as_str(), blocks }
}

/// Each text box's labels, as [`text_box_text`] joins its paragraphs;
/// `None` when no paragraph in them has one.
fn text_box_labels(boxes: &[TextBox]) -> Option<Vec<String>> {
    let labels: Vec<Option<String>> = boxes.iter().map(|t| joined_labels(&all_paragraphs(&t.blocks))).collect();
    labels.iter().any(Option::is_some).then(|| labels.into_iter().map(Option::unwrap_or_default).collect())
}

/// A text box's paragraphs, joined by newlines.
fn text_box_text(t: &TextBox) -> String {
    all_paragraphs(&t.blocks).iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revisions<'d> {
    pub format: &'static str,
    /// Tracked changes by kind.
    pub summary: BTreeMap<&'static str, usize>,
    pub revisions: &'d [Revision],
}

pub const fn kind_name(kind: RevisionKind) -> &'static str {
    match kind {
        RevisionKind::Insert => "insert",
        RevisionKind::Delete => "delete",
        RevisionKind::MoveFrom => "moveFrom",
        RevisionKind::MoveTo => "moveTo",
        RevisionKind::ParagraphInsert => "paragraphInsert",
        RevisionKind::ParagraphDelete => "paragraphDelete",
        RevisionKind::RowInsert => "rowInsert",
        RevisionKind::RowDelete => "rowDelete",
        RevisionKind::Format => "format",
    }
}

pub fn revisions(doc: &Document) -> Revisions<'_> {
    let mut summary = BTreeMap::new();
    for r in &doc.revisions {
        *summary.entry(kind_name(r.kind)).or_default() += 1;
    }
    Revisions { format: "docx", summary, revisions: &doc.revisions }
}

// ---------------------------------------------------------------------------
// Plain-text listings

pub fn inspect_listing(i: &Inspection) -> String {
    let mut out = String::new();
    let rows = [
        ("paragraphs", i.paragraphs),
        ("headings", i.headings),
        ("numbered", i.numbered),
        ("tables", i.tables),
        ("sections", i.sections),
        ("headers", i.headers),
        ("footers", i.footers),
        ("footnotes", i.footnotes),
        ("endnotes", i.endnotes),
        ("comments", i.comments),
        ("pictures", i.pictures),
        ("text boxes", i.text_boxes),
        ("fields", i.fields),
        ("computed fields", i.computed_fields),
        ("tracked changes", i.tracked_changes),
    ];
    for (name, n) in rows {
        let _ = writeln!(out, "{name:<16}{n}");
    }
    if i.macros {
        out.push_str("macros          yes (not compared)\n");
    }
    out.push_str("styles\n");
    for s in &i.styles {
        let _ = writeln!(out, "  {:<24}{}", s.name, s.paragraphs);
    }
    out
}

fn one_line(text: &str) -> String {
    text.replace('\n', "\\n").replace('\t', "\\t")
}

/// A text with the labels of its paragraphs before them, on one line. A
/// label per line of text goes with its line; otherwise they go in front.
fn labelled(label: Option<&str>, text: &str) -> String {
    let Some(label) = label.filter(|l| !l.is_empty()) else { return one_line(text) };
    let put = |label: &str, text: &str| match (label, text) {
        ("", _) => text.to_owned(),
        (_, "") => label.to_owned(),
        _ => format!("{label} {text}"),
    };
    if label.split('\n').count() == text.split('\n').count() {
        let lines: Vec<String> = label.split('\n').zip(text.split('\n')).map(|(l, t)| put(l, t)).collect();
        return one_line(&lines.join("\n"));
    }
    one_line(&put(label, text))
}

pub fn text_listing(t: &Text) -> String {
    let mut out = String::new();
    for b in &t.blocks {
        if let (Some(n), Some(text)) = (b.paragraph, &b.text) {
            let style = b.style.as_deref().map(|s| format!("[{s}] ")).unwrap_or_default();
            let _ = writeln!(out, "p{n:<5}{style}{}", labelled(b.label.as_deref(), text));
            for (k, t) in b.text_boxes.iter().flatten().enumerate() {
                let label = b.text_box_labels.as_ref().map(|l| l[k].as_str());
                let _ = writeln!(out, "      [text box] {}", labelled(label, t));
            }
            if let Some(n) = b.pictures {
                let _ = writeln!(out, "      [{n} picture{}]", if n == 1 { "" } else { "s" });
            }
        }
        if let (Some(n), Some(rows)) = (b.table, &b.rows) {
            for (r, row) in rows.iter().enumerate() {
                let label = |c: usize| b.row_labels.as_ref().map(|l| l[r][c].as_str());
                let cells: Vec<String> = row.iter().enumerate().map(|(c, text)| labelled(label(c), text)).collect();
                let _ = writeln!(out, "t{n}r{:<3} {}", r + 1, cells.join(" | "));
            }
        }
    }
    // A listing is never empty: an empty stdout is no document at all.
    if t.blocks.is_empty() {
        out.push_str(
            "no paragraphs or tables
",
        );
    }
    out
}

fn location(at: &Location) -> String {
    match at {
        Location::Paragraph { paragraph } => format!("p{paragraph}"),
        Location::Table { table, row, column: Some(column) } => format!("t{table}r{row}c{column}"),
        Location::Table { table, row, column: None } => format!("t{table}r{row}"),
        Location::WholeTable { table } => format!("t{table}"),
        Location::Section { section } => format!("s{section}"),
        Location::Footnote { footnote } => format!("f{footnote}"),
        Location::Endnote { endnote } => format!("e{endnote}"),
        Location::Header { section, slot } => format!("s{section}.header.{}", slot.as_str()),
        Location::Footer { section, slot } => format!("s{section}.footer.{}", slot.as_str()),
    }
}

pub fn revisions_listing(r: &Revisions<'_>) -> String {
    let mut out = String::new();
    for rev in r.revisions {
        let who = rev.author.as_deref().unwrap_or("?");
        let when = rev.date.as_deref().unwrap_or("");
        let _ = write!(out, "{:<10}{:<16}{who} {when}", location(&rev.at), kind_name(rev.kind));
        if !rev.text.is_empty() {
            let _ = write!(out, "  \"{}\"", one_line(&rev.text));
        }
        out.push('\n');
    }
    if r.revisions.is_empty() {
        out.push_str("no tracked changes\n");
    }
    out
}

/// Where a place is: `p3`, `t1r2c3`, `f2`, `s1.first`, with `x1` for a
/// text box and `i2` for a picture.
fn place_tag(p: &super::diff::Place) -> String {
    let mut s = String::new();
    let parts = [
        ("f", p.footnote),
        ("e", p.endnote),
        ("p", p.paragraph),
        ("t", p.table),
        ("r", p.row),
        ("c", p.column),
        ("s", p.section),
    ];
    for (letter, n) in parts {
        if let Some(n) = n {
            if letter == "p" && (p.footnote.is_some() || p.endnote.is_some()) {
                // The paragraph referencing a note.
                let _ = write!(s, "@p{n}");
            } else {
                let _ = write!(s, "{letter}{n}");
            }
        }
    }
    if let Some(slot) = p.slot {
        let _ = write!(s, ".{slot}");
    }
    if let Some(n) = p.textbox {
        let _ = write!(s, "x{n}");
    }
    if let Some(n) = p.picture {
        let _ = write!(s, "i{n}");
    }
    s
}

pub fn compare_listing(c: &Comparison) -> String {
    let mut out = String::new();
    let b = &c.summary.blocks;
    let _ = writeln!(
        out,
        "blocks: {} same, {} changed, {} only in base, {} only in other, {} moved; {} change(s) listed; {} computed",
        b.same, b.changed, b.only_base, b.only_other, b.moved, c.listed, c.summary.computed
    );
    // With --all, every block pair first, then the changes.
    for pair in c.blocks.iter().flatten() {
        pair_listing(pair, &mut out);
    }
    for ch in &c.changes {
        change_listing(ch, &mut out);
    }
    if !c.omitted.is_empty() {
        let parts: Vec<String> = c.omitted.iter().map(|(k, n)| format!("{n} {k}")).collect();
        let _ = writeln!(out, "omitted: {}", parts.join(", "));
    }
    out
}

fn status_name(status: Status) -> String {
    serde_json::to_value(status).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

fn pair_listing(pair: &BlockPair, out: &mut String) {
    let tag = |r: Option<BlockRef>| match r {
        Some(BlockRef::Paragraph(n)) => format!("p{n}"),
        Some(BlockRef::Table(n)) => format!("t{n}"),
        None => "-".to_owned(),
    };
    let _ = writeln!(out, "{:<10}{:<10}{} -> {}", "pair", status_name(pair.status), tag(pair.base), tag(pair.other));
}

fn change_listing(ch: &Change, out: &mut String) {
    let base = ch.base.as_ref().map_or_else(|| "-".to_owned(), place_tag);
    let other = ch.other.as_ref().map_or_else(|| "-".to_owned(), place_tag);
    let status = status_name(ch.status);
    let _ = write!(out, "{:<10}{:<10}{base} -> {other}", ch.kind.as_str(), status);
    if !ch.heading.is_empty() {
        let _ = write!(out, "  [{}]", ch.heading.join(" > "));
    }
    out.push('\n');
    let shown = |p: &super::diff::Place| {
        if let Some(image) = &p.image {
            return format!("[image {image}]");
        }
        if ch.kind == Kind::Numbering || p.numbering.is_some() {
            return one_line(&format!("{}: {}", p.numbering.as_deref().unwrap_or("not numbered"), p.text));
        }
        // A note's or text box's place carries the label of the paragraph
        // it hangs off, not one of its own.
        let own = p.footnote.is_none() && p.endnote.is_none() && p.textbox.is_none();
        labelled(p.label.as_deref().filter(|_| own), &p.text)
    };
    if let Some(p) = &ch.base {
        let _ = writeln!(out, "  - {}", shown(p));
    }
    if let Some(p) = &ch.other {
        let _ = writeln!(out, "  + {}", shown(p));
    }
}

/// A table's text, one row per line, for tests and listings.
pub fn table_lines(t: &Table) -> Vec<String> {
    t.texts().iter().map(|r| r.join(" | ")).collect()
}
