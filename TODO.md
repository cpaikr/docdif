# TODO

Open work. [PLAN.md](PLAN.md) holds the decisions and milestones; this file
holds what is left. Remove an item when it lands.

## Next

- **M1:** the Word reader, alignment over the body, and `inspect`, `text`,
  `revisions`, and `compare`. Remove the `dead_code` allowances in
  `crates/docdif/src/lib.rs` as the copied modules gain callers, and make
  python-docx required in `scripts/check.py` with reader parity.
- **Private corpus:** `scripts/check.py` does not yet look at
  `fixtures/private/`; add the counts-only runs with M1.

## Shared modules

The copies diverged from pptdif `4403b1b` in M0 review (each marked "Not in
pptdif" in the code); pptdif and xldif likely need the same fixes:
`textdiff` compares token ids, not strings, in its table; `align` counts
label length in a gap's work; `package` bounds any reader's size and
charges rejected reads to the budget; `xml` refuses a second root element
and quotes attribute values in `describe_rest`.

## Verification

Facts PLAN.md lists under "Unverified facts", with what M0's Word-saved
fixtures already show. Observed in `fixtures/word/` (Word 16, 2026-12-07),
not yet asserted by a test (M1 adds `tests/word_saved.rs`):

- `word-tracked.docx` holds `w:ins`, `w:del`, one deleted paragraph mark
  (`w:del` inside a paragraph's `w:rPr`), a move written as `w:moveFrom` and
  `w:moveTo` with `moveFromRangeStart` and `moveToRangeStart`, and
  `w:rPrChange` and `w:pPrChange` formatting revisions.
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
namespaces, and the view Word opens a tracked document in.
