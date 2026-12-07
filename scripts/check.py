#!/usr/bin/env python3
"""Repository checks: Rust format/lint/tests, a CLI smoke run of the built
executable, and the package structure of every public fixture.

Usage: python scripts/check.py

Standard library only. When python-docx is installed, the fixture check
also opens each fixture with it; M1 makes python-docx required, as the
oracle for reader parity. Output never names private documents or prints
their contents.
"""

from __future__ import annotations

import json
import posixpath
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET
import zipfile
from urllib.parse import unquote
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SAVED = ROOT / "fixtures" / "word"
DOCUMENT_TYPES = {
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
    "application/vnd.ms-word.document.macroEnabled.main+xml",
}
CT = "{http://schemas.openxmlformats.org/package/2006/content-types}"
RELS = "{http://schemas.openxmlformats.org/package/2006/relationships}"

errors: list[str] = []


def fail(msg: str) -> None:
    errors.append(msg)
    print(f"FAIL {msg}")


def run_cargo() -> None:
    for args in (
        ["fmt", "--all", "--check"],
        ["clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings"],
        ["test", "--workspace", "--locked"],
    ):
        proc = subprocess.run(["cargo", *args], cwd=ROOT)
        if proc.returncode != 0:
            fail(f"cargo {args[0]}")
        else:
            print(f"ok   cargo {args[0]}")


def target_dir() -> Path:
    """Cargo's target directory, honoring CARGO_TARGET_DIR."""
    proc = subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps"], cwd=ROOT, capture_output=True)
    return Path(json.loads(proc.stdout)["target_directory"]) if proc.returncode == 0 else ROOT / "target"


TARGET = target_dir()
EXE = TARGET / "debug" / ("docdif.exe" if sys.platform == "win32" else "docdif")


def envelope(proc: subprocess.CompletedProcess[bytes]) -> dict:
    try:
        return json.loads(proc.stdout.decode("utf-8"))
    except ValueError:
        return {}


def cli_smoke() -> None:
    """The built executable honors the process contract outside the test harness."""
    if not EXE.is_file():
        fail(f"{EXE} is missing; cargo test builds it")
        return
    before = len(errors)
    help_run = subprocess.run([str(EXE)], capture_output=True)
    if help_run.returncode != 0 or help_run.stderr or not help_run.stdout.startswith(b"Compare Word documents"):
        fail("smoke: bare docdif does not print help")
    bad = subprocess.run([str(EXE), "no-such-command"], capture_output=True)
    if bad.returncode != 2 or bad.stderr or envelope(bad).get("error", {}).get("code") != "invalid_invocation":
        fail("smoke: invalid invocation is not a JSON failure with exit 2")
    version = subprocess.run([str(EXE), "version"], capture_output=True)
    env = envelope(version)
    if version.returncode != 0 or not env.get("ok") or env.get("metadata", {}).get("tool") != "docdif":
        fail("smoke: docdif version is not a JSON success")
    if len(errors) == before:
        print("ok   cli smoke")


def package_problems(path: Path) -> list[str]:
    """Structural problems in one package: every XML part well-formed, every
    part with a content type, the main part a Word document, and every
    internal relationship pointing at a member."""
    problems = []
    with zipfile.ZipFile(path) as z:
        names = set(z.namelist())
        for name in sorted(n for n in names if n.endswith((".xml", ".rels"))):
            try:
                ET.fromstring(z.read(name))
            except ET.ParseError as e:
                problems.append(f"{name} is not well-formed: {e}")
        if "[Content_Types].xml" not in names:
            return [*problems, "no [Content_Types].xml"]
        types = ET.fromstring(z.read("[Content_Types].xml"))
        defaults = {d.get("Extension", "").lower() for d in types.iter(f"{CT}Default")}
        # Part names compare case-insensitively (OPC).
        overrides = {o.get("PartName", "").lstrip("/").lower(): o.get("ContentType") for o in types.iter(f"{CT}Override")}
        lower_names = {n.lower() for n in names}
        for name in names:
            if not name.endswith("/") and name.lower() not in overrides and name.rsplit(".", 1)[-1].lower() not in defaults:
                problems.append(f"{name} has no content type")
        if overrides.get("word/document.xml") not in DOCUMENT_TYPES:
            problems.append("word/document.xml is not a Word main part")
        for rels in sorted(n for n in names if n.endswith(".rels")):
            source_dir = posixpath.dirname(posixpath.dirname(rels))
            for rel in ET.fromstring(z.read(rels)).iter(f"{RELS}Relationship"):
                if rel.get("TargetMode") == "External":
                    continue
                target = unquote(rel.get("Target", ""))
                resolved = target.lstrip("/") if target.startswith("/") else posixpath.normpath(posixpath.join(source_dir, target))
                if resolved.lower() not in lower_names:
                    problems.append(f"{rels} points at missing {resolved}")
    return problems


def fixtures() -> None:
    """The synthetic fixtures and the Word-saved ones are well-formed
    packages, and python-docx opens them when it is installed."""
    out = TARGET / "docdif-check-fixtures"
    shutil.rmtree(out, ignore_errors=True)
    proc = subprocess.run(
        ["cargo", "run", "-q", "--locked", "-p", "docdif-fixtures", "--example", "write_fixtures", "--", str(out)],
        cwd=ROOT,
    )
    if proc.returncode != 0:
        fail("fixtures: writing the synthetic fixtures failed")
        return
    synthetic = sorted(p for p in out.iterdir() if p.suffix in {".docx", ".docm"})
    saved = sorted(SAVED.glob("*.docx"))
    if not synthetic:
        fail("fixtures: no synthetic fixtures were written")
    before = len(errors)
    for path in [*synthetic, *saved]:
        for problem in package_problems(path):
            fail(f"fixtures: {path.name}: {problem}")
    have_docx = subprocess.run([sys.executable, "-I", "-c", "import docx"], capture_output=True).returncode == 0
    if have_docx:
        # python-docx refuses the macro-enabled content type; .docm is read
        # by docdif alone.
        opened = [str(p) for p in [*synthetic, *saved] if p.suffix == ".docx"]
        probe = "import sys, docx\nfor p in sys.argv[1:]: docx.Document(p)"
        if subprocess.run([sys.executable, "-I", "-c", probe, *opened]).returncode != 0:
            fail("fixtures: python-docx could not open a fixture")
    if len(errors) == before:
        note = "" if have_docx else "; python-docx not installed, so not opened with it"
        print(f"ok   fixtures ({len(synthetic)} synthetic, {len(saved)} Word-saved{note})")


def word_fixture_helpers() -> None:
    """The Word fixture script's leak matcher, which runs only on Windows
    with Word: a name part must match as a whole word, a path anywhere."""
    sys.path.insert(0, str(ROOT / "scripts"))
    from word_fixture import holds

    cases = [
        ('<w:rFonts w:hAnsiTheme="minorHAnsi"/>', "Han", False),
        ("<w:rPrChange/>", "Han", False),
        ("<dc:creator>Alex Han</dc:creator>", "Han", True),
        ('<w:ins w:author="Alex Han">', "Alex Han", True),
        ("by 가나 on", "가나", True),
        ("가나다", "가나", False),
        ("x C:" + chr(92) + "Users" + chr(92) + "bob" + chr(92) + "a", "C:" + chr(92) + "Users" + chr(92) + "bob", True),
        ("C:/Users/bob/a", "C:/Users/bob", True),
    ]
    wrong = [(text, needle) for text, needle, want in cases if holds(text, needle) != want]
    if wrong:
        fail(f"word fixture leak matcher: wrong on {wrong}")
    else:
        print(f"ok   word fixture leak matcher ({len(cases)} cases)")


def main() -> int:
    run_cargo()
    cli_smoke()
    fixtures()
    word_fixture_helpers()
    if errors:
        print(f"\n{len(errors)} check(s) failed")
        return 1
    print("\nall checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
