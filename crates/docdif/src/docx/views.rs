//! The results of `inspect`, `text`, and `revisions`, and the plain-text
//! listings of every command.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

use super::diff::{BlockPair, BlockRef, Change, Comparison, Status};
use super::model::{Block, Document, Location, Revision, RevisionKind, Table};

/// `inspect`: structure and counts, no document text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub format: &'static str,
    pub revisions: &'static str,
    pub paragraphs: usize,
    pub headings: usize,
    pub tables: usize,
    pub sections: usize,
    pub footnotes: usize,
    pub endnotes: usize,
    pub comments: usize,
    pub pictures: usize,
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
        tables: doc.tables().count(),
        sections: doc.sections,
        footnotes: doc.footnotes,
        endnotes: doc.endnotes,
        comments: doc.comments,
        pictures: doc.pictures,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Vec<String>>>,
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
                    path.push((l, p.text.trim().to_owned()));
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
                        text: Some(p.text.clone()),
                        rows: None,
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
                        text: None,
                        rows: Some(t.texts()),
                    });
                }
            }
        }
    }
    Text { format: "docx", revisions: doc.view.as_str(), blocks }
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
        ("tables", i.tables),
        ("sections", i.sections),
        ("footnotes", i.footnotes),
        ("endnotes", i.endnotes),
        ("comments", i.comments),
        ("pictures", i.pictures),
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

pub fn text_listing(t: &Text) -> String {
    let mut out = String::new();
    for b in &t.blocks {
        if let (Some(n), Some(text)) = (b.paragraph, &b.text) {
            let style = b.style.as_deref().map(|s| format!("[{s}] ")).unwrap_or_default();
            let _ = writeln!(out, "p{n:<5}{style}{}", one_line(text));
        }
        if let (Some(n), Some(rows)) = (b.table, &b.rows) {
            for (r, row) in rows.iter().enumerate() {
                let cells: Vec<String> = row.iter().map(|c| one_line(c)).collect();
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

fn place_tag(p: &super::diff::Place) -> String {
    let mut s = String::new();
    if let Some(n) = p.paragraph {
        let _ = write!(s, "p{n}");
    }
    if let Some(n) = p.table {
        let _ = write!(s, "t{n}");
    }
    if let Some(n) = p.row {
        let _ = write!(s, "r{n}");
    }
    if let Some(n) = p.column {
        let _ = write!(s, "c{n}");
    }
    s
}

pub fn compare_listing(c: &Comparison) -> String {
    let mut out = String::new();
    let b = &c.summary.blocks;
    let _ = writeln!(
        out,
        "blocks: {} same, {} changed, {} only in base, {} only in other, {} moved; {} change(s) listed",
        b.same, b.changed, b.only_base, b.only_other, b.moved, c.listed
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
    if let Some(p) = &ch.base {
        let _ = writeln!(out, "  - {}", one_line(&p.text));
    }
    if let Some(p) = &ch.other {
        let _ = writeln!(out, "  + {}", one_line(&p.text));
    }
}

/// A table's text, one row per line, for tests and listings.
pub fn table_lines(t: &Table) -> Vec<String> {
    t.texts().iter().map(|r| r.join(" | ")).collect()
}
