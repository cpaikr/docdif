# TODO

Open work. [PLAN.md](PLAN.md) holds the decisions and milestones; this file
holds what is left. Remove an item when it lands.

## Next

- **The first real upgrade:** v0.0.1 to the release after it, on Windows.
  Only local rehearsals have replaced a docdif. Record the result in
  PLAN.md, "Upgrade".
- **`.doc`, `.rtf`, and password-protected files through Word:** decided in
  PLAN.md ("File types") but in no milestone and not built. Such inputs fail
  with `unsupported_format` (an `.rtf` with `invalid_archive`), and the
  skill asks for a `.docx` copy. Give it a milestone or drop the decision.
- **The skill's evals** (`skills/docdif/evals/`): a fresh agent passed 1 to
  6 on 2026-12-14. Eval 7 and the trigger cases have not been tried.
- **The report on real documents:** it has been seen only on invented ones.
  Look at a long contract with large tables and pictures, and at a browser
  other than Edge.
- **What the report draws of formatting:** bold, italic, and underline set
  on runs, and a paragraph's own left indent (by half centimetres). A bold
  that comes from a style is not drawn, nor are hanging indents, alignment,
  or lists' indents (a step for each level stands for them).
- **A content security policy for the siblings:** their reports have none.
- **Number formats without a label:** `cardinalText`, `ordinalText`,
  `chicago`, the `aiueo` and `iroha` families, `hebrew1` and `hebrew2`,
  the Arabic, Russian, Vietnamese, and Hindi ones, and
  `ideographZodiacTraditional`. Their paragraphs show no label and a
  `numbering_unknown` warning counts them, as it does for a list that is
  not defined (Word shows "1." there). Add one when a real document needs
  it. `ordinal` is written in English (1st); Word follows the paragraph's
  language (French 2e).
- **Labels known to differ from Word's,** none seen in a Word-saved
  document: a visible paragraph right after one whose paragraph mark
  alone is hidden has no label in Word and has one here; styles based on
  each other in a circle, and an abstract list written after the
  `w:num` that names it, are read by docdif's own rule. So are, seen in
  hand-written documents only: a list with `w15:restartNumberingAfterBreak`
  whose first paragraph is in a `w:num` with a `w:startOverride` of 5
  (Word counts 1, 5, docdif 5, 6); text
  hidden by the default style or the document defaults, whose hidden
  paragraphs Word sometimes counts; a level above the first in the
  document defaults' `w:numPr`; and a document with no default style
  (Word then numbers fewer of the styled paragraphs).
- **Where numbering is not compared:** blank paragraphs of the body (they
  count, but are not compared), one whose text is all computed results and
  which no counterpart is found for, and which list a paragraph of a table
  cell, note, header, footer, or text box is in, where that list begins or
  restarts, and where its levels start: those count as computed there.
- **Which label shows an edited list:** two lists are matched by the
  paragraphs opposite each other, so where a paragraph was put in another
  list or restarts one and kept its label, the next label to differ in the
  same run of the list is listed for it. When none does, the two files
  show the same labels and nothing is listed.
- **Private corpus, M3:** label parity has not run over real documents;
  `check.py` runs it, counts only, once `fixtures/private/` exists and
  Word is there.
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

`package`, `xml`, `align`, `textdiff`, and `error` are one crate now,
`crates/dif-core` in xldif's repository, with every fix made here (PLAN.md,
"Relation to xldif and pptdif"). Replace the five copies with
`dif-core = { git = "https://github.com/cpaikr/xldif", rev = "833a385d5ea0779d61690b09b0bb9459af5e85ff" }`, or a later commit.
What changes here:

- `Package::open` and `from_bytes` take a `Format` with the words for
  messages (tool, app, noun, older format, extension) and the crate's
  `Limits`; `max_records` stays here. `relationships` returns
  `Relationships`: `get(id)`, `part(kind)`, `iter()`.
- Ask each part for its root first (`Parser::root`), so that an empty part or
  one of another kind fails instead of reading as one with nothing in it.
  Reproduce that on a document before the change.
- An attribute is a struct with `name`, `value`, and `prefixed`.
- `Marks` is one list of parts, the two texts read as one. The JSON keeps
  `marks: {base, other}`: fill it from `ranges(Part::Removed)` and
  `ranges(Part::Added)`.
- Outside a formula a number with its separators is one word, so `18,400`
  against `18,500` marks the whole number, as in xldif and pptdif.
- `describe_rest` quotes a value only when it has a space or a separator in
  it.
- A long label counts by its characters, not its bytes, and a gap may take
  four times the work: with bytes, 800 rows with long Korean labels were
  paired wrongly.
- `fnv` is `dif_core::align::fnv`, and `Marker::new()` is
  `Marker::default()`.

The CLIs' modules are to follow as `crates/dif-cli`, starting from the ones
here; the design is in xldif's `TODO.md`, "Carry over from docdif". What the
other two still lack:

`release_check.rs` came from pptdif `716fa69` in M5, and `upgrade.rs` and
`http.rs` from `206b5c0`; the design is the same. Its tests that the request
and the cache say nothing of the compared files, and that an oversized
manifest is refused, are not in pptdif. Likely needed there too, from M5's
review: `version --check` asks during the cooldown; a missing answer says
why; another process's attempt is given 5 seconds; tests ask the local
origin without a proxy; the release links the C runtime statically, takes
only plain versions on main, runs the tests, and is made by one `gh release
create --verify-tag`, so a re-run is safe. From its CodeRabbit review: the
release archive carries the linked libraries' licence notices
(`scripts/notices.py`); a check is reported as of its end, not its start;
the cache read is capped; saving uses a new temporary name and leaves an
entry that is not a regular file alone. From the port of `upgrade`: pptdif's
accepts only an archive of exactly its three files, so its released versions
cannot upgrade to one that adds the licence notices; removing leftovers
spares the running executable; the new executable has 60 seconds to report
its version, not 10, for a slow antivirus; moves wait for a file another
program holds; failures carry the system's error; a link's target is
replaced, not the link; the staged name is short; a lock held elsewhere, a
failed swap, and a download that is no program are tested.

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
- Bold is `w:b` with no value on the run, and as a tracked change its
  `w:rPrChange` holds the run's old properties. A paragraph's indent is
  `w:ind w:left`; tracking a deleted paragraph mark, Word writes the list's
  own indent into the old properties of `w:pPrChange`.
- Headers and footers: Word writes even-page parts for a section without
  setting `w:evenAndOddHeaders`, and a second section linked to the
  previous names no header or footer. The first-page footer's DATE field
  is a `w:fldSimple`; the default footer's PAGE field is complex.
- The table of contents begins in the paragraph of its first entry and
  ends in an empty paragraph after its last.
- With personal information removed on save, Word renames most revision
  authors to `Author` and keeps `word/people.xml`.

Observed in `fixtures/word/word-numbering.docx` (Word 16, 2026-12-13),
with every label in both views checked against Word by
`scripts/numbering_parity.py`:

- Headings number through their styles: the style's `w:numPr` names the
  list, and its level unless it is the first; the list's level names the
  style back (`w:pStyle`). The paragraphs hold no `w:numPr`.
- Removing a heading's number writes `w:numId` 0 with `w:ilvl` 0 in the
  paragraph. An empty numbered paragraph has a label and counts; numbered
  table cells count in reading order.
- Word's names for its Korean choices: 가 `ganada`, ㄱ `chosung`, 하나
  `koreanCounting`, 일 `koreanDigital` and `koreanLegal`, 一
  `koreanDigital2`, ① `decimalEnclosedCircle`.
- A tracked change of list level is a `w:pPrChange` holding the old
  `w:numPr`, which Reject All restores.
- Through COM, Word restarts a list by making a new abstract list. The
  fixture's `w:startOverride` and replaced level came in as XML
  (`Range.InsertXML`); Word labelled them and saved them unchanged. What
  the "Restart at 1" menu command writes has not been observed.

Seen only in hand-written documents Word opened (Word 16, 2026-12-13),
each held by `crates/docdif/tests/numbering.rs` or the format table in
`numbering.rs`, and not yet by a Word-saved file:

- Every `w:num` over one abstract list shares its count, and so do
  abstract lists with one `w:nsid`. `w:startOverride` fires once, where
  its `w:num` is first used at a level it overrides. A replaced level
  alone does not restart.
- `w:lvlRestart` 0 never restarts and n restarts only after level n or
  above; an n that is not above the level itself leaves the label blank. A
  level skipped over counts as started. A missing `w:start` is 0. Word
  keeps 31 UTF-16 units of a level's text.
- `w:isLgl` writes every number in decimal but `decimalZero`; a bullet or
  `none` level that `%n` names adds nothing.
- `w15:restartNumberingAfterBreak="1"` restarts the list in each section.
- `w:numStyleLink` finds the list whose `w:styleLink` names the same
  style, not the list the style itself numbers in.
- `w:numId` and `w:ilvl` inherit apart from each other. Only one style
  numbers at each level of a list: the one `w:pStyle` names if it numbers
  in that list, else the first in `styles.xml`.
- Not counted: a wholly hidden paragraph, an empty one that only ends a
  section, and an empty cell merged into the one above. Text is hidden
  by its own `w:vanish`, else by its styles: a paragraph style and a
  character style that both hide it show it.
- A `w:pStyle` naming no style is the default one. `w:numPr` in the
  document defaults numbers every paragraph that says nothing else, as if
  the default style had it.
- Reject All restores the style a `w:pPrChange` holds, not only its
  numbering.
- The body, its text boxes, headers and footers together, footnotes, and
  endnotes each count apart. The oracle covers the body only, and the
  order of text boxes inside headers is a guess.
- Circled numbers end at ⑮ with this Korean Word and turn to plain
  digits after it. Korean counting drops the 1 that ends a number of ten
  thousands: 110000 is 십만, like 100000. docdif writes what Word does.
  Checked against Word at 271 chosen and 570 random numbers a format.
- Word shows no label for lists beyond about the 2,046th `w:num` of a
  document. docdif labels them.

Still unverified: `w:i`, `w:u`, and `w:ind w:start`, which the report's
italic, underline, and indent read (only bold and `w:left` are in a
Word-saved file); which header and footer Word shows in a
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
