#!/usr/bin/env python3
"""Has Word write the public fixtures under fixtures/word/.

Usage:
  python -I scripts/word_fixture.py [NAME...]   # every document, or those named

Every word in them is invented. Word builds each document from nothing:

- `word-saved.docx`: headings, a multilevel numbered clause list in English
  and Korean, a table with a merged cell, a footnote and an endnote, a
  default and a first-page header and footer, PAGE and DATE fields, a table
  of contents, a cross-reference, a text box anchored at the
  cross-reference's paragraph, an inline picture (a tiny PNG the script
  draws), and a second section in landscape.
- `word-tracked.docx`: the same document with tracked changes made on top
  of it: an inserted word, a deleted sentence, a deleted paragraph mark, a
  moved paragraph, an inserted table row, a formatting change, and a word
  inserted in the text box.
- `word-numbering.docx`: numbered paragraphs of every kind docdif labels.
  Articles (제1조, 1.1, 1.1.1) through the heading styles, one heading with
  its numbering removed and one empty; a list whose number formats are
  Korean, circled, and zero-padded; legal numbering; a list continued and
  restarted; a list through a paragraph style of its own; a list in table
  cells; bullets; a list another list restarts at 5 and a third letters,
  put in as XML because Word's object model writes no `w:lvlOverride`; and,
  tracked, a numbered paragraph inserted, one deleted,
  and one moved down a level.

They exist because a file-format fact counts as verified only once it has
been seen in a file Word saved (PLAN.md, "Unverified facts"). The files are
committed, so this script runs only to change them. It needs Windows, Word,
and pywin32. Word stamps a document with its author and the folder it was
saved in; the script removes personal information, saves through a neutral
folder, and refuses to finish if the user's name, account, or home folder
appears anywhere in a file.
"""

from __future__ import annotations

import csv
import getpass
import io
import os
import re
import shutil
import struct
import sys
import tempfile
import zipfile
import zlib
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "fixtures" / "word"

WD_FORMAT_XML_DOCUMENT = 12
WD_ALERTS_NONE = 0
WD_DO_NOT_SAVE = 0
WD_RDI_ALL = 99
WD_STORY_END = 6
WD_PARAGRAPH = 4
WD_LINE = 5
WD_EXTEND = 1
WD_COLLAPSE_END = 0
WD_COLLAPSE_START = 1
WD_RELOCATE_UP = 0
WD_SECTION_BREAK_NEXT_PAGE = 2
WD_ORIENT_LANDSCAPE = 1
WD_HEADER_FOOTER_PRIMARY = 1
WD_HEADER_FOOTER_FIRST_PAGE = 2
WD_FIELD_PAGE = 33
WD_FIELD_DATE = 31
WD_REF_TYPE_HEADING = 1
WD_NUMBER_FULL_CONTEXT = -4
WD_OUTLINE_NUMBER_GALLERY = 3
WD_LIST_APPLY_TO_WHOLE_LIST = 0
WD_LIST_APPLY_TO_SELECTION = 2
WD_STYLE_HEADING_1 = -2
WD_STYLE_HEADING_2 = -3
WD_STYLE_HEADING_3 = -4
WD_STYLE_NORMAL = -1
WD_STYLE_TYPE_PARAGRAPH = 1
WD_TRAILING_SPACE = 1
# WdListNumberStyle
WD_ARABIC = 0
WD_UPPER_ROMAN = 1
WD_LOWER_LETTER = 4
WD_CIRCLED = 18
WD_ARABIC_ZERO = 22
WD_BULLET = 23
WD_GANADA = 24
WD_CHOSUNG = 25
WD_HANJA_READ = 41
WD_HANJA_READ_DIGIT = 42
WD_HANGUL = 43
WD_HANJA = 44
WD_LEGAL = 253
MSO_TEXT_ORIENTATION_HORIZONTAL = 1
TEXT_BOX = "Courier route: north gate"

# The document's paragraphs, in order: (style, text). Numbered clauses are
# given apart so the list can be applied to them.
TITLE = "Bindery service agreement"
CLAUSES = [
    (0, "Scope of work"),
    (1, "The bindery repairs the bindings of the reference collection."),
    (1, "The bindery cleans each volume before it is returned."),
    (0, "Fees"),
    (1, "The library pays the fees in the table below."),
    (1, "Fees are due within thirty days of each invoice."),
    (0, "계약 기간"),
    (1, "이 계약의 기간은 서명한 날부터 1년으로 한다."),
    (1, "당사자는 30일 전에 서면으로 통지하여 계약을 해지할 수 있다."),
]
FEES = [("Item", "Fee", "Note"), ("Rebinding", "120", "per volume"), ("Cleaning", "40", "")]


def set_text(para, text: str, style: int) -> None:
    """Replaces a paragraph's text, keeping its paragraph mark, and sets its
    style with no list numbering."""
    body = para.Range
    body.MoveEnd(1, -1)
    body.Text = text
    para.Style = para.Range.Document.Styles(style)
    para.Range.ListFormat.RemoveNumbers()


def add_paragraph(doc, text: str, style: int = WD_STYLE_NORMAL):
    """Appends a paragraph and returns it."""
    doc.Content.InsertParagraphAfter()
    para = doc.Paragraphs.Last
    set_text(para, text, style)
    return para


def png(path: Path) -> None:
    """Writes a 4x4 PNG of two invented colours, for the inline picture."""

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    rows = b"".join(b"\0" + b"".join(bytes([40, 90, 160] if (x + y) % 2 else [230, 200, 60]) for x in range(4)) for y in range(4))
    header = struct.pack(">IIBBBBB", 4, 4, 8, 2, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def build(doc, notes: list[str], work: Path) -> None:
    """Fills an empty document. `work` is the neutral folder the picture is
    drawn in."""
    set_text(doc.Paragraphs(1), TITLE, WD_STYLE_HEADING_1)

    # A place for the table of contents, filled in once the headings exist.
    # A Range kept from here would grow to cover every paragraph appended
    # after it, so the paragraph is found again by index.
    add_paragraph(doc, "")

    # Numbered clauses: headings at level 1 and their sentences at level 2
    # of one multilevel list.
    first = doc.Paragraphs.Count + 1
    for level, text in CLAUSES:
        add_paragraph(doc, text, WD_STYLE_HEADING_2 if level == 0 else WD_STYLE_NORMAL)
    last = doc.Paragraphs.Count
    clauses = doc.Range(doc.Paragraphs(first).Range.Start, doc.Paragraphs(last).Range.End)
    template = doc.Application.ListGalleries(WD_OUTLINE_NUMBER_GALLERY).ListTemplates(1)
    clauses.ListFormat.ApplyListTemplate(template, False, WD_LIST_APPLY_TO_WHOLE_LIST)
    for i, (level, _) in enumerate(CLAUSES):
        doc.Paragraphs(first + i).Range.ListFormat.ListLevelNumber = level + 1

    # A footnote on the fees sentence and an endnote on the term.
    fee_sentence = doc.Paragraphs(first + 4).Range
    fee_sentence.MoveEnd(1, -1)
    # The Text argument of Add leaves the note empty (observed 2026-12-08),
    # so the text is set on the note's range.
    note = doc.Footnotes.Add(Range=fee_sentence.Characters.Last)
    note.Range.Text = "Fees exclude tax."
    term = doc.Paragraphs(first + 7).Range
    term.MoveEnd(1, -1)
    note = doc.Endnotes.Add(Range=term.Characters.Last)
    note.Range.Text = "서명일은 마지막 당사자가 서명한 날로 한다."

    # The fee table, with the last row's first two cells merged.
    p = add_paragraph(doc, "")
    table = doc.Tables.Add(p.Range, len(FEES), len(FEES[0]))
    table.Borders.Enable = True
    for r, row in enumerate(FEES, start=1):
        for c, text in enumerate(row, start=1):
            table.Cell(r, c).Range.Text = text
    table.Cell(3, 2).Merge(table.Cell(3, 3))

    # A cross-reference to the fees heading.
    p = add_paragraph(doc, "See clause ")
    at = p.Range
    at.MoveEnd(1, -1)
    at.Collapse(WD_COLLAPSE_END)
    try:
        headings = doc.GetCrossReferenceItems(WD_REF_TYPE_HEADING)
        fees = next(i for i, h in enumerate(headings, start=1) if "Fees" in h)
        at.InsertCrossReference(WD_REF_TYPE_HEADING, WD_NUMBER_FULL_CONTEXT, fees, True)
    except Exception as e:  # noqa: BLE001 - a missing feature is a note, not a failure
        notes.append(f"no cross-reference: {e}")

    # A text box anchored at the cross-reference's paragraph.
    box = doc.Shapes.AddTextbox(MSO_TEXT_ORIENTATION_HORIZONTAL, 300, 100, 160, 40, doc.Paragraphs.Last.Range)
    box.TextFrame.TextRange.Text = TEXT_BOX

    # A second section in landscape, broken in a paragraph of its own.
    end = add_paragraph(doc, "").Range
    end.Collapse(WD_COLLAPSE_START)
    end.InsertBreak(WD_SECTION_BREAK_NEXT_PAGE)
    doc.Sections(2).PageSetup.Orientation = WD_ORIENT_LANDSCAPE
    schedule = add_paragraph(doc, "Schedule: the volumes in scope are listed by shelf mark. ").Range
    # An inline picture at the end of the schedule paragraph, embedded.
    schedule.MoveEnd(1, -1)
    schedule.Collapse(WD_COLLAPSE_END)
    picture = work / "swatch.png"
    png(picture)
    doc.InlineShapes.AddPicture(str(picture), False, True, schedule)

    # Headers and footers: a distinct first page in section 1, a page
    # number and a date in the primary footer.
    s1 = doc.Sections(1)
    s1.PageSetup.DifferentFirstPageHeaderFooter = True
    s1.Headers(WD_HEADER_FOOTER_FIRST_PAGE).Range.Text = "Harbour Library"
    s1.Headers(WD_HEADER_FOOTER_PRIMARY).Range.Text = "Bindery service agreement"
    footer = s1.Footers(WD_HEADER_FOOTER_PRIMARY).Range
    footer.Text = "Page "
    footer.Collapse(WD_COLLAPSE_END)
    footer.Fields.Add(footer, WD_FIELD_PAGE)
    s1.Footers(WD_HEADER_FOOTER_FIRST_PAGE).Range.Fields.Add(
        s1.Footers(WD_HEADER_FOOTER_FIRST_PAGE).Range, WD_FIELD_DATE
    )

    toc_at = doc.Paragraphs(2).Range
    toc_at.Collapse(WD_COLLAPSE_START)
    doc.TablesOfContents.Add(toc_at, True, 1, 2)
    doc.TablesOfContents(1).Update()


def track(doc, notes: list[str]) -> None:
    """Makes tracked changes on a built document."""
    doc.TrackRevisions = True
    # A document setting, so the user's own Word options are untouched.
    doc.TrackFormatting = True
    find = lambda text: next(p for p in doc.Paragraphs if text in p.Range.Text)  # noqa: E731

    # An inserted word.
    r = find("repairs the bindings").Range
    r.Find.Execute("repairs the ")
    r.Collapse(WD_COLLAPSE_END)
    r.InsertAfter("damaged ")

    # A deleted sentence.
    r = find("cleans each volume").Range
    r.MoveEnd(1, -1)
    r.Delete()

    # A deleted paragraph mark: joins the fees sentence to the next.
    r = find("pays the fees").Range
    r.Start = r.End - 1
    r.Delete()

    # A moved paragraph: the notice sentence moves up, above the term.
    # Relocate moves it without the clipboard, which a Word started without
    # a desktop session may not reach (observed 2026-12-08), and Word
    # tracks it as a move.
    try:
        find("서면으로 통지").Range.Relocate(WD_RELOCATE_UP)
    except Exception as e:  # noqa: BLE001
        notes.append(f"no move: {e}")

    # An inserted table row and a formatting change.
    table = doc.Tables(1)
    row = table.Rows.Add()
    row.Cells(1).Range.Text = "Labels"
    # A word inserted in the text box.
    r = next(s for s in doc.Shapes if s.TextFrame.HasText).TextFrame.TextRange
    r.Find.Execute("north")
    r.Collapse(WD_COLLAPSE_START)
    r.InsertBefore("main ")
    # The heading itself, not its table-of-contents entry.
    next(p for p in doc.Paragraphs if p.Range.Text == "Scope of work\r").Range.Font.Bold = True


ARTICLES = [
    (WD_STYLE_HEADING_1, "Loans"),
    (WD_STYLE_HEADING_2, "The library lends volumes to the bindery."),
    (WD_STYLE_HEADING_2, "Each loan lasts thirty days."),
    (WD_STYLE_HEADING_3, "A loan may be renewed once."),
    (WD_STYLE_HEADING_3, ""),
    (WD_STYLE_HEADING_3, "A renewal is asked for in writing."),
    (WD_STYLE_HEADING_1, "Note to the reader"),
    (WD_STYLE_HEADING_1, "요금"),
    (WD_STYLE_HEADING_2, "요금은 매월 말에 정산한다."),
]
# One paragraph for each level of a list, and the level's format and text.
FORMATS = [
    (WD_GANADA, "%1.", "대여 목록을 확인한다."),
    (WD_CIRCLED, "%2", "서가 번호를 적는다."),
    (WD_CHOSUNG, "%3)", "겉장을 살핀다."),
    (WD_HANGUL, "(%4)", "책등을 살핀다."),
    (WD_HANJA_READ, "%5)", "면지를 살핀다."),
    (WD_HANJA_READ_DIGIT, "[%6]", "실을 살핀다."),
    (WD_HANJA, "%7.", "풀을 살핀다."),
    (WD_ARABIC_ZERO, "%8.", "Weigh the volume."),
    (WD_LOWER_LETTER, "(%9)", "Sign the list."),
]
STEPS = ["Open the crate.", "Count the volumes.", "Close the crate.", "Label the crate.", "Seal the crate."]
SHELVES = ["North shelf", "South shelf", "East shelf", "West shelf"]
CHECKS = ["Spine", "Cover", "", "Endpapers"]


# One list three `w:num`s share: the second restarts it at 5, and the third
# replaces its level with letters.
BOXES = [(1, "Tape measures"), (1, "Awls"), (2, "Needles"), (2, "Beeswax"), (1, "Bone folders"), (3, "Linen")]
WML = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
OFFICE = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PACKAGE = "http://schemas.openxmlformats.org/package/2006/relationships"


def boxes_xml() -> str:
    """`BOXES` as the flat package `Range.InsertXML` takes."""

    def part(name: str, kind: str, xml: str) -> str:
        return (
            f'<pkg:part pkg:name="{name}" pkg:contentType="application/vnd.openxmlformats-{kind}+xml">'
            f"<pkg:xmlData>{xml}</pkg:xmlData></pkg:part>"
        )

    def relationship(kind: str, target: str) -> str:
        item = f'<Relationship Id="rId1" Type="{OFFICE}/{kind}" Target="{target}"/>'
        return f'<Relationships xmlns="{PACKAGE}">{item}</Relationships>'

    def level(number_format: str) -> str:
        return (
            f'<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="{number_format}"/><w:suff w:val="space"/>'
            '<w:lvlText w:val="Box %1."/><w:lvlJc w:val="left"/></w:lvl>'
        )

    def num(number: int, override: str = "") -> str:
        override = override and f'<w:lvlOverride w:ilvl="0">{override}</w:lvlOverride>'
        return f'<w:num w:numId="{number}"><w:abstractNumId w:val="0"/>{override}</w:num>'

    lists = (
        f'<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/>{level("decimal")}</w:abstractNum>'
        + num(1)
        + num(2, '<w:startOverride w:val="5"/>')
        + num(3, level("upperLetter"))
    )
    body = "".join(
        f'<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{number}"/></w:numPr></w:pPr>'
        f"<w:r><w:t>{text}</w:t></w:r></w:p>"
        for number, text in BOXES
    )
    main = "officedocument.wordprocessingml."
    return (
        '<pkg:package xmlns:pkg="http://schemas.microsoft.com/office/2006/xmlPackage">'
        + part("/_rels/.rels", "package.relationships", relationship("officeDocument", "word/document.xml"))
        + part("/word/_rels/document.xml.rels", "package.relationships", relationship("numbering", "numbering.xml"))
        + part(
            "/word/document.xml",
            main + "document.main",
            f'<w:document xmlns:w="{WML}"><w:body>{body}</w:body></w:document>',
        )
        + part("/word/numbering.xml", main + "numbering", f'<w:numbering xmlns:w="{WML}">{lists}</w:numbering>')
        + "</pkg:package>"
    )


def list_template(doc, levels: list[tuple[int, str]], styles: list[str] | None = None):
    """A list whose levels are (number style, text), each linked to the
    paragraph style named for it."""
    template = doc.ListTemplates.Add(True)
    for i, (number_style, text) in enumerate(levels, start=1):
        level = template.ListLevels(i)
        level.NumberFormat = text
        level.NumberStyle = number_style
        level.TrailingCharacter = WD_TRAILING_SPACE
        level.StartAt = 1
        if styles:
            level.LinkedStyle = styles[i - 1]
    return template


def build_numbering(doc, notes: list[str], work: Path) -> None:
    """Fills an empty document with numbered paragraphs. Every paragraph is
    written plain before any list is applied: one added after a numbered
    one would join its list."""
    del notes, work
    set_text(doc.Paragraphs(1), "Handling of lent volumes", WD_STYLE_NORMAL)
    index: dict[str, int] = {}

    def add(text: str, style: int = WD_STYLE_NORMAL) -> int:
        add_paragraph(doc, text, style)
        index.setdefault(text, doc.Paragraphs.Count)
        return doc.Paragraphs.Count

    def span(first: int, last: int):
        return doc.Range(doc.Paragraphs(first).Range.Start, doc.Paragraphs(last).Range.End)

    articles = [add(text, style) for style, text in ARTICLES]
    formats = [add(text) for _, _, text in FORMATS]
    legal = [add(text) for text in ("Crates", "Pine crates", "Oak crates")]
    steps = [add(text) for text in STEPS]
    add("The crates leave in the order of the shelves.")
    shelves = [add(text) for text in SHELVES]
    bullets = [add(text) for text in ("Tape", "Thread")]
    holder = doc.Paragraphs(add("")).Range
    table = doc.Tables.Add(holder, 2, 2)
    table.Borders.Enable = True
    for k, text in enumerate(CHECKS):
        table.Cell(k // 2 + 1, k % 2 + 1).Range.Text = text

    list_of = lambda *levels: list_template(doc, list(levels))  # noqa: E731
    table.Range.ListFormat.ApplyListTemplate(list_of((WD_ARABIC, "%1)")), False, WD_LIST_APPLY_TO_WHOLE_LIST)
    mark = list_of((WD_BULLET, chr(0xF0B7)))
    mark.ListLevels(1).Font.Name = "Symbol"
    span(bullets[0], bullets[-1]).ListFormat.ApplyListTemplate(mark, False, WD_LIST_APPLY_TO_WHOLE_LIST)

    # A paragraph style of its own, numbered by a list linked to it.
    style = doc.Styles.Add("Shelf", WD_STYLE_TYPE_PARAGRAPH)
    style.BaseStyle = doc.Styles(WD_STYLE_NORMAL)
    for i in shelves:
        doc.Paragraphs(i).Style = style
    list_template(doc, [(WD_UPPER_ROMAN, "%1.")], ["Shelf"])

    # Steps 1 to 3, then the same list restarted.
    step = list_of((WD_ARABIC, "Step %1:"))
    span(steps[0], steps[-1]).ListFormat.ApplyListTemplate(step, False, WD_LIST_APPLY_TO_WHOLE_LIST)
    span(steps[3], steps[4]).ListFormat.ApplyListTemplate(step, False, WD_LIST_APPLY_TO_SELECTION)

    # Legal numbering: the Roman article number in decimal below it.
    box = list_of((WD_UPPER_ROMAN, "Part %1"), (WD_LEGAL, "%1.%2"))
    span(legal[0], legal[-1]).ListFormat.ApplyListTemplate(box, False, WD_LIST_APPLY_TO_WHOLE_LIST)
    for i in legal[1:]:
        doc.Paragraphs(i).Range.ListFormat.ListLevelNumber = 2

    every = list_of(*((number_style, text) for number_style, text, _ in FORMATS))
    span(formats[0], formats[-1]).ListFormat.ApplyListTemplate(every, False, WD_LIST_APPLY_TO_WHOLE_LIST)
    for level, i in enumerate(formats, start=1):
        doc.Paragraphs(i).Range.ListFormat.ListLevelNumber = level

    # Articles through the heading styles; the note's heading opts out.
    for i in articles:
        doc.Paragraphs(i).Range.ParagraphFormat.Reset()
    headings = [doc.Styles(s).NameLocal for s in (WD_STYLE_HEADING_1, WD_STYLE_HEADING_2, WD_STYLE_HEADING_3)]
    list_template(doc, [(WD_ARABIC, "제%1조"), (WD_ARABIC, "%1.%2"), (WD_ARABIC, "%1.%2.%3")], headings)
    doc.Paragraphs(index["Note to the reader"]).Range.ListFormat.RemoveNumbers()

    # Into an empty paragraph with one after it, whose mark Word may take.
    doc.Content.InsertParagraphAfter()
    doc.Content.InsertParagraphAfter()
    doc.Paragraphs(doc.Paragraphs.Count - 1).Range.InsertXML(boxes_xml())


def track_numbering(doc, notes: list[str]) -> None:
    """Tracked changes to numbered paragraphs."""
    del notes
    doc.TrackRevisions = True
    doc.TrackFormatting = True
    find = lambda text: next(p for p in doc.Paragraphs if text in p.Range.Text)  # noqa: E731
    find("Each loan lasts").Range.InsertBefore("The bindery signs for each loan.\r")
    find("Count the volumes").Range.Delete()
    find("Oak crates").Range.ListFormat.ListLevelNumber = 1


USER_INFO = r"Software\Microsoft\Office\Common\UserInfo"
USER_VALUES = ("UserName", "UserInitials")


def office_user_info() -> dict[str, tuple[object, int] | None] | None:
    """The name and initials Office signs with, as the registry holds them:
    each value with its type, or None when absent; None when the key is."""
    import winreg

    try:
        key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, USER_INFO)
    except FileNotFoundError:
        return None
    out: dict[str, tuple[object, int] | None] = {}
    with key:
        for name in USER_VALUES:
            try:
                out[name] = winreg.QueryValueEx(key, name)
            except FileNotFoundError:
                out[name] = None
    return out


def restore_office_user_info(saved: dict[str, tuple[object, int] | None] | None) -> None:
    """Puts back what `office_user_info` read: each value with its type, or
    absent, and the key itself absent when it was."""
    import winreg

    if saved is None:
        try:
            winreg.DeleteKey(winreg.HKEY_CURRENT_USER, USER_INFO)
        except FileNotFoundError:
            pass
        return
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, USER_INFO) as key:
        for name, entry in saved.items():
            if entry is None:
                try:
                    winreg.DeleteValue(key, name)
                except FileNotFoundError:
                    pass
            else:
                value, kind = entry
                winreg.SetValueEx(key, name, 0, kind, value)


def word_pids() -> set[int]:
    """The running Word processes."""
    import subprocess

    listed = subprocess.run(
        ["tasklist", "/FO", "CSV", "/NH", "/FI", "IMAGENAME eq WINWORD.EXE"],
        capture_output=True, text=True, check=False,
    ).stdout
    return {int(row[1]) for row in csv.reader(io.StringIO(listed)) if len(row) > 1 and row[1].isdigit()}


def wait_for_exit(pids: set[int], seconds: float = 60) -> set[int]:
    """Waits for processes to end, so nothing they write on quitting comes
    after what the script restores. Returns those still running when the
    wait ran out."""
    import win32api
    import win32con
    import win32event

    running: set[int] = set()
    for pid in pids:
        try:
            handle = win32api.OpenProcess(win32con.SYNCHRONIZE, False, pid)
        except Exception:  # noqa: BLE001 - it has already ended
            continue
        try:
            if win32event.WaitForSingleObject(handle, int(seconds * 1000)) != win32event.WAIT_OBJECT_0:
                running.add(pid)
        finally:
            win32api.CloseHandle(handle)
    return running


def personal_strings(user_names: list[str]) -> dict[str, str]:
    """The names a file must not carry, each with what it is: the account,
    its home folder, the machine, and the names Office signs with (whole
    and in parts)."""
    home = Path.home()
    found: dict[str, str] = {}

    def add(category: str, *names: str) -> None:
        for name in names:
            found.setdefault(name, category)

    add("account name", getpass.getuser())
    # The home folder, also as Office may write it: in a URL or file URI.
    add("home folder", home.name, str(home), home.as_posix(), quote(home.as_posix()))
    add("machine name", os.environ.get("USERDOMAIN", ""), os.environ.get("COMPUTERNAME", ""))
    for name in user_names:
        add("user name", name, *name.replace(",", " ").split())
    # "user" as an account name would match `userId` in many files.
    return {s: c for s, c in sorted(found.items()) if len(s) >= 2 and s.lower() not in {"user", "users"}}


def holds(text: str, needle: str) -> bool:
    """Whether `needle` appears in `text` as a whole word: a name part
    such as "Han" must not match inside `hAnsiTheme`. Paths (with a
    separator) match anywhere."""
    if any(c in needle for c in "\\/:"):
        return needle.lower() in text.lower()
    return re.search(rf"(?<![^\W_]){re.escape(needle)}(?![^\W_])", text, re.IGNORECASE) is not None


# Who wrote or last saved a package, in docProps/core.xml.
SIGNATURE = re.compile(rb"<(?:\w+:)?(creator|lastModifiedBy)>\s*([^<\s][^<]*)</")
# A signed-in account behind a revision author, in word/people.xml.
PRESENCE = re.compile(rb'providerId="(?!None")[^"]+"')


def leaks(label: str, data: bytes, needles: dict[str, str]) -> list[str]:
    """Personal names in a package and in every package embedded in it, and
    any author or last editor recorded at all. Only what a name is (its
    category in `needles`) is reported, never the name."""
    out = []
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        for name in z.namelist():
            member = z.read(name)
            where = f"{label}:{name}"
            if member.startswith(b"PK\x03\x04"):
                out += leaks(where, member, needles)
                continue
            for form in ("utf-8", "utf-16-le"):
                text = member.decode(form, errors="ignore")
                out += [f"{where} holds the {what}" for n, what in needles.items() if holds(text, n)]
            # Only the field's name is printed, never its value.
            out += [f"{where} records a {m.group(1).decode()}" for m in SIGNATURE.finditer(member)]
            out += [f"{where} records a signed-in account" for _ in PRESENCE.finditer(member)]
    return sorted(set(out))


def main(names: list[str]) -> int:
    import win32com.client as win32

    # A neutral folder: Word records the folder a document was saved in.
    work = Path(tempfile.mkdtemp(prefix="w", dir=os.environ.get("SystemDrive", "C:") + "\\"))
    try:
        return write(win32, work, names)
    finally:
        shutil.rmtree(work, ignore_errors=True)


# Each document's name, what fills it, and the changes tracked on top.
DOCUMENTS = {
    "word-saved.docx": (build, None),
    "word-tracked.docx": (build, track),
    "word-numbering.docx": (build_numbering, track_numbering),
}


def save(app, saved: Path, notes: list[str]) -> None:
    fill, change = DOCUMENTS[saved.name]
    doc = app.Documents.Add()
    try:
        fill(doc, notes, saved.parent)
        if change:
            # Revisions carry an author: an invented one, never the user.
            # Word signs revisions with the signed-in Office account unless
            # told to use its local user information. With that on, the
            # local name and initials are read and later set back, so Word's
            # own copy, which it writes to the registry when it quits
            # (observed 2026-12-07), is the one it started with; only then
            # is the setting restored. `write` puts the registry back as it
            # was once Word has quit.
            local_info = app.Options.UseLocalUserInfo
            app.Options.UseLocalUserInfo = True
            try:
                name, initials = app.UserName, app.UserInitials
                app.UserName = "Reviewer"
                try:
                    change(doc, notes)
                finally:
                    app.UserName = name
                    app.UserInitials = initials
            finally:
                app.Options.UseLocalUserInfo = local_info
        # Removes the author and last editor, and renames most revision
        # authors to "Author" (observed 2026-12-07); the leak check below
        # decides whether anything personal is left.
        doc.RemovePersonalInformation = True
        doc.SaveAs2(str(saved), WD_FORMAT_XML_DOCUMENT)
    finally:
        # Close only the document this script made: Word runs one instance,
        # which may hold the user's own documents.
        doc.Close(WD_DO_NOT_SAVE)


def write(win32, work: Path, names: list[str]) -> int:
    # Read before Word starts: Word writes the name it signs with to the
    # registry when it is set and again when Word quits.
    user_info = office_user_info()
    before = word_pids()
    app = win32.DispatchEx("Word.Application")
    ours = word_pids() - before
    name = (user_info or {}).get("UserName")
    signers = [str(name[0])] if name else []
    notes: list[str] = []
    outputs = [work / name for name in names or DOCUMENTS]
    still_running: set[int] = set()
    try:
        app.Visible = False
        app.DisplayAlerts = WD_ALERTS_NONE
        signers.append(str(app.UserName))
        for saved in outputs:
            save(app, saved, notes)
    finally:
        try:
            # Quit only an instance this script alone was using.
            if app.Documents.Count == 0:
                app.Quit(WD_DO_NOT_SAVE)
                del app
                still_running = wait_for_exit(ours)
        finally:
            # Restored even so: a Word still running may write its user
            # name again when it quits, which is reported below.
            restore_office_user_info(user_info)
    if still_running:
        print(
            f"Word (pid {', '.join(map(str, sorted(still_running)))}) did not exit within 60 s: "
            "the Office user name and initials were restored before it quit and may be overwritten; "
            f"check them under HKCU\\{USER_INFO} once it has quit"
        )
        return 1
    needles = personal_strings(signers)
    problems = [p for saved in outputs for p in leaks(saved.name, saved.read_bytes(), needles)]
    if problems:
        print("\n".join(problems))
        print("not written: a file would carry personal information")
        return 1
    OUT.mkdir(parents=True, exist_ok=True)
    for saved in outputs:
        shutil.copyfile(saved, OUT / saved.name)
        print(f"wrote {(OUT / saved.name).relative_to(ROOT).as_posix()} ({saved.stat().st_size} bytes)")
    for n in notes:
        print(f"note: {n}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
