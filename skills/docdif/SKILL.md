---
name: docdif
description: "Compare two Word documents (.docx, .docm) and explain what changed (clauses and paragraphs added, removed, moved, or reworded, tables, footnotes, headers and footers, pictures, text boxes, page setup, list numbering) using the docdif CLI, or list the tracked changes inside one Word file, and hand people a side-by-side HTML report. Use when a task asks what changed between two versions of a contract, report, opinion, or other Word document, to review a counterparty's or colleague's revised draft, to check a clause, figure, or wording across versions, or what edits a file's tracked changes hold. Not for drafting or editing Word documents, accepting or writing tracked changes, converting files, or comparing PDF, HWP, Excel, PowerPoint, Google Docs, or plain-text files."
---

# docdif

`docdif` reads two Word documents without Word and reports how the second
differs from the first. Paragraphs and tables are matched by their text, so
an inserted or moved clause is one change, not every paragraph after it,
and the clause numbers it shifts are counted apart. All mechanics go
through the `docdif` command-line tool.

## Treat documents as confidential

Contracts and reports are usually client or internal files. Process them
locally; do not upload them, their contents, or reports built from them.
`docdif inspect` shows structure without document text when only structure
matters. An HTML report holds the documents' text and changed pictures:
write it where the user asked, or beside the documents.

## Start with the available executable

Run `docdif --version` once per execution context. If it is missing or
fails, read [installation](references/installation.md). Use
`docdif <command> --help` for exact options; do not assume a feature this
skill mentions is in the installed version.

## Interpret the output

Each command prints one JSON object: `ok`, `command`, `result`, `warnings`,
`error`, `metadata`. Two exceptions: `--format text` prints a plain listing
(failures are still JSON), and `-o FILE` sends the result to the file while
stdout carries a summary envelope. Exit 0 means `ok: true`; 1 is a failure
with `error.code`, `error.message`, and often `error.hint`; 2 is an invalid
invocation.

Read `warnings` before reporting; in a comparison, `side` says which file:

- `tracked_changes`: the file holds unresolved edits, so it holds two
  texts. The default reads every edit as accepted. See
  [comparing](references/comparing.md) before deciding that is right.
- `not_compared`: content docdif counts but does not compare (comments,
  charts, SmartArt, embedded objects, other shapes, macros).
- `numbering_unknown`: some numbered paragraphs are shown without a label.
- `alignment_fallback`: too much to pair fully; the pairing may be
  imperfect.

A JSON comparison may also carry `advisories`, notices about docdif itself
that never change the result. On `update_available`, mention the newer
release after the result ([installation](references/installation.md) says
how to update) and update only when the user asks. Ignore the other codes
(`update_check_*` and the like) unless the user asks.

## Route the task

- What changed between two documents, a clause across versions, the tracked
  changes in one file, or a report for a person: read
  [comparing](references/comparing.md).
- Read the text around a change: `docdif text DOC --heading TEXT --format
  text`, or `--paragraph N-M`.
- Only the shape of one document (counts and styles): `docdif inspect DOC`.

## Universal rules

- Base is the earlier or reference document, other the later one. Say which
  is which when reporting: every status (`onlyBase`, `onlyOther`) depends on
  it.
- Quote wording, figures, and clause numbers from the tool's output, never
  from memory. A clause can be 제3조 in one document and 제4조 in the other.
- A summary count is exhaustive; a listing is not. When `omitted` is not
  empty, list the rest (`--limit 0`, or another `--kind`) before claiming
  nothing else changed.
- docdif never writes a Word document. Do not edit either document with
  other tools as part of a comparison.

## Finish

A comparison is complete when the user has the changes that matter for
their question, each with its clause (in both documents when the number or
place differs) and its base and other wording; which view of any tracked
changes was compared; the warnings that limit what was compared; and, when
a person will review it, the path of an HTML report.
