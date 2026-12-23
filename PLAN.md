# docdif build plan

`docdif` compares two documents and reports what changed: paragraphs,
tables, footnotes, headers and footers, pictures, and page setup.
Paragraphs are matched by content, so an inserted or moved clause is one
change, not every paragraph after it. It ships as a standalone CLI with two
outputs: JSON for agents, and a self-contained side-by-side HTML report for
people. An agent skill teaches agents to drive it.

The first format is Word (`.docx`). PDF, HWP, and HWPX follow in that
order, each compared only against its own format.

It is a sibling of `../xldif` (Excel) and `../pptdif` (PowerPoint): the
same process contract, report style, and repository conventions, and their
container reader and alignment engine as its starting point. What is new is
the document model, tracked changes, computed numbering, and a report that
shows running text rather than grids or slides.

Status:
- Drafted on 2026-12-07 from a reading of pptdif at `4403b1b` and xldif at
  `baee179`, and a discussion with the maintainer.
- M0 done on 2026-12-07: the survey confirmed building (see "Build or
  reuse"); the workspace, copied modules, process contract, fixture
  builder, Word fixture script with its two Word-saved documents, docs,
  `scripts/check.py`, and CI exist.
- M1 done on 2026-12-07: the reader with both views of tracked changes,
  body comparison, and `inspect`, `text`, `revisions`, and `compare`.
  python-docx text parity and Word Accept All and Reject All parity pass
  on every public fixture; the private corpus was not present, so its
  parity and smoke runs are still to do (TODO.md).
- M2 done on 2026-12-08: footnotes and endnotes, headers and footers by
  section and type, text boxes, pictures by image hash, sections' page
  setup, and fields, with computed results counted under `computed`
  instead of listed. The Word-saved fixtures gained a text box, an inline
  picture, and note text. The private corpus was again not present, so
  its smoke run is still to do (TODO.md).
- M3 done on 2026-12-13: the label Word shows for each numbered
  paragraph, in the model, `text`, every change's place, and heading
  paths; the kind `numbering`; and renumbering counted under `computed`.
  Labels agree with Word's `ListFormat.ListString` in both views of every
  Word-saved fixture (`scripts/numbering_parity.py`), which gained a
  numbering document. The private corpus was again not present, so its
  label parity is still to do (TODO.md).
- M4 done on 2026-12-14: the HTML report, drawn from the pairing the
  comparison now keeps, with its design in DESIGN.md. Reports of the
  synthetic and Word-saved fixtures and of an invented contract of about
  3,000 paragraphs were driven in headless Edge: stepping, folding,
  outline, Korean key events, narrow and print layouts. No report of a
  real document has been looked at (TODO.md).
- M5 done on 2026-12-14: the agent skill with evals on an invented pair of
  contracts, the release workflow, and update checks. A fresh agent
  passed the first six evals; the seventh (a sent draft with its own
  tracked changes) came out of that review and has not been tried
  (TODO.md).
- `docdif upgrade` added on 2026-12-14, before the first release: the owner
  asked for v0.0.1 to update itself as darty does. See "Upgrade".
- v0.0.1 released on 2026-12-14, the first run of `release.yml`. The
  published archive matched its manifest's digest, and its `docdif.exe`
  reported `release_archive`, `version --check` as `equal` and `complete`,
  `upgrade` as `up_to_date`, and compared the evals' demo pair.
- Next action: the work under "After v1", in its order. The owner set
  aside trying docdif on real documents for now (TODO.md).

## Decisions

| Decision | Choice | Why |
|---|---|---|
| Build or reuse | Build, confirmed by the M0 survey on 2026-12-07 | No surveyed tool aligns paragraphs by content into a change list built for agents with computed numbering labels and Korean-aware tokens, without Word. Docxodus (.NET or WASM, MIT) is the closest: move pairing, accepted-view comparison, and typed revision and change JSON, but its change list follows its redline, not a paragraph pairing, and it documents neither numbering labels in the output nor Korean text. jubarte-redlines (Rust, Apache-2.0 from 0.19, pre-1.0) lists the revisions of the redline it writes. Word's Compare, Open-Xml-PowerTools `WmlComparer` and its Codeuctivity fork, python-redlines (wraps Docxodus), docx4j, Aspose.Words, LibreOffice, and the commercial redliners (Draftable, Litera) produce redline documents, need Word, .NET, a JVM, LibreOffice, or a service, or give no structured list. Reused as oracles instead: Word (COM) for accepted and rejected text and numbering labels, Docxodus and jubarte as no-Word cross-checks of pairing, and pandoc `--track-changes=accept\|reject` for accepted and rejected text |
| Formats | `.docx` first, then PDF, HWP, HWPX. Same-format pairs only; a `.docx` against a `.pdf` is refused (`format_mismatch`) | Decided 2026-12-07. Each format keeps its own model and comparison, so each can go as deep as its format allows. The cost is accepted: no draft-against-signed-PDF comparison, and the comparison is written once per format |
| Layout for later formats | One `docdif` executable. In `crates/docdif`, format-neutral modules at the top (`package`, `xml`, `align`, `textdiff`, `error`, the report shell) and everything Word-specific under `docx/`. The format is told from content, not the extension, and results carry `format` | Later formats add a sibling module tree without moving Word code. Nothing else is built for them now |
| Relation to xldif and pptdif | Take `package`, `xml`, `align`, `textdiff`, and `error` from `crates/dif-core` in xldif's repository, a Git dependency pinned to a commit (2026-12-24). Until that is done (TODO.md, "Shared modules"), they are copies from pptdif `4403b1b`, each with a header naming its origin. What the three CLIs share is to follow as `crates/dif-cli` | The rule was to extract a crate once a fix had to land in more than one copy. docdif's audit then fixed seven faults in its copies that the other two still had. A pinned commit keeps CI and releases independent, which a `../xldif` path would not. A repository for the crate alone was the alternative; for three tools it would be one more to keep |
| Language and layout | Rust workspace: `crates/docdif` (library, no process I/O), `crates/docdif-cli` (clap, process contract), `crates/docdif-fixtures` (test documents) | Same boundaries, lints (clippy pedantic, `unsafe_code = "forbid"`), release profile, and licence (Elastic-2.0) as the siblings |
| Reader | Own read-only OOXML reader on `zip` + `quick-xml` | A diff needs exact control over tracked changes, numbering, and hostile-input bounds |
| File types | `.docx` and `.docm` (macros not diffed), read as saved. `.doc`, `.rtf`, and password-protected documents through a copy Word saves as `.docx`, where Word is installed; elsewhere `unsupported_format` | xldif's rule: the converter's format knowledge is not duplicated, and the copy goes through the same reader. The conversion is not built and belongs to no milestone: every such input is `unsupported_format` (an `.rtf` `invalid_archive`) today (TODO.md) |
| Word's role | A converter for inputs the reader rejects, and a test oracle (numbering labels, accepted text). Never the reader, never a renderer | JSON results must not depend on Word being installed |
| Tracked changes | Each file is compared as its accepted text by default: what Word shows on opening (Simple Markup). `--revisions reject` compares the original text instead, per side. A `tracked_changes` warning gives the count per file | Decided 2026-12-07. A file with tracked changes holds two texts; a comparison needs one per side, and the accepted one is what a reader sees |
| v1 documents | Contracts and legal text, and reports and opinions | Decided 2026-12-07. So v1 covers clause numbering, footnotes, cross-references, tables of figures, headers and footers. Formatting through the style chain and comments come after v1 |
| Computed content | Clause numbers, tables of contents, page numbers, cross-references, and dates Word recomputes are not edits; they are counted apart | Inserting one clause renumbers every later one; that is noise |
| Locations | A change is located by its heading path, computed clause number, and paragraph index in each file. Never by page | Page numbers exist only after Word lays the document out |
| Report | Self-contained HTML, side by side only: base left, other right, changes tinted | Decided 2026-12-07, over an inline redline view and over writing a redline `.docx`. docdif never writes a document |
| JSON style | camelCase fields and the shared status words (`same`, `changed`, `onlyBase`, `onlyOther`, `moved`) | One vocabulary across the maintainer's tools |
| Fixtures | Synthetic documents assembled from hand-written XML parts, plus Word-saved documents with invented content made by a COM script | Hand-written parts give exact control, including tracked-change shapes no writer library produces. Numbering and field results only come from Word |
| Confidentiality | Real documents only under git-ignored `fixtures/private/`. Their contents, file names, and derived values never appear in tests, docs, or commits | Real inputs are client and audit material |

## Architecture

```text
skills/docdif ──(docdif …; JSON on stdout)──► crates/docdif-cli ──► crates/docdif
  routing, judgment                             process contract     document rules
```

`crates/docdif` modules, planned:

- **`package`, `xml`, `error`, `align`, `textdiff`** (from pptdif): the
  bounded ZIP archive, relationships, content types, a pull parser with a
  depth cap, sequence alignment with moves, and word-level change marks.
- **`docx::reader`:** `document.xml`, `styles.xml`, `numbering.xml`,
  footnotes, endnotes, headers, footers, and comments into the model,
  resolving tracked changes into the chosen view as it reads. Content with
  no place in the model is counted for a `not_compared` warning.
- **`docx::model`:** an immutable `Document`.
- **`docx::revisions`:** the tracked changes of one file, for the
  `revisions` command and the warning.
- **`docx::numbering`:** the label Word shows for each numbered
  paragraph.
- **`docx::diff`:** block alignment, table and paragraph changes, result
  types, ids, and the `compare` listing.
- **`docx::html`:** the report. Its shell moves out when a second format
  needs one.
- **`docx::views`:** `inspect`, `text`, and `revisions` results.

The CLI owns argument parsing, the envelope, text listings, exit codes,
refusing to overwrite files, the update check, and, once the conversion is
built, the one place docdif starts another program (`word.rs` with its
script): converting a rejected input.

## Model

- **Document:** the body as a sequence of blocks, sections, headers and
  footers, footnotes, endnotes, comments, and the style and numbering
  definitions.
- **Block:** a paragraph or a table. A table cell holds blocks, so tables
  nest.
- **Paragraph:** style, outline level (headings), numbering (`numId`,
  `ilvl`) and its computed label, and runs: text, tabs, breaks, fields
  (instruction and cached result), footnote and endnote references, and
  inline or anchored pictures (by content hash). Text boxes hang off the
  paragraph that anchors them.
- **Table:** grid columns, rows, and cells with spans (`gridSpan`,
  `vMerge`).
- **Section:** page size, orientation, margins, columns, and which header
  and footer (default, first, even) it uses.
- **Tracked changes resolved while reading.** Accepted: keep `w:ins` and
  `w:moveTo`, drop `w:del` and `w:moveFrom`; a deleted paragraph mark joins
  the paragraph to the next; an inserted or deleted table row is kept or
  dropped. Rejected is the reverse. Formatting revisions (`w:rPrChange`,
  `w:pPrChange`) are counted and otherwise ignored until formatting is
  compared.
- **Not compared (v1), named in the warning:** charts, SmartArt, OLE
  objects, equations (their text is read, their structure is not), ink,
  content controls' bindings, document protection, custom XML, and VBA.
  Formatting and comments are named too until their milestones land.

## Alignment

1. **Blocks.** The body is one sequence of blocks. Each becomes an
   `align::Item`:
   - key: for a heading or numbered clause, its normalized text with a
     leading typed label dropped (제3조, 1.1, (a)), as xldif normalizes row
     labels;
   - tokens: word hashes of the paragraph, or of every cell for a table;
   - shape: paragraph or table, and the outline level.

   Unique blocks anchor, similarity fills the gaps, and equal blocks out of
   order are moves. A block that moved and was edited is paired afterwards
   by similarity among what is left, as pptdif pairs slides.
2. **Tables.** A paired table aligns columns, then rows, as xldif aligns a
   sheet; cells then align their own blocks.
3. **Inside a paragraph.** `textdiff` marks changed words. Korean text has
   few spaces, so token boundaries are checked on real documents in M1.
4. **Notes, headers, footers.** A footnote pairs through its reference:
   notes whose references sit in paired paragraphs are compared in
   reference order. Headers and footers pair by section and type.
5. **Determinism and symmetry.** As in the siblings: fixed hashes (FNV-1a),
   ties by index, a fixed orientation turned round when needed, so swapping
   the files mirrors the result. Property tests hold this and "a document
   against itself shows nothing".
6. **`--align position`** pairs blocks by index.

## Comparison

- **Kinds (v1):** `paragraph` (inserted, deleted, moved), `text`, `table`,
  `note`, `header`, `footer`, `picture`, `textbox`, `section`,
  `numbering`. Later:
  `format`, `style`, `comment`. One vocabulary for `--kind` and the output.
- **Text:** compared exactly after alignment; a changed paragraph carries
  both texts and word marks.
- **Fields:** `PAGE`, `NUMPAGES`, `SECTIONPAGES`, `TOC`, `PAGEREF`, `REF`,
  `SEQ`, `STYLEREF`, and the date fields (`DATE`, `TIME`, `CREATEDATE`,
  `SAVEDATE`, `PRINTDATE`) compare by instruction; their cached text is
  computed content, and a pair that differs only there is counted under
  `computed`, not listed. Other fields' results are content. Hidden
  bookmark names (`_Toc123`, `_Ref123`) are cut to their prefix, since
  Word renames them on every update. A paragraph that is all computed
  results (a table-of-contents entry) and only one file has is counted
  too; the paragraph where a table of contents begins holds its
  instruction, so a new table of contents is one listed change.
- **Text boxes:** hang off their anchoring paragraph, outside its text,
  and pair through it; inside `mc:AlternateContent` only the first choice
  is read, and a VML fallback only when there is no choice.
- **Notes:** pair through references in paired paragraphs, then by equal
  content, then by similarity. **Headers and footers:** by section and
  type, only the types in use (first with `w:titlePg`, even with
  `w:evenAndOddHeaders`), a section naming none taking the previous one's.
  **Sections:** by index, compared as a page-setup description.
- **Numbering:** a paragraph's label is shown with every change in it. A
  label that differs only because paragraphs were inserted above is
  computed. A paired paragraph whose level, number format, or label text
  changed, that was put in another list, that restarts its list on one
  side only, whose level starts or restarts by another rule, or that is
  numbered on one side only is a `numbering` change. It is a kind of its
  own, beside any `text` change of the same paragraph, so `text` still
  means the words changed and `--kind` can pick either.
- **Pictures:** by a hash of the image bytes (FNV-1a over the image
  part), a linked picture by its target, on paired paragraphs and cells.
- **One file against itself:** `compare DOC DOC --base-revisions reject`
  lists that file's tracked changes as a comparison, in the same report.
- **Ids:** built from location (part, base and other block index, kind),
  never from list order; no document text inside an id.
- **Limits:** `--limit` caps listed changes; `omitted` counts what was cut
  per kind.

### JSON result shape (sketch)

```jsonc
{
  "format": "docx",
  "base": {"file": "a.docx", "paragraphs": 412, "revisions": "accept"},
  "other": {"file": "b.docx", "paragraphs": 418, "revisions": "accept"},
  "summary": {"text": 14, "onlyBase": 1, "onlyOther": 7, "moved": 2,
              "table": 3, "note": 1, "computed": 31, "listed": 28},
  "changes": [
    {"id": "body:p41:p43:text", "kind": "text", "status": "changed",
     "heading": ["제2장 계약의 이행", "제7조 (대금의 지급)"],
     "base": {"paragraph": 41, "label": "②", "text": "..."},
     "other": {"paragraph": 43, "label": "②", "text": "..."}},
    {"id": "body:t3:t3:r4c2", "kind": "table", "status": "changed",
     "base": {"table": 3, "row": 4, "column": 2, "text": "1,234"},
     "other": {"table": 3, "row": 4, "column": 2, "text": "1,243"}}
  ]
}
```

## Commands

- `docdif version [--check]` and `docdif upgrade [--check]`: see "Update
  checks" and "Upgrade".
- `docdif inspect DOC`: counts of paragraphs, tables, sections, notes,
  pictures, comments, and tracked changes, the styles in use, and reader
  warnings. It prints no document text.
- `docdif text DOC [--heading TEXT] [--paragraph N[-M]]`: paragraphs with
  their index, label, and heading path.
- `docdif revisions DOC`: the file's tracked changes with kind, author,
  date, and text.
- `docdif compare BASE OTHER [--format json|text|html] [-o FILE]
  [--kind KIND,...] [--limit N] [--all] [--revisions accept|reject]
  [--base-revisions ...] [--other-revisions ...]
  [--align content|position] [--force]`. HTML requires `-o`; it never
  overwrites an input.

## Process contract

The siblings' contract version 1: one newline-terminated stdout document
(the envelope `{ok, command, result, warnings, error, metadata}`, or plain
text for help, `--version`, and `--format text`), stderr empty, exit 0/1/2,
and the same error codes, with `format_mismatch` for two inputs of
different formats and, once it is built, `word_failed` for the converter.
`metadata` is `{tool: "docdif", version, contract}`.

## Update checks

pptdif's design ("Update checks" in its PLAN.md), from the first release.
`crates/docdif-cli/src/release_check.rs` is ported from its `716fa69`.

- **Network.** What is contacted, sent, and cached, and when:
  ["Network use"](skills/docdif/references/installation.md#network-use).
  The request is a GET of
  `https://github.com/cpaikr/docdif/releases/latest/download/release-manifest.json`.
  A 404 means no release has a manifest; it is cached for a day and stays
  quiet, so every release must carry one (the workflow writes it). The
  latest release must be a plain version, or every check reports a problem
  (the workflow refuses other tags).
- **`version --check`** asks whatever the cache and the cooldown say, and
  falls back on the cache without an answer. pptdif's does not ask then.
- **Output.** `advisories`, omitted when empty: `update_available`,
  `update_incomplete_distribution` (a newer release without this platform's
  archive), `update_check_stale`, `update_check_unavailable`,
  `update_check_problem`, `version_uncomparable`. Missing or stale evidence
  stays quiet for 5 seconds after an attempt, which may be another
  process's still running.
- **Cache and budget.** `release-check-v1.json`. The attempt is saved
  first, so a broken cache cannot make every comparison a request. 1.5
  seconds and 64 KiB at most.
- **Opt-out and tests.** `DOCDIF_NO_UPDATE_CHECK` (not empty, not `0`)
  skips cache and network. `DOCDIF_RELEASE_ORIGIN` replaces github.com in
  debug builds only, and is asked without a proxy.
- **Update path.** The advisory names the one for this build: `docdif
  upgrade` for a release archive's, `cargo install ... --tag` for one from
  source.

## Upgrade

The owner asked on 2026-12-14 for the first release to have an update
feature like darty's, which replaces the earlier decision to have no
`upgrade` command. It is in from v0.0.1, so no release has to be replaced
by hand. `crates/docdif-cli/src/upgrade.rs` is ported from pptdif at
`206b5c0` ("Upgrade" in its PLAN.md), which follows darty's
`plans/cli-upgrade.md`.

- **Which builds.** The release workflow sets `DOCDIF_ARCHIVE_TARGET` when
  it builds the archive, and only such a build replaces itself. One from
  source fails with `unmanaged_installation` before any request, so
  `upgrade` never replaces an executable cargo manages. `docdif version`
  reports `installation`: `release_archive` or `source`.
- **Trust.** The latest release's manifest (15 s), then
  `releases/download/<tag>/docdif-<tag>-<target>.zip` (64 MiB, 300 s). The
  manifest must name exactly that archive, its SHA-256 must match the bytes,
  and the staged executable must print `docdif <version>` within 60 s
  (antivirus checks it first: 2 to 7 s were observed, so pptdif's 10 s is
  close). The hash comes from the same release, so it proves the download
  whole, not who made it; that rests on GitHub, HTTPS, and the
  maintainer-only workflow.
- **Archive rule.** One folder, `docdif-<tag>-<target>`, holding
  `docdif.exe` and otherwise only regular files ending in `.md`, `.txt`, or
  `.html`; at most 32 entries of at most 128 MiB each. Only the executable is
  extracted. An exact list of files, as pptdif has, would keep v0.0.1 from
  ever upgrading to a release that adds a document. Ignoring whatever else
  is there would be worse: were a later docdif to need a library beside it,
  v0.0.1 would install half of it. It refuses that archive instead.
- **Replacement.** Staged as `.ddnew.exe` beside the executable, a name no
  longer than `docdif.exe` since Windows starts no program at a path of 260
  characters, and refused when its real path is elsewhere (a packaged app's
  shell redirecting writes). Started through a symbolic link, docdif
  replaces the file the link leads to. Windows renames the running
  executable to `.docdif-old-<pid>.exe` and moves the new one in; Unix keeps
  a hard link and renames over it. A failed move puts the old one back, or
  fails with `upgrade_recovery_required` naming the rename that does. On
  Windows each move waits for an antivirus or indexer to let go of the file:
  10 s, and 30 s to put the old one back. Failures carry the system's error.
  The next upgrade removes leftovers.
- **Concurrency.** `.docdif-upgrade.lock` beside the executable, held with
  `File::try_lock` (the reason for Rust 1.89) from before the manifest is
  read, so an upgrade cannot install an older release than one it waited
  for. A second one fails with `upgrade_in_progress`.
- **What later releases must keep,** because released docdifs rely on it:
  the manifest's address, `version`, `tag`, and `targets` with `target`,
  `archive`, and `sha256`; the archive's name; the archive rule; plain
  `v<major>.<minor>.<patch>` tags; `docdif <version>` as the whole of
  `--version`; and `DOCDIF_ARCHIVE_TARGET` in the build (the smoke test
  checks it). A release that cannot needs an upgrade by hand, or one in
  between that understands both. The workflow packs the files it lists, and
  a test holds that list to the archive rule.
- **Different from pptdif:** the archive rule; the 60 s above; the waits,
  system errors, links, and short staged name under "Replacement"; the proxy
  rules of the update check; `version` also keeps `contract`; and removing
  leftovers spares the running executable.
- **Different from darty:** no installers and no receipts, so the
  executable may be moved or renamed and still upgrades in place; and no
  progress on stderr, which the process contract keeps empty.
- **Tests.** Debug builds honour `DOCDIF_FIXTURE_ARCHIVE_TARGET` and
  `DOCDIF_FIXTURE_VERSION`, so `tests/upgrade.rs` has a copied executable
  pose as an older archive build. Rehearsed on Windows 11 on 2026-12-14:
  a marked build of 0.0.1 replaced itself, while running, with one of 0.0.2
  packed by the workflow's own steps plus a document 0.0.1 does not know,
  from a local origin; the next `upgrade` removed the old executable. No
  real release has been upgraded (TODO.md).

## HTML report

- **Layout:** a top bar with counts and warnings, previous and next
  difference with the position ("3 / 16"), and a "changes only" toggle; an
  outline of headings with a change count on each; and two columns, base
  left and other right. Labels are Korean.
- **Rows:** paired blocks share a row, so each paragraph sits beside its
  counterpart. An inserted or deleted block has a hatched gap opposite it.
  A moved block is marked on both sides and links to its counterpart. Runs
  of unchanged blocks fold, and open on click or from the outline.
- **Text:** drawn from the model, not laid out as pages: heading levels,
  numbering labels, indents, bold, italic, and underline as written.
  Changed words are marked on both sides.
- **Tables:** drawn as grids with spans; changed cells are tinted, inserted
  and deleted rows and columns marked as in xldif's report.
- **Notes, headers, footers, page setup:** listed after the body, each
  change with both values.
- **Keys:** `n`/`j` and `p`/`k` step through differences, working under a
  Korean IME (xldif `ceba979`).
- **One pairing:** the report draws the pairing the comparison made and
  fetches nothing.

## Milestones

Each milestone ends with `python scripts/check.py` green: fmt, clippy
pedantic, tests, and a CLI smoke run.

- **M0 Scaffold and survey.**
  - Survey existing tools and record the result under "Build or reuse".
  - `git init`, the workspace, the copied modules with their origin,
    `AGENTS.md`, `ARCHITECTURE.md`, `README.md`, `TODO.md`, `.gitignore`
    covering `fixtures/private/`, `scripts/check.py`, and CI.
  - The fixture builder (XML parts into a minimal document) and a Word COM
    script that saves invented documents for `fixtures/word/`.
- **M1 Reader, alignment, and body text.**
  - Paragraphs and tables, tracked changes in both views, `inspect`,
    `text`, `revisions`, and `compare` over the body, JSON and
    `--format text`.
  - Done when: text parity with python-docx on every fixture and the
    private corpus; accepted and rejected text agree with Word's own
    (accept or reject all on a copy, through COM); fixtures with inserted,
    deleted, moved, and moved-and-edited paragraphs and table rows give
    exactly the expected alignment; self-compare shows nothing; swapping
    mirrors.
- **M2 The rest of the content.**
  - Footnotes, endnotes, headers, footers, text boxes, pictures, fields
    with computed results counted apart, and sections.
  - Done when: a variant fixture for each kind gives exactly the expected
    changes, and a private-corpus smoke run passes printing counts only.
- **M3 Numbering.**
  - Computed labels (abstract numbering, level overrides, restarts,
    numbering through styles, Korean number formats), heading paths, and
    renumbering counted as computed.
  - Done when: labels agree with Word's `ListFormat.ListString` on the
    Word-saved fixtures and the private corpus.
- **M4 HTML report.**
  - Done when: reports for the fixtures are checked in a browser
    (navigation, folding, tables, a long contract's responsiveness), and a
    structure test asserts no external URLs.
- **M5 Skill and release.**
  - The `docdif` agent skill with evals, the Windows x64 release workflow,
    update checks, and `docdif upgrade`.
- **After v1, in this order unless real use says otherwise:** formatting
  through the style chain (opt-in, as xldif's `--formats`), comments, a
  redline `.docx` produced by Word, then PDF.

## Risks to watch

- **Split and merged paragraphs.** One paragraph cut in two reads as a
  change plus an insertion. Decide in M1 whether a pairing of one to two is
  needed.
- **Boilerplate clauses.** Contracts repeat near-identical paragraphs
  (definitions, signature blocks); they must not pair across clauses.
- **Typed labels.** Korean contracts often type 제3조 by hand. Renumbering
  is then a real text edit on every later clause; dropping the label from
  the alignment key keeps the pairing, and reporting those edits apart is
  an open question.
- **Numbering correctness.** The largest correctness risk, as inheritance
  was for pptdif. Prove each rule on Word-saved files.
- **Tracked-change shapes.** Deleted paragraph marks, moves, revisions
  inside tables, and revisions nested in fields.
- **Long documents.** Thousands of blocks: alignment caps and the report's
  DOM size.
- **Word automation.** Protected View, modal dialogs, a document already
  open. Each failure is `word_failed` with a hint, never a hang.

## Unverified facts

A file-format fact counts as verified only after it is observed in a
Word-saved file. Verified so far: TODO.md, "Verification". Still open:

- which header and footer Word shows in a section that names none
  (Word-saved files show such a section; what Word displays there is
  taken from the specification);
- Strict Open XML namespaces in a Word-saved document;
- that Simple Markup is the view Word opens a tracked document in on the
  maintainer's installations.
