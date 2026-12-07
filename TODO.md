# TODO

Open work. [PLAN.md](PLAN.md) holds the decisions and milestones; this file
holds what is left. Remove an item when it lands.

## Next

- **M2:** footnotes, endnotes, headers, footers, text boxes, pictures,
  fields with computed results counted apart, and sections. Remove the
  `dead_code` allowances in `crates/docdif/src/lib.rs` once `package` and
  `xml` have no unused parts.
- **Split and merged paragraphs:** a paragraph cut in two reads as a text
  change plus an inserted paragraph (asserted in
  `crates/docdif/tests/compare.rs`). Decide whether to pair one to two.
- **Renumbered typed labels:** a heading whose typed label alone changed
  (제2조 to 제3조) pairs, but is reported as a whole-text change without
  marks. Decide whether label-only edits are reported apart.
- **Boilerplate pairing:** a block with a near twin on its own side pairs
  only in order, so a repeated clause that was moved and edited shows as a
  deletion plus an insertion. Revisit if real documents show this.
- **Warnings name a side by file name only:** comparing a file with itself
  under different views, or two same-named files, gives warnings that
  cannot be told apart. Add the side.
- **Rows after an inserted column:** a row's tokens carry their column
  position, so rows whose first-column labels repeat may pair worse after
  an inserted column. Untested.
- **python-docx locally:** `check.py` skips reader parity with a note when
  python-docx is missing; CI installs it, so CI always runs parity.
- **Private corpus:** `check.py` runs a counts-only smoke (inspect,
  self-compare, compare with the next) but not yet reader or revision parity
  on it. python-docx skips body-level content controls and reads no runs in
  `w:fldSimple` or inline `w:sdt`, so parity on real documents needs those
  told apart from reader bugs first.

## Shared modules

The copies diverged from pptdif `4403b1b` in M0 review (each marked "Not in
pptdif" in the code); pptdif and xldif likely need the same fixes:
`textdiff` compares token ids, not strings, in its table; `align` counts
label length in a gap's work; `package` bounds any reader's size and
charges rejected reads to the budget; `xml` refuses a second root element
and quotes attribute values in `describe_rest`. In M1 review, `textdiff`'s
`Marker::marks` compares the texts in a fixed order and turns the result
round, because a tie between a shared word and a shared space made
swapping the texts give different marks.

## Verification

Facts PLAN.md lists under "Unverified facts", with what M0's Word-saved
fixtures already show. Observed in `fixtures/word/` (Word 16, 2026-12-07)
and asserted by `crates/docdif/tests/word_saved.rs`, with the reader's
accepted and rejected views checked against Word by
`scripts/revision_parity.py`:

- `word-tracked.docx` holds `w:ins`, `w:del`, one deleted paragraph mark
  (`w:del` inside a paragraph's `w:rPr`), a move written as `w:moveFrom` and
  `w:moveTo` with `moveFromRangeStart` and `moveToRangeStart`, and
  `w:rPrChange` and `w:pPrChange` formatting revisions. The moved
  sentence's `w:moveTo` sits at the start of the target paragraph with no
  paragraph mark of its own, and its source paragraph keeps its mark, so
  accepting leaves that paragraph empty.
- Fields are complex (`w:fldChar` and `w:instrText`), not `w:fldSimple`:
  the table of contents, its `PAGEREF`s, and the heading cross-reference
  (`REF ... \w \h`). The table of contents is not wrapped in `w:sdt`.
- Numbering is direct `w:numPr` on each clause paragraph; a merged cell is
  `w:gridSpan`. No `mc:AlternateContent` appears in the body.
- With personal information removed on save, Word renames most revision
  authors to `Author` and keeps `word/people.xml`.

Still unverified: text boxes in markup-compatibility blocks, numbering
reached through a paragraph style and level overrides, Korean `numFmt`
values, header and footer inheritance between sections, Strict Open XML
namespaces, the view Word opens a tracked document in, and which
paragraph's properties survive when a removed paragraph mark joins two
paragraphs (the reader keeps the later one's; in the fixture both have the
same style and numbering, so it cannot tell).

Also unverified, with no Word-saved evidence yet: revision containers
(`w:ins`, `w:del`, `w:moveFrom`, `w:moveTo`) around whole paragraphs or
tables, which the reader keeps or drops by the view in the body and in
cells; and a paragraph whose removed mark has no paragraph to join in its
container (before a table, at the end of a cell or the body, or a mark
both inserted and deleted), which the reader drops when none of its text
is left and otherwise keeps.
