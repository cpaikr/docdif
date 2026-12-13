#!/usr/bin/env python3
"""Writes the licence notices of the crates linked into the released
docdif.exe, which the release archive carries beside it.

Usage: python scripts/notices.py OUT.txt

The crates are docdif-cli's normal dependencies for the release target, from
`cargo tree`; build scripts, procedural macros, and test dependencies
are not in the executable. Each crate's own licence files are copied, a text
several crates share only once. Fails when a crate carries no such file, so
a new dependency cannot drop out unseen. Standard library only.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = "x86_64-pc-windows-msvc"
LICENCE_FILE = re.compile(r"(un)?licen[sc]e|copying|copyright|notice", re.IGNORECASE)


def cargo(*args: str) -> str:
    return subprocess.run(
        ["cargo", *args, "--locked"], cwd=ROOT, stdout=subprocess.PIPE, check=True, encoding="utf-8"
    ).stdout


def linked_crates() -> list[dict]:
    """The third-party packages docdif-cli links, by name and version."""
    # The tree has only what the enabled features link; metadata has where
    # each crate is.
    edges = "normal,no-proc-macro"
    tree = cargo("tree", "-p", "docdif-cli", "-e", edges, "--target", TARGET, "--prefix", "none", "--format", "{p}")
    linked = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    packages = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", TARGET))["packages"]
    # A workspace member has no source.
    crates = [p for p in packages if p["source"] and (p["name"], f"v{p['version']}") in linked]
    return sorted(crates, key=lambda p: (p["name"], p["version"]))


def notices(crates: list[dict]) -> str:
    """The notices file's text; exits naming any crate without a licence."""
    users: dict[str, list[str]] = {}
    missing = []
    for crate in crates:
        name = f"{crate['name']} {crate['version']}"
        folder = Path(crate["manifest_path"]).parent
        # Vendored code (aws-lc-sys) keeps its licences in subfolders.
        files = sorted(f for f in folder.rglob("*") if LICENCE_FILE.match(f.name) and f.is_file())
        if not files:
            missing.append(name)
        for file in files:
            lines = file.read_text(encoding="utf-8").splitlines()
            named = users.setdefault("\n".join(line.rstrip() for line in lines).strip("\n"), [])
            if name not in named:
                named.append(name)
    if missing:
        sys.exit(f"no licence file in: {', '.join(missing)}")
    parts = [
        "docdif.exe contains the libraries below, each under the licence its\n"
        "authors give. Their licence texts follow, each with the libraries it\n"
        "came with.\n\n"
        + "\n".join(f"{c['name']} {c['version']}: {c['license']}" for c in crates)
    ]
    parts += [f"{', '.join(names)}\n\n{text}" for text, names in users.items()]
    return f"\n\n{'=' * 78}\n".join(parts) + "\n"


def main() -> int:
    if len(sys.argv) != 2:
        sys.exit("usage: python scripts/notices.py OUT.txt")
    crates = linked_crates()
    Path(sys.argv[1]).write_text(notices(crates), encoding="utf-8", newline="\n")
    print(f"notices of {len(crates)} crates")
    return 0


if __name__ == "__main__":
    sys.exit(main())
