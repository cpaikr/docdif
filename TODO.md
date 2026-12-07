# TODO

Open work. [PLAN.md](PLAN.md) holds the decisions and milestones; this file
holds what is left. Remove an item when it lands.

## Next

- **M3:** numbering labels (PLAN.md, "Milestones"). Remove the
  `dead_code` allowances in `crates/docdif/src/lib.rs` once `package` and
  `xml` have no unused parts (M2 still leaves some).
- **Computed fields:** the list in `COMPUTED_FIELDS`
  (`crates/docdif/src/docx/reader.rs`) is the plan's plus `TIME`,
  `CREATEDATE`, `SAVEDATE`, `PRINTDATE`, and `SECTIONPAGES`. Decide on
  `NOTEREF`, `FILENAME`, `NUMWORDS`, and formulas (`=`) once real documents
  show them. Hidden bookmark names (`_Toc123`, `_Ref123`) are cut to their
  prefix so an update does not read as an edit; a cross-reference retargeted
  to another hidden bookmark is then not seen.
- **Short changed texts carry no marks:** `textdiff` marks nothing when
  fewer than its minimum of tokens are shared, which is common for headers,
  text boxes, and section descriptions (a header "service" to "services").
  Decide whether those kinds want character marks.
- **`text` shows only the body:** notes, headers, and footers are compared
  but not listed by `docdif text`. Add them if agents need to read them.
- **A section only one file has:** its headers and footers are compared
  against the other file's last section, which is right for an appended
  section and noisy for one inserted in the middle. Revisit with real
  documents.
- **Private corpus, M2:** the counts-only smoke has not run over notes,
  headers, pictures, and text boxes of real documents (the corpus was not
  present).
- **Split and merged paragraphs:** a paragraph cut in two reads as a text
  change plus an inserted paragraph (asserted in
  `crates/docdif/tests/compare.rs`). Decide whether to pair one to two.
- **Renumbered typed labels:** a heading whose typed label alone changed
  (제2조 to 제3조) pairs, but is reported as a whole-text change without
  marks. Decide whether label-only edits are reported apart.
- **Boilerplate pairing:** a block with a near twin on its own side pairs
  only in order, so a repeated clause that was moved, edited or not, shows as a
  deletion plus an insertion. Revisit if real documents show this.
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
swapping the texts give different marks. In M2, `xml`'s `Parser` derives
`Clone` so the reader can re-read a story whose field never ends; the
siblings need this only if they adopt that rule.

## Verification

Facts PLAN.md lists under "Unverified facts", with what M0's Word-saved
fixtures already show. Observed in `fixtures/word/` (Word 16, 2026-12-07)
and asserted by `crates/docdif/tests/word_saved.rs`, with the reader's
accepted and rejected views checked against Word by
`scripts/revision_parity.py`:

- `word-tracked.docx` holds `w:ins`, `w:del`, one deleted paragraph mark
  (`w:del` inside a paragraph's `w:rPr`), a move written as `w:moveFrom` and
  `w:moveTo` with `moveFromRangeStart` and `moveToRangeStart`, and
  `w:rPrChange` and `w:pPrChange` formatting revisions. Since 2026-12-08
  the move is a whole paragraph (`Range.Relocate`, because a Word started
  by the script could not reach the clipboard): its runs and its paragraph
  mark are both `w:moveFrom` and `w:moveTo`, the target paragraph's mark is
  an insertion and the source's a deletion, so accepting leaves no empty
  paragraph. The M0 fixture's cut-and-paste move, a `w:moveTo` at the start
  of the target paragraph with no mark of its own, is no longer held by a
  Word-saved file; synthetic tests keep that shape.
- Fields are complex (`w:fldChar` and `w:instrText`), not `w:fldSimple`:
  the table of contents, its `PAGEREF`s, and the heading cross-reference
  (`REF ... \w \h`). The table of contents is not wrapped in `w:sdt`.
- Numbering is direct `w:numPr` on each clause paragraph; a merged cell is
  `w:gridSpan`.
- Observed 2026-12-08: a text box is one `mc:AlternateContent` in a run,
  its `mc:Choice Requires="wps"` holding a `wp:anchor` drawing with
  `wps:txbx`, and its `mc:Fallback` a VML `v:textbox`; both hold the same
  `w:txbxContent`. It anchors at the paragraph it was added to, and a
  tracked insertion inside it is written in both copies.
- An inline picture is a `wp:inline` drawing whose `a:blip r:embed` names
  an image relationship to `media/image1.png`; Word stored the PNG's bytes
  unchanged, so the picture's hash is the hash of the file inserted.
- Note text follows its mark after a space Word writes (`" Fees exclude
  tax."`). `Footnotes.Add(..., Text=...)` through COM leaves the note
  empty; the script sets the note's range instead.
- Headers and footers: Word writes even-page parts for a section without
  setting `w:evenAndOddHeaders`, and a second section linked to the
  previous names no header or footer. The first-page footer's DATE field
  is a `w:fldSimple`; the default footer's PAGE field is complex.
- The table of contents begins in the paragraph of its first entry and
  ends in an empty paragraph after its last.
- With personal information removed on save, Word renames most revision
  authors to `Author` and keeps `word/people.xml`.

Still unverified: numbering reached through a paragraph style and level
overrides, Korean `numFmt` values, which header and footer Word shows in a
section that names none (read as the previous section's, per the
specification), that first-page parts are in use only with `w:titlePg`
and even-page ones only with `w:evenAndOddHeaders` (also the
specification's rule), linked pictures, VML-only text boxes and VML
pictures (`v:imagedata`), Strict Open XML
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
is left and otherwise keeps. A section break (`w:sectPr`) on a paragraph
mark removed in the view, or in a block-level container dropped in it,
is dropped with it, so the section runs on with the next one's
properties, as when a section break is deleted in Word; a field begun in
such a container is not in the view, though its markers still count. Fields: a
`w:fldChar` end in content dropped in the view still ends its field; a
field nested in another's instruction (`{ = { NUMPAGES } - 1 }`) is part
of that instruction and makes it computed when it is computed itself; a
field that never ends in its story is read as no field.
