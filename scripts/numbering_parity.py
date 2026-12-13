#!/usr/bin/env python3
"""List-label parity: the labels docdif computes for numbered paragraphs
(1.1, (a), 제3조) are those Word shows.

Usage: python -I scripts/numbering_parity.py [--show] DOCDIF_EXE DOC...

For each document with numbered paragraphs, Word (through COM) opens a
copy, accepts every tracked change, and gives each body paragraph's label
(Range.ListFormat.ListString), table cells included; docdif's `text` reads
the same copy. Where the document has tracked changes, the rejected view is
compared too. The labels must be the same, in the same order. Notes,
headers, footers, and text boxes are not checked here. Needs Windows, Word,
and pywin32. Without --show, output is counts only, so the private corpus
can be checked without printing names or text.

Not compared, on either side: empty table cells (Word gives a label also
for one merged into the cell above, which shows none), and a paragraph
holding only a section break (the same). A symbol font's bullet is • on
both sides.
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

# python -I leaves the script's folder off the path.
sys.path.insert(0, str(Path(__file__).resolve().parent))
from revision_parity import MSO_AUTOMATION_SECURITY_FORCE_DISABLE, WD_ALERTS_NONE, WD_DO_NOT_SAVE, close  # noqa: E402

WD_WITHIN_TABLE = 12
SECTION_BREAK = "\x0c"


def run(exe: str, *args: str) -> dict | None:
    proc = subprocess.run([exe, *args], capture_output=True)
    try:
        env = json.loads(proc.stdout.decode("utf-8"))
    except ValueError:
        return None
    return env if env.get("ok") else None


def bare(text: str) -> str:
    """Text without what Word's Range.Text writes for marks and objects."""
    return re.sub(r"[\x00-\x20/]", "", text)


def docdif_labels(env: dict) -> list[tuple[str, str]]:
    """(label, text) of each labelled paragraph."""
    out = []
    for b in env["result"]["blocks"]:
        if b.get("label"):
            out.append((b["label"], b["text"]))
        for labels, texts in zip(b.get("rowLabels", []), b.get("rows", [])):
            for label, text in zip(labels, texts):
                parts, lines = label.split("\n"), text.split("\n")
                # Paragraphs and line breaks are both newlines in a cell.
                lines = lines if len(lines) == len(parts) else [text] * len(parts)
                out += [(x, t) for x, t in zip(parts, lines) if x and bare(t)]
    return out


def word_labels(app, source: Path, accept: bool) -> list[tuple[str, str]]:
    """(label, text) of each labelled body paragraph, with every tracked
    change accepted or rejected. The copy opens read-only and hidden, is
    never saved, and does not join the user's recent files."""
    doc = app.Documents.Open(
        FileName=str(source), ConfirmConversions=False, ReadOnly=True, AddToRecentFiles=False, Visible=False
    )
    try:
        if doc.Revisions.Count:
            if accept:
                doc.Revisions.AcceptAll()
            else:
                doc.Revisions.RejectAll()
        out = []
        for p in doc.Paragraphs:
            label = p.Range.ListFormat.ListString
            if not label:
                continue
            text = p.Range.Text
            if text == SECTION_BREAK or (not bare(text) and p.Range.Information(WD_WITHIN_TABLE)):
                continue
            out.append((re.sub("[\ue000-\uf8ff]", "\u2022", label), text.rstrip("\r\x07")))
        return out
    finally:
        doc.Close(WD_DO_NOT_SAVE)


def main(argv: list[str]) -> int:
    import pywintypes
    import win32com.client as win32

    show = "--show" in argv
    args = [a for a in argv if a != "--show"]
    if not args:
        print(__doc__.strip().splitlines()[3])
        return 2
    # Absolute paths: Word resolves relative ones against its own folder.
    exe, docs = str(Path(args[0]).resolve()), [Path(a).resolve() for a in args[1:]]
    todo, unreadable = [], 0
    for path in docs:
        env = run(exe, "inspect", str(path))
        if env is None:
            unreadable += 1
            print(f"  docdif could not inspect {path.name if show else 'a document'}")
            continue
        tracked = env["result"]["trackedChanges"] > 0
        if env["result"]["numbered"] or tracked:
            todo.append((path, ["accept", "reject"] if tracked else ["accept"]))
    views = differing = unknown = unopened = labels = 0
    # Everything opened is a copy here, and the folder is removed at the end.
    work = Path(tempfile.mkdtemp(prefix="docdif-num-"))
    app = None
    # A Word of this script's own, as in revision_parity.py.
    try:
        if todo:
            app = win32.DispatchEx("Word.Application")
            app.DisplayAlerts = WD_ALERTS_NONE
            app.AutomationSecurity = MSO_AUTOMATION_SECURITY_FORCE_DISABLE
        for n, (path, wanted) in enumerate(todo):
            copy = work / f"{n}{path.suffix}"
            shutil.copyfile(path, copy)
            for view in wanted:
                env = run(exe, "text", str(copy), "--revisions", view)
                label = path.name if show else "a document"
                if env and any(w["code"] == "numbering_unknown" for w in env["warnings"]):
                    # docdif says so itself: not a wrong label.
                    unknown += 1
                    print(f"  {label}: the {view}ed view has labels docdif does not know")
                    continue
                try:
                    word = word_labels(app, copy, view == "accept")
                except pywintypes.com_error as e:
                    unopened += 1
                    print(f"  {label}: Word could not read it{f': {e.excepinfo and e.excepinfo[2]}' if show else ''}")
                    break
                ours = docdif_labels(env) if env else []
                views += 1
                labels += len(word)
                if env is None or [x for x, _ in ours] != [x for x, _ in word]:
                    differing += 1
                    print(f"  {label}: the labels of the {view}ed view differ from Word's")
                    if show:
                        k = next((k for k, (a, b) in enumerate(zip(ours, word)) if a[0] != b[0]), min(len(ours), len(word)))
                        print(f"    label {k + 1}: docdif {ours[k:k + 1]!r}\n             Word   {word[k:k + 1]!r}")
                        print(f"    docdif shows {len(ours)} labels, Word {len(word)}")
    finally:
        if app is not None:
            close(app)
        shutil.rmtree(work, ignore_errors=True)
    print(
        f"  numbering parity: {len(todo)} document(s), {views} view(s), {labels} label(s); {differing} view(s) differ, "
        f"{unknown} view(s) with unknown formats, {unreadable + unopened} document(s) could not be read"
    )
    return 1 if differing or unreadable or unopened else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
