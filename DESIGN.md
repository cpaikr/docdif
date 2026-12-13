# Design: docdif report

The report `compare --format html` writes. It belongs to one family with
xldif's and pptdif's: their tokens, top bar, controls, pencils, and keys
come from [xldif's DESIGN.md](../xldif/DESIGN.md) and mean the same here.
This file records what differs because docdif shows running text.
[PLAN.md, "HTML report"](PLAN.md#html-report) says what the report must do;
the style and script are
[`html/report.css`](crates/docdif/src/docx/html/report.css) and
[`html/report.js`](crates/docdif/src/docx/html/report.js).

## Layout

- The page scrolls, not two panes: one grid of base, a 76px gutter, and
  other, so a paragraph and its counterpart cannot drift apart. The top bar,
  the file-name strip, and the heading outline on the left stay in view.
- The gutter is where a reviewer ticks. It holds a button for each change,
  with the tick and a word (문구, 추가, 번호); a table with more than three
  changes has one button for all of them, and clicking it again goes on to
  the next.
- Text is 14px on a 1.7 line, larger than xldif's grid: it is read, not
  scanned. Korean breaks between words, not inside them.
- At 1100px and below the bar takes four lines. At 760px and below the two
  sides of a changed row stack under 기준 and 비교, an unchanged row shows
  one side, the outline opens from a 목차 button, and only the controls stay
  in view.
- In print the controls and outline go and the tints stay.

## What marks mean

- Red is the base side and removal, green the other side and addition, ochre
  a move, blue slate a numbering change. Each has a second sign besides
  colour: a line through, an underline, a word in the gutter, a hatched gap
  opposite, or a chip in a table.
- **Bold belongs to the document.** xldif uses bold for changed values; here
  bold, italic, and underline are drawn where the document's own runs have
  them, so a mark never uses weight.
- A dotted underline is text Word computes: a field's result, or a number
  that moved because of a paragraph before it. It is never a change. Where
  the field itself was changed and its result reads the same, the result
  alone is marked, and the fields stand under 필드 지정 변경.
- Of several numbers in a cell, note, or header, only those renumbered are
  boxed.
- A change inside a wide or merged cell is marked on the cell covering it.
- The selected change has a 2px graphite outline on both sides.
- A moved block is drawn at both places, each with a link to the other. One
  moved and edited shows its old wording again at the new place, so the
  marked words can be compared without jumping.

## Decisions

- **Folding.** Two unchanged blocks stay either side of a change, with the
  heading above it; a run of four or more others folds. 변경만 보기 closes
  every fold, and unticking it opens them all.
- **Limits.** `--limit` does not apply: a person reading the report could
  not tell that some changes are missing. `--kind` does, and the report
  names what it left out and tags those rows 표시 제외, beside the buttons
  of the changes it lists. Changes are never dropped for size. Past 48 MB,
  unchanged runs are counted instead of drawn; a table over 200 rows keeps
  its first three rows and those near a change; a table only one file has
  shows its first 1,000 rows. Each place says so, and says 같은 only of rows
  both files have alike: not in a table that gained or lost a column.
- **Pictures.** A changed picture is embedded when its bytes are PNG, JPEG,
  or GIF (by content, not name), up to 1 MB and 40 million pixels each and
  8 MB a report, because a reader cannot judge two hashes. SVG, EMF, and
  larger pictures get their type, size, and hash only, and so does every
  unchanged picture.
- **Safety.** The page carries a content security policy, which the
  siblings do not have yet: only its own style and script run, by hash, and
  images come only from `data:`. No element has a `style` attribute, ids
  are numbers, and the script reads no document text.
- **Light only,** like the siblings.
