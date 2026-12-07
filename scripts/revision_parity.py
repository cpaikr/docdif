#!/usr/bin/env python3
"""Tracked-change parity: docdif's accepted and rejected views agree with
Word's own Accept All and Reject All.

Usage: python -I scripts/revision_parity.py [--show] DOCDIF_EXE DOC...

For each document with tracked changes, Word (through COM) opens a copy,
accepts or rejects every change, and saves the result; docdif then lists
the body of that copy (which has no tracked changes left) and of the
original read with --revisions accept or reject. The two listings must be
equal. Needs Windows, Word, and pywin32. Without --show, output is counts
only, so the private corpus can be checked without printing names or text.
"""

from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

WD_FORMAT_XML_DOCUMENT = 12
WD_DO_NOT_SAVE = 0
WD_ALERTS_NONE = 0
MSO_AUTOMATION_SECURITY_FORCE_DISABLE = 3


def blocks(exe: str, path: Path, view: str | None) -> list | None:
    args = [exe, "text", str(path)] + (["--revisions", view] if view else [])
    proc = subprocess.run(args, capture_output=True)
    try:
        env = json.loads(proc.stdout.decode("utf-8"))
    except ValueError:
        return None
    if not env.get("ok"):
        return None
    return [["p", b["text"]] if "paragraph" in b else ["t", b["rows"]] for b in env["result"]["blocks"]]


def tracked(exe: str, path: Path) -> bool | None:
    """Whether the document has tracked changes; `None` when docdif could
    not inspect it, which is a failure, not a document to skip."""
    proc = subprocess.run([exe, "inspect", str(path)], capture_output=True)
    try:
        return json.loads(proc.stdout.decode("utf-8"))["result"]["trackedChanges"] > 0
    except (ValueError, KeyError, TypeError):
        return None


def resolved(app, source: Path, out: Path, accept: bool) -> None:
    """Has Word accept or reject every change in a copy of `source`. The
    copy opens read-only and hidden, and neither it nor the result joins
    the user's recent files."""
    doc = app.Documents.Open(
        FileName=str(source), ConfirmConversions=False, ReadOnly=True, AddToRecentFiles=False, Visible=False
    )
    try:
        if accept:
            doc.Revisions.AcceptAll()
        else:
            doc.Revisions.RejectAll()
        doc.SaveAs2(FileName=str(out), FileFormat=WD_FORMAT_XML_DOCUMENT, AddToRecentFiles=False)
    finally:
        doc.Close(WD_DO_NOT_SAVE)


def main(argv: list[str]) -> int:
    import win32com.client as win32

    show = "--show" in argv
    args = [a for a in argv if a != "--show"]
    if not args:
        print(__doc__.strip().splitlines()[3])
        return 2
    # Absolute paths: Word resolves relative ones against its own folder.
    exe, docs = str(Path(args[0]).resolve()), [Path(a).resolve() for a in args[1:]]
    found = [(path, tracked(exe, path)) for path in docs]
    unreadable = [path for path, has in found if has is None]
    for path in unreadable:
        print(f"  docdif could not inspect {path.name if show else 'a document'}")
    tracked_docs = [path for path, has in found if has]
    checked, failed = 0, len(unreadable)
    if not tracked_docs:
        print(f"  revision parity: 0 tracked document(s), {failed} could not be inspected")
        return 1 if failed else 0
    # Everything Word writes goes here, and the folder is removed at the end.
    work = Path(tempfile.mkdtemp(prefix="docdif-rev-"))
    app = None
    # DispatchEx starts a Word of this script's own, never the instance the
    # user runs, so it is quit at the end whatever happens. Its alerts and
    # macro security last only as long as it does; the user name, options,
    # and templates are never changed.
    try:
        app = win32.DispatchEx("Word.Application")
        app.DisplayAlerts = WD_ALERTS_NONE
        app.AutomationSecurity = MSO_AUTOMATION_SECURITY_FORCE_DISABLE
        for n, path in enumerate(tracked_docs):
            checked += 1
            copy = work / f"{n}{path.suffix}"
            shutil.copyfile(path, copy)
            for view in ("accept", "reject"):
                out = work / f"{n}-{view}.docx"
                resolved(app, copy, out, view == "accept")
                ours, word = blocks(exe, copy, view), blocks(exe, out, None)
                if ours is None or ours != word:
                    failed += 1
                    label = path.name if show else "a document"
                    print(f"  {label}: the {view}ed view differs from Word's")
                    if show and ours and word:
                        for k, (a, b) in enumerate(zip(ours, word)):
                            if a != b:
                                print(f"    block {k + 1}: docdif {a!r}\n             Word   {b!r}")
                                break
                        if len(ours) != len(word):
                            print(f"    docdif lists {len(ours)} blocks, Word {len(word)}")
    finally:
        if app is not None:
            close(app)
        shutil.rmtree(work, ignore_errors=True)
    print(
        f"  revision parity: {checked} tracked document(s), {failed - len(unreadable)} view(s) differ, "
        f"{len(unreadable)} could not be inspected"
    )
    return 1 if failed else 0


def close(app) -> None:
    """Closes any document still open in this script's Word without saving,
    then quits it."""
    try:
        try:
            while app.Documents.Count > 0:
                app.Documents(1).Close(WD_DO_NOT_SAVE)
        finally:
            app.Quit(WD_DO_NOT_SAVE)
    except Exception:  # noqa: BLE001 - Word already gone
        pass


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
