//! The immutable model of one Word document, read in one view of its
//! tracked changes.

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
    /// Sections: the body's final one and one per paragraph that ends one.
    pub sections: usize,
    /// Paragraph styles by id, from `styles.xml`.
    pub styles: Vec<Style>,
    /// The body's tracked changes, in document order.
    pub revisions: Vec<Revision>,
    /// Content in the body or package that is not compared, by what it is.
    pub not_compared: Vec<(&'static str, usize)>,
    /// Footnotes, endnotes, and comments in their parts (separators
    /// excluded).
    pub footnotes: usize,
    pub endnotes: usize,
    pub comments: usize,
    /// Pictures in the body (`w:drawing` pictures and VML images).
    pub pictures: usize,
    /// Macro-enabled (`.docm`); the macros themselves are not read.
    pub macros: bool,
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
    /// List numbering as written: `numId` and level. The label Word shows
    /// is computed in M3.
    pub numbering: Option<(String, u8)>,
    /// The text in this view: tabs as `\t`, line breaks as `\n`.
    pub text: String,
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
        let mut parts = Vec::new();
        collect_text(&self.blocks, &mut parts);
        parts.join("\n")
    }
}

impl Table {
    /// Each row's cell texts.
    pub fn texts(&self) -> Vec<Vec<String>> {
        self.rows.iter().map(|r| r.cells.iter().map(Cell::text).collect()).collect()
    }
}

fn collect_text(blocks: &[Block], out: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Paragraph(p) => out.push(p.text.clone()),
            Block::Table(t) => {
                for cell in t.rows.iter().flat_map(|r| &r.cells) {
                    collect_text(&cell.blocks, out);
                }
            }
        }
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
    pub default: bool,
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
    /// (its properties and grid); or the section (the body's final section
    /// properties). A change around whole blocks is at the first of them.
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
        if !self.not_compared.is_empty() {
            let what: Vec<String> = self.not_compared.iter().map(|(name, n)| format!("{name} ({n})")).collect();
            out.push(Warning { code: "not_compared", message: format!("{file}: not compared: {}", what.join(", ")) });
        }
        out
    }
}
