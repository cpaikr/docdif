"""A Word for the scripts that need one, started and ended without touching
what the user has open.

`DispatchEx` starts a Word of the script's own, but Windows may hand that
Word any document the user opens while it runs. So only documents in the
script's work folder are ever closed, and a Word holding anything else is
shown to the user and left running.
"""

from __future__ import annotations

import os
import sys
from pathlib import Path

WD_DO_NOT_SAVE = 0
WD_ALERTS_NONE = 0
MSO_AUTOMATION_SECURITY_FORCE_DISABLE = 3
# What a script changes for its run, and puts back in a Word it leaves.
SESSION = {"DisplayAlerts": WD_ALERTS_NONE, "AutomationSecurity": MSO_AUTOMATION_SECURITY_FORCE_DISABLE}


def utf8_output() -> None:
    """Prints any text: a piped stdout otherwise takes the system code page
    (cp949), which lacks many labels."""
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")


def start(win32) -> tuple[object, dict[str, int]]:
    """A hidden Word without alerts or macros, and the settings it had. Both
    last only as long as it does; no user name, option, or template is
    changed."""
    app = win32.DispatchEx("Word.Application")
    before = {}
    try:
        for name, value in SESSION.items():
            before[name] = getattr(app, name)
            setattr(app, name, value)
    except BaseException:
        finish(app, before, None)
        raise
    return app, before


def inside(name: str, folder: Path) -> bool:
    """Whether a document's full name is a file under `folder`. One never
    saved has no folder, and one in the cloud has a URL."""
    if "://" in name or not os.path.isabs(name):
        return False
    path, root = (os.path.normcase(os.path.realpath(p)) for p in (name, folder))
    return path.startswith(root + os.sep)


def finish(app, before: dict[str, int], work: Path | None) -> bool:
    """Closes the documents of `work` without saving and quits Word. If it
    holds any other document, puts the settings in `before` back, shows
    Word, and leaves it running. Returns whether Word was told to quit."""
    try:
        docs = [app.Documents(i) for i in range(app.Documents.Count, 0, -1)]
        for doc in docs:
            if work is not None and inside(str(doc.FullName), work):
                doc.Close(WD_DO_NOT_SAVE)
        # A download the user opens waits in a protected window, which is
        # not among the documents.
        if app.Documents.Count == 0 and app.ProtectedViewWindows.Count == 0:
            app.Quit(WD_DO_NOT_SAVE)
            return True
    except Exception:  # noqa: BLE001 - Word is gone or busy: never force it
        pass
    try:
        app.Visible = True
        for name, value in before.items():
            setattr(app, name, value)
        print("note: Word was left running: it may hold a document this script did not open")
    except Exception:  # noqa: BLE001 - Word already gone
        pass
    return False
