#!/usr/bin/env python3
"""Has Word write the public fixtures under fixtures/word/.

Usage:
  python -I scripts/word_fixture.py

Every word in them is invented. Word builds each document from nothing:

- `word-saved.docx`: headings, a multilevel numbered clause list in English
  and Korean, a table with a merged cell, a footnote and an endnote, a
  default and a first-page header and footer, PAGE and DATE fields, a table
  of contents, a cross-reference, and a second section in landscape.
- `word-tracked.docx`: the same document with tracked changes made on top
  of it: an inserted word, a deleted sentence, a deleted paragraph mark, a
  moved paragraph, an inserted table row, and a formatting change.

They exist because a file-format fact counts as verified only once it has
been seen in a file Word saved (PLAN.md, "Unverified facts"). The files are
committed, so this script runs only to change them. It needs Windows, Word,
and pywin32. Word stamps a document with its author and the folder it was
saved in; the script removes personal information, saves through a neutral
folder, and refuses to finish if the user's name, account, or home folder
appears anywhere in a file.
"""

from __future__ import annotations

import getpass
import io
import os
import re
import shutil
import sys
import tempfile
import zipfile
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
WD_STYLE_HEADING_1 = -2
WD_STYLE_HEADING_2 = -3
WD_STYLE_NORMAL = -1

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


def build(doc, notes: list[str]) -> None:
    """Fills an empty document."""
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
    doc.Footnotes.Add(Range=fee_sentence.Characters.Last, Text="Fees exclude tax.")
    term = doc.Paragraphs(first + 7).Range
    term.MoveEnd(1, -1)
    doc.Endnotes.Add(Range=term.Characters.Last, Text="서명일은 마지막 당사자가 서명한 날로 한다.")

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

    # A second section in landscape, broken in a paragraph of its own.
    end = add_paragraph(doc, "").Range
    end.Collapse(WD_COLLAPSE_START)
    end.InsertBreak(WD_SECTION_BREAK_NEXT_PAGE)
    doc.Sections(2).PageSetup.Orientation = WD_ORIENT_LANDSCAPE
    add_paragraph(doc, "Schedule: the volumes in scope are listed by shelf mark.")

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

    # A moved paragraph: the notice sentence moves above the term.
    try:
        source = find("서면으로 통지").Range
        target = find("1년으로 한다").Range
        source.Cut()
        target.Collapse(1)
        target.Paste()
    except Exception as e:  # noqa: BLE001
        notes.append(f"no move: {e}")

    # An inserted table row and a formatting change.
    table = doc.Tables(1)
    row = table.Rows.Add()
    row.Cells(1).Range.Text = "Labels"
    # The heading itself, not its table-of-contents entry.
    next(p for p in doc.Paragraphs if p.Range.Text == "Scope of work\r").Range.Font.Bold = True


def office_user_name() -> str:
    """The name Office signs documents and comments with."""
    import winreg

    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Office\Common\UserInfo") as key:
            return str(winreg.QueryValueEx(key, "UserName")[0])
    except OSError:
        return ""


def set_office_user_name(name: str) -> None:
    """Writes back the local name Office signs with."""
    import winreg

    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Office\Common\UserInfo") as key:
        winreg.SetValueEx(key, "UserName", 0, winreg.REG_SZ, name)


def personal_strings(user_names: list[str]) -> list[str]:
    """The names a file must not carry: the account, its home folder, the
    machine, and the names Office signs with (whole and in parts)."""
    home = Path.home()
    found = {getpass.getuser(), home.name, str(home), os.environ.get("USERDOMAIN", ""), os.environ.get("COMPUTERNAME", "")}
    # The home folder as Office may also write it: in a URL or file URI.
    found |= {home.as_posix(), quote(home.as_posix())}
    for name in user_names:
        found |= {name, *name.replace(",", " ").split()}
    # "user" as an account name would match `userId` in many files.
    return sorted(s for s in found if len(s) >= 2 and s.lower() not in {"user", "users"})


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


def leaks(label: str, data: bytes, needles: list[str]) -> list[str]:
    """Personal names in a package and in every package embedded in it, and
    any author or last editor recorded at all."""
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
                out += [f"{where} holds {n!r}" for n in needles if holds(text, n)]
            # Only the field's name is printed, never its value.
            out += [f"{where} records a {m.group(1).decode()}" for m in SIGNATURE.finditer(member)]
            out += [f"{where} records a signed-in account" for _ in PRESENCE.finditer(member)]
    return sorted(set(out))


def main() -> int:
    import win32com.client as win32

    # A neutral folder: Word records the folder a document was saved in.
    work = Path(tempfile.mkdtemp(prefix="w", dir=os.environ.get("SystemDrive", "C:") + "\\"))
    try:
        return write(win32, work)
    finally:
        shutil.rmtree(work, ignore_errors=True)


def save(app, saved: Path, tracked: bool, notes: list[str]) -> None:
    doc = app.Documents.Add()
    try:
        build(doc, notes)
        if tracked:
            # Revisions carry an author: an invented one, never the user.
            # Word signs revisions with the signed-in Office account unless
            # told to use its local user name; every setting touched is
            # restored before Word quits. Setting UserName writes the local
            # name to the registry, and Word also keeps its own copy in its
            # settings, written when it quits (observed 2026-12-07), so the
            # name is set back in Word as well as in the registry.
            word_name, local_name = app.UserName, office_user_name()
            local_info = app.Options.UseLocalUserInfo
            app.Options.UseLocalUserInfo = True
            app.UserName = "Reviewer"
            try:
                track(doc, notes)
            finally:
                app.UserName = word_name
                app.Options.UseLocalUserInfo = local_info
                set_office_user_name(local_name)
        # Removes the author and last editor, and renames most revision
        # authors to "Author" (observed 2026-12-07); the leak check below
        # decides whether anything personal is left.
        doc.RemovePersonalInformation = True
        doc.SaveAs2(str(saved), WD_FORMAT_XML_DOCUMENT)
    finally:
        # Close only the document this script made: Word runs one instance,
        # which may hold the user's own documents.
        doc.Close(WD_DO_NOT_SAVE)


def write(win32, work: Path) -> int:
    app = win32.DispatchEx("Word.Application")
    signers = [office_user_name()]
    notes: list[str] = []
    outputs = [(work / "word-saved.docx", False), (work / "word-tracked.docx", True)]
    try:
        app.Visible = False
        app.DisplayAlerts = WD_ALERTS_NONE
        signers.append(str(app.UserName))
        for saved, tracked in outputs:
            save(app, saved, tracked, notes)
    finally:
        # Quit only an instance this script alone was using.
        if app.Documents.Count == 0:
            app.Quit(WD_DO_NOT_SAVE)
    needles = personal_strings(signers)
    problems = [p for saved, _ in outputs for p in leaks(saved.name, saved.read_bytes(), needles)]
    if problems:
        print("\n".join(problems))
        print("not written: a file would carry personal information")
        return 1
    OUT.mkdir(parents=True, exist_ok=True)
    for saved, _ in outputs:
        shutil.copyfile(saved, OUT / saved.name)
        print(f"wrote {OUT / saved.name} ({saved.stat().st_size} bytes)")
    for n in notes:
        print(f"note: {n}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
