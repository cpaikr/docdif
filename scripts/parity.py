#!/usr/bin/env python3
"""Reader parity: docdif's body text agrees with python-docx's.

Usage: python -I scripts/parity.py [--show] DOCDIF_EXE DOC...

For each document without tracked changes, the body's paragraphs and
tables as `docdif text` lists them must equal what python-docx reads:
each body paragraph's text, and each table row's cells (a cell's text
being its paragraphs, nested tables included, joined by newlines).
Documents with tracked changes are skipped here: python-docx reads
neither view of them (scripts/revision_parity.py checks those against
Word).

Without --show, output is counts only, so the private corpus can be
checked without printing names or text.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import docx
from docx.table import Table
from docx.text.paragraph import Paragraph

# No script asks GitHub for a newer docdif.
os.environ["DOCDIF_NO_UPDATE_CHECK"] = "1"


def cell_text(cell) -> str:
    parts: list[str] = []

    def walk(container) -> None:
        for item in container.iter_inner_content():
            if isinstance(item, Paragraph):
                parts.append(item.text)
            elif isinstance(item, Table):
                for row in item.rows:
                    for tc in row._tr.tc_lst:
                        walk(type(cell)(tc, item))

    walk(cell)
    return "\n".join(parts)


def oracle(path: str) -> list:
    """The body as python-docx reads it: paragraph texts and table rows."""
    document = docx.Document(path)
    out: list = []
    for item in document.iter_inner_content():
        if isinstance(item, Paragraph):
            out.append(["p", item.text])
        else:
            rows = []
            for row in item.rows:
                # The cells as written, not repeated across their spans.
                rows.append([cell_text(type(row.cells[0])(tc, item)) for tc in row._tr.tc_lst])
            out.append(["t", rows])
    return out


def docdif_blocks(exe: str, path: str) -> tuple[list | None, int]:
    proc = subprocess.run([exe, "text", path], capture_output=True)
    try:
        env = json.loads(proc.stdout.decode("utf-8"))
    except ValueError:
        return None, 0
    if not env.get("ok"):
        return None, 0
    tracked = next((w for w in env["warnings"] if w["code"] == "tracked_changes"), None)
    blocks = [["p", b["text"]] if "paragraph" in b else ["t", b["rows"]] for b in env["result"]["blocks"]]
    return blocks, 1 if tracked else 0


def main(argv: list[str]) -> int:
    # A piped stdout otherwise takes the system code page.
    sys.stdout.reconfigure(encoding="utf-8")
    show = "--show" in argv
    args = [a for a in argv if a != "--show"]
    if not args:
        print(__doc__.strip().splitlines()[2])
        return 2
    # Absolute paths, so the script works from any directory.
    exe, docs = str(Path(args[0]).resolve()), [str(Path(a).resolve()) for a in args[1:]]
    checked = skipped = failed = 0
    for path in docs:
        ours, tracked = docdif_blocks(exe, path)
        if ours is None:
            failed += 1
            print(f"  docdif could not read {path if show else 'a document'}")
            continue
        if tracked:
            skipped += 1
            continue
        try:
            theirs = oracle(path)
        except Exception as error:  # noqa: BLE001 - python-docx refuses some packages docdif reads
            # The message may quote the path, so it is shown only with --show.
            failed += 1
            print(f"  python-docx could not read {f'{path}: {error}' if show else 'a document'}")
            continue
        checked += 1
        if ours != theirs:
            failed += 1
            if show:
                print(f"  {path}: docdif and python-docx differ")
                for k, (a, b) in enumerate(zip(ours, theirs)):
                    if a != b:
                        print(f"    block {k + 1}: docdif {a!r}\n    {' ' * len(str(k + 1))}        python-docx {b!r}")
                        break
                if len(ours) != len(theirs):
                    print(f"    docdif lists {len(ours)} blocks, python-docx {len(theirs)}")
            else:
                print("  a document differs from python-docx")
    print(f"  parity: {checked} checked, {skipped} with tracked changes skipped, {failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
