# Comparing documents

## Run the comparison

Start broad, then narrow:

1. `docdif compare BASE OTHER --format text` for an overview. The header
   line counts paragraphs and tables by status; then each change has its
   kind, status, place in each document (`p9 -> p8`), and headings, with
   the base text on `-` and the other text on `+`. An `omitted:` line and
   `warning` lines come last.
2. `docdif compare BASE OTHER` (JSON) for the same changes with stable ids,
   `heading` paths, and word marks. The default lists 500 changes;
   `docdif compare BASE OTHER --limit 0` lists every one. To look at one
   sort of change, narrow the listing: `docdif compare BASE OTHER --kind
   table,note`. That hides every other kind, so never conclude from a
   narrowed listing what did not change.
3. `docdif text OTHER --paragraph 8-12 --format text` to read around a
   change. Paragraph numbers differ between the files: take them from the
   change's `other` side for OTHER and its `base` side for BASE, and pass
   the same view of tracked changes as the comparison. `text` lists the
   body only; notes, headers, and footers appear in `compare` when they
   change.
4. `docdif compare BASE OTHER --format html -o REPORT.html` only when the
   user asks for a report or will pass the result on: it leaves a copy of
   both documents' text on disk. Name it after the documents
   (`<base>-vs-<other>.html`) beside them unless the user says otherwise.
   If that file exists, pick a new name; use the option to replace it only
   when the user wants that. The report shows both documents side by side
   in a browser with a button for each change (keys `N` and `P` step
   through them), and shows every change, whatever the limit.

`docdif compare BASE OTHER --align position` pairs block n with block n, only
for when the user wants that instead of matching by content.

## Decide how tracked changes are read

A file with tracked changes holds two texts. By default docdif reads it as
if every edit were accepted; `docdif compare BASE OTHER --revisions reject`
reads both files as if every edit were rejected. `docdif compare BASE OTHER --base-revisions reject
--other-revisions accept` sets each side.

- Two drafts, the later one still holding edits: compare as accepted, and
  say the file has unresolved tracked changes. `docdif revisions OTHER`
  shows which of the changes are still only proposed.
- "What did they edit in this file?": compare the file with itself,
  `docdif compare DOC DOC --base-revisions reject`. Base is then the text
  before the edits and other the text after, in the same listing or HTML
  report.
- "Who changed what, and when?": `docdif revisions DOC` lists each tracked
  change with its `kind` (`insert`, `delete`, `moveFrom`, `moveTo`,
  `paragraphInsert`, `paragraphDelete`, `rowInsert`, `rowDelete`,
  `format`), `author`, `date`, and `text`. Its paragraph numbers count the
  document with every edit shown, so they can differ from those of
  `compare` and `text`.
- "Did they change anything without tracking it?": see the next section.

## Find edits that are not tracked

BASE is the draft sent, OTHER the file that came back. Read both with every
tracked change rejected, so that what either file records is left out:

1. `docdif compare BASE OTHER --revisions reject --format text`. What is
   listed is not recorded as a tracked change in OTHER. Never reject one
   side only when BASE has tracked changes of its own: BASE's edits would
   then be listed as if OTHER had made them.
2. When BASE has tracked changes (its `tracked_changes` warning says so),
   run `docdif revisions BASE` and `docdif revisions OTHER` too, and look
   for each of BASE's changes in OTHER, with the same author, date, and
   text.
   - All there: step 1 is the answer.
   - One is gone, and step 1 lists its place: OTHER holds that edit as plain
     text, so it was accepted there. That is not a new edit, unless the
     wording in OTHER also differs from BASE's edit.
   - One is gone, and step 1 does not list its place: the edit was rejected
     or undone in OTHER. Report that; step 1 cannot show it.
   - One is there with other text: someone edited inside it. Step 1 cannot
     show that either.

Where one of BASE's changes is gone or altered, the files do not record how
that happened: call the result for that clause inconclusive, give the
wording on both sides, and suggest comparing with a copy of the sent draft
that had no tracked changes, if there is one.

State what the files show, not why. Say that a difference "is not recorded
as a tracked change", never that someone hid an edit: Track Changes may
have been off, or a change accepted along the way. The author on a tracked
change is only the name set in Word. Formatting and comments are not
compared, so step 1 says nothing about them.

## Read a change

Each change has an `id` (`body:p9:p8:text`), a `kind`, a `status`
(`changed`, `onlyBase`, `onlyOther`, `moved`), the `heading` path above it,
and `base` and `other` sides with the place (`paragraph`, or `table`, `row`,
`column`), the list `label` Word shows there, and the `text`. `marks` gives
the changed parts of each side's text as UTF-16 ranges; it is absent when
the texts share too little.

| kind | meaning |
|---|---|
| `paragraph` | a paragraph added, removed, or moved |
| `text` | a paired paragraph's wording |
| `table` | a table, row, or column added, removed, or moved, or a cell's text |
| `note` | a footnote or endnote |
| `header`, `footer` | by section and type (`default`, `first`, `even`) |
| `picture` | a picture added, removed, or replaced, by image content |
| `textbox` | a text box's text |
| `section` | page size, orientation, margins, columns, or a section added or removed |
| `numbering` | a paragraph's list, level, number format, or restart, or numbering added or removed |

`summary.blocks` counts paragraphs and tables by status, and
`summary.changes` counts every change by kind, whatever the listing was
narrowed or limited to. `listed` is how many are in `changes`, and
`omitted` counts the rest by kind.

## Judge a change

- **Clause numbers.** A label that differs only because of the paragraphs
  before it is not a change: inserting 제3조 turns the old 제3조 into 제4조,
  which counts in `summary.computed`. So do page numbers, tables of
  contents, cross-references, and dates Word recomputes. A `numbering`
  change is a real edit, such as item (b) raised to clause 1.2. When
  clauses shifted, give both numbers (4.1 in the base, 5.1 in the other).
- **Numbers typed by hand.** docdif cannot tell 제3조 typed as text from
  other wording, so each later heading is a `text` change after an insert.
  Report them together as renumbering.
- **A move with an edit** is two changes, a `paragraph` with status `moved`
  and a `text`, for the same pair of paragraphs.
- **A removal and an addition of the same or nearly the same text** can be
  a move: a clause with a near twin in its own document is paired only in
  order. A paragraph split in two is a `text` change and an added
  paragraph.
- **Small edits that reverse a meaning** (있다 to 있지 않다, a limit, a
  date, a figure in a table or footnote) are one line among many. Read
  every change, notes and tables included, before ranking them.
- **Not seen at all:** formatting (bold, fonts, styles, alignment), without
  a warning; and what `not_compared` names. A comment's text cannot be read
  with docdif. Say so when it bears on the question, and never report two
  documents as identical from docdif alone.

## When a file cannot be read

docdif reads .docx and .docm and converts nothing. A legacy `.doc`, a
password-protected file, a PDF, or an HWPX file fails with
`unsupported_format`, two files of different formats with
`format_mismatch`, and an `.rtf` with `invalid_archive`. For `.doc`, `.rtf`,
or a password, ask the user to save a `.docx` copy from Word without a
password, and compare the copies.
