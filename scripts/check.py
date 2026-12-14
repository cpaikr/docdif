#!/usr/bin/env python3
"""Repository checks: Rust format/lint/tests, a CLI smoke run of the built
executable, the agent skill against that executable's help, the licence
notices for the release archive, and the package structure of every public
fixture.

Usage: python scripts/check.py

Standard library only. When python-docx is installed (CI installs it),
the fixture check also opens each fixture with it and checks reader parity
against it (scripts/parity.py). On Windows with Word and pywin32, tracked
fixtures are also checked against Word's Accept All and Reject All
(scripts/revision_parity.py), and list labels against the ones it shows
(scripts/numbering_parity.py). When fixtures/private/ holds documents, a
smoke run reads and compares them, and their labels are checked against
Word's where Word is. Output never names private documents
or prints anything read from them: only counts, and a failing document's
index.
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import posixpath
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile
from urllib.parse import unquote
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SAVED = ROOT / "fixtures" / "word"
PRIVATE = ROOT / "fixtures" / "private"
SCRIPTS = ROOT / "scripts"
SKILL = ROOT / "skills" / "docdif"
DOCUMENT_TYPES = {
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
    "application/vnd.ms-word.document.macroEnabled.main+xml",
}
CT = "{http://schemas.openxmlformats.org/package/2006/content-types}"
RELS = "{http://schemas.openxmlformats.org/package/2006/relationships}"

errors: list[str] = []

# A comparison would otherwise ask GitHub for the latest release; the CLI's
# own tests cover that against a local origin. Every run below inherits it.
os.environ["DOCDIF_NO_UPDATE_CHECK"] = "1"
# The skill check runs `docdif upgrade`, which only a source build refuses.
for name in ("DOCDIF_ARCHIVE_TARGET", "DOCDIF_FIXTURE_ARCHIVE_TARGET"):
    os.environ.pop(name, None)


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
    upgrade = subprocess.run([str(EXE), "upgrade"], capture_output=True)
    refusal = envelope(upgrade).get("error") or {}
    if env.get("result", {}).get("installation") != "source" or refusal.get("code") != "unmanaged_installation":
        fail("smoke: a source build would replace itself")
    if len(errors) == before:
        print("ok   cli smoke")


def help_text(*command: str) -> str:
    run = subprocess.run([str(EXE), *command, "--help"], capture_output=True, text=True, encoding="utf-8")
    return run.stdout if run.returncode == 0 else ""


def code_spans(text: str) -> list[str]:
    """Inline code, with its line breaks closed up, and the lines of fenced
    code."""
    fences = re.findall(r"^```.*?\n(.*?)^```", text, re.M | re.S)
    inline = re.findall(r"`([^`]+)`", re.sub(r"^```.*?^```", "", text, flags=re.M | re.S))
    return [" ".join(span.split()) for span in inline] + [line for f in fences for line in f.splitlines()]


def bad_commands(spans: list[str]) -> list[str]:
    """The spans whose docdif command the CLI would not take. The CLI itself
    parses each: an unknown command, option, or option value is an invalid
    invocation (exit 2), while a placeholder file is only not found. An
    option must stand in its command, so that it can be checked."""
    found = []
    with tempfile.TemporaryDirectory() as empty:
        for span in spans:
            if "<" in span and span.startswith("docdif "):
                continue  # `docdif <command> --help`, a pattern
            words = shlex.split(span) if span.startswith("docdif ") else span.split()
            if words[:1] != ["docdif"]:
                if words and words[0] != "cargo" and any(re.match(r"--?[A-Za-z]", w) for w in words):
                    found.append(f"`{span}`, an option without its command")
                continue
            run = subprocess.run([str(EXE), *words[1:]], cwd=empty, capture_output=True)
            error = envelope(run).get("error") or {}
            # Naming a command alone (`docdif revisions`) leaves out its file.
            if run.returncode == 2 and not (len(words) == 2 and "required arguments" in error.get("message", "")):
                found.append(f"`{span}`: {error.get('message')}")
    return found


def known_words() -> tuple[set[str], set[str]]:
    """The stable codes and the other names docdif's output holds: those in
    its sources, outside their tests, and the words of its help."""
    codes, names = set(), set()
    for path in (ROOT / "crates").glob("docdif*/src/**/*.rs"):
        if path.is_relative_to(ROOT / "crates" / "docdif-fixtures"):
            continue
        source = path.read_text(encoding="utf-8").partition("#[cfg(test)]")[0]
        codes |= set(re.findall(r'"([a-z]+(?:_[a-z]+)+)"', source))
        # Enums and structs that serde renames.
        for style, body in re.findall(r'rename_all = "(\w+)"\)\]\n(?:pub )?(?:enum|struct) \w+ \{\n(.*?)^\}', source, re.M | re.S):
            for word in re.findall(r"^    (?:pub )?(\w+)", body, re.M):
                snake = re.sub(r"(?<!^)([A-Z])", r"_\1", word).lower()
                first, *rest = snake.split("_")
                (codes if style == "snake_case" else names).add(
                    snake if style == "snake_case" else first + "".join(w.capitalize() for w in rest)
                )
        names |= set(re.findall(r'"([a-z]+(?:[A-Z][a-z]+)*)"', source))
    for command in ((), ("inspect",), ("text",), ("revisions",), ("compare",), ("version",), ("upgrade",)):
        names |= set(re.findall(r"[A-Za-z]+", help_text(*command)))
    return codes, names | codes


def unknown_names(spans: list[str], codes: set[str], names: set[str]) -> list[str]:
    """The codes, statuses, kinds, and fields among `spans` that docdif does
    not have."""
    found = []
    for span in spans:
        if re.fullmatch(r"[a-z]+(?:_[a-z]+)+", span):
            found += [] if span in codes else [span]
        elif re.fullmatch(r"[a-z]+(?:_[a-z]+)*_\*", span):
            found += [] if any(code.startswith(span[:-1]) for code in codes) else [span]
        elif re.fullmatch(r"[a-z]+(?:[A-Z][a-z]+)*(?:\.[a-z]+(?:[A-Z][a-z]+)*)*", span) and not span.endswith((".exe", ".com")):
            found += [part for part in span.split(".") if part not in names]
    return found


def eval_facts(cases: list[dict], demo: Path) -> None:
    """Runs what each eval rests on, in a folder whose `demo` is the pair the
    evals' setup writes, and compares it with what the eval says."""
    for case in cases:
        if not case["verify"]:
            fail(f"skill: eval {case['id']} verifies nothing")
        for fact in case["verify"]:
            program, *args = shlex.split(fact["run"])
            run = subprocess.run([str(EXE), *args], cwd=demo.parent, capture_output=True)
            text = run.stdout.decode("utf-8")
            problems = [f"lacks {want}" for want in fact.get("contains", []) if want not in text]
            for path, want in fact.get("result", {}).items():
                value = envelope(run).get("result")
                for key in path.split("."):
                    value = value.get(key) if isinstance(value, dict) else None
                if value != want:
                    problems.append(f"{path} is {value}, not {want}")
            if program != "docdif" or run.returncode != 0 or not (fact.get("contains") or fact.get("result")):
                problems.append("did not run, or checks nothing")
            for problem in problems:
                fail(f"skill: eval {case['id']}: `{fact['run']}` {problem}")


OPENAI_YAML = re.compile(
    r'interface:\n  display_name: "docdif"\n  short_description: "[^"\n]+"\n'
    r'  default_prompt: "[^"\n]*\$docdif [^"\n]*"\npolicy:\n  allow_implicit_invocation: (?:true|false)\n'
)


def skill() -> None:
    """The skill's package is whole, what it names is the built
    executable's, and what its evals expect is what that prints."""
    if not EXE.is_file():
        return
    before = len(errors)
    codes, names = known_words()
    # A check that finds nothing wrong anywhere would be no check.
    wrong = ["docdif merge A B", "docdif text A --kind text", "docdif compare A B --kind texts", "docdif compare A B -x"]
    wrong += ["docdif compare A B --format pdf", "--limit 0"]
    right = ["docdif compare A B --kind text,note -o C", "docdif revisions", "docdif <command> --help", "cargo x --y"]
    if len(bad_commands(wrong)) != len(wrong) or bad_commands(right):
        fail("skill: the command check is wrong on its own cases")
    wrong = ["tracked_change", "advice_*", "onlyLeft", "paragraphMove", "summary.calculated"]
    right = ["tracked_changes", "update_check_*", "onlyOther", "paragraphInsert", "summary.computed", "no_stable_release"]
    right += ["format_mismatch", "alignment_fallback", "trackedChanges", "TEXT"]
    if unknown_names(wrong, codes, names) != [*wrong[:-1], "calculated"] or unknown_names(right, codes, names):
        fail("skill: the name check is wrong on its own cases")

    entry = (SKILL / "SKILL.md").read_text(encoding="utf-8")
    front = re.match(r"---\n(.*?)\n---\n", entry, re.S)
    fields = dict(line.split(": ", 1) for line in front.group(1).splitlines() if ": " in line) if front else {}
    if set(fields) != {"name", "description"} or fields["name"] != SKILL.name:
        fail("skill: SKILL.md's front matter is not its name and a description")
    else:
        try:
            # A double-quoted YAML scalar without escapes is a JSON string.
            description = json.loads(fields["description"])
        except ValueError:
            description = ""
        # The Agent Skills format's limit.
        if not isinstance(description, str) or not 0 < len(description) <= 1024:
            fail("skill: the description is not a quoted string of at most 1024 characters")

    pages = {SKILL / "SKILL.md": entry}
    for page in sorted((SKILL / "references").glob("*.md")):
        pages[page] = page.read_text(encoding="utf-8")
        if f"({page.relative_to(SKILL).as_posix()})" not in entry:
            fail(f"skill: SKILL.md does not link {page.name}")
    for page, text in pages.items():
        for link in re.findall(r"\]\(([^)]+)\)", text):
            if "://" not in link and not (page.parent / link).is_file():
                fail(f"skill: {page.name} links missing {link}")
        spans = code_spans(text)
        for problem in bad_commands(spans) + unknown_names(spans, codes, names):
            fail(f"skill: {page.name} names what the CLI lacks: {problem}")
    yaml = SKILL / "agents" / "openai.yaml"
    if not yaml.is_file() or not OPENAI_YAML.fullmatch(yaml.read_text(encoding="utf-8")):
        fail("skill: agents/openai.yaml is missing or not of its shape")

    kind_help = help_text("compare").partition("--kind ")[2].partition("--limit ")[0]
    kinds = set(re.findall(r"^ +- (\w+):", kind_help, re.M))
    table = re.findall(r"^\| (`.*?) \|", pages.get(SKILL / "references" / "comparing.md", ""), re.M)
    if not kinds or {k for row in table for k in re.findall(r"`(\w+)`", row)} != kinds:
        fail("skill: the kinds in comparing.md are not those of compare --kind")

    ids = []
    try:
        evals = json.loads((SKILL / "evals" / "evals.json").read_text(encoding="utf-8"))
        triggers = json.loads((SKILL / "evals" / "trigger-cases.json").read_text(encoding="utf-8"))
        ids = [case["id"] for case in evals["evals"]]
        whole = all(case[key] for case in evals["evals"] for key in ("prompt", "hard_because", "expected_output"))
        yes, no = triggers["should_trigger"], triggers["should_not_trigger"]
        if {evals["skill_name"], triggers["skill_name"]} != {SKILL.name} or not evals["setup"]:
            fail("skill: the evals do not name the skill and their setup")
        if not ids or len(set(ids)) != len(ids) or not whole or not yes or not no or len({*yes, *no}) != len(yes + no):
            fail("skill: an eval or trigger case is incomplete or repeated")
        for case in evals["evals"]:
            for problem in bad_commands(code_spans(case["expected_output"])):
                fail(f"skill: eval {case['id']} names what the CLI lacks: {problem}")
        with tempfile.TemporaryDirectory() as folder:
            demo = Path(folder, "demo")
            if write_example("write_demo", demo):
                eval_facts(evals["evals"], demo)
    except (OSError, ValueError, KeyError, TypeError) as e:
        fail(f"skill: the evals could not be read: {type(e).__name__}: {e}")
    if len(errors) == before:
        print(f"ok   skill ({len(ids)} evals)")


def licence_notices() -> None:
    """The release archive's notices can be written: every linked crate
    carries its licence."""
    with tempfile.TemporaryDirectory() as folder:
        out = Path(folder, "notices.txt")
        proc = subprocess.run([sys.executable, str(ROOT / "scripts/notices.py"), str(out)], cwd=ROOT, capture_output=True)
        if proc.returncode != 0:
            fail(f"licence notices: {proc.stderr.decode('utf-8', 'replace').strip()}")
        # One crate of the document library, one of the update check's.
        elif not all(re.search(rf"^{name} \d", out.read_text(encoding="utf-8"), re.M) for name in ("quick-xml", "ureq")):
            fail("licence notices: a linked crate is not listed")
        else:
            print("ok   licence notices")


def write_example(example: str, out: Path) -> bool:
    """Has an example of docdif-fixtures write its documents to `out`."""
    proc = subprocess.run(
        ["cargo", "run", "-q", "--locked", "-p", "docdif-fixtures", "--example", example, "--", str(out)], cwd=ROOT
    )
    if proc.returncode != 0:
        fail(f"fixtures: {example} failed")
    return proc.returncode == 0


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


def has_docx() -> bool:
    return subprocess.run([sys.executable, "-I", "-c", "import docx"], capture_output=True).returncode == 0


def fixtures() -> list[Path]:
    """The synthetic fixtures and the Word-saved ones are well-formed
    packages, and python-docx opens them when it is installed. Returns
    every fixture."""
    out = TARGET / "docdif-check-fixtures"
    shutil.rmtree(out, ignore_errors=True)
    # The demo contracts are what the skill's evals compare.
    if not all([write_example("write_fixtures", out), write_example("write_demo", out)]):
        return sorted(SAVED.glob("*.docx"))
    synthetic = sorted(p for p in out.iterdir() if p.suffix in {".docx", ".docm"})
    saved = sorted(SAVED.glob("*.docx"))
    if not synthetic:
        fail("fixtures: no synthetic fixtures were written")
    before = len(errors)
    for path in [*synthetic, *saved]:
        for problem in package_problems(path):
            fail(f"fixtures: {path.name}: {problem}")
    have_docx = has_docx()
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
    return [*synthetic, *saved]


def private_documents() -> list[Path]:
    """Documents in fixtures/private/, without Word's lock files (~$...)."""
    return sorted(p for p in PRIVATE.rglob("*.docx") if p.is_file() and not p.name.startswith("~$"))


def oracle(script: str, label: str, docs: list[Path], *, show: bool = True) -> None:
    """Runs an oracle script. `show` prints names and text, so it is for
    public fixtures only."""
    proc = subprocess.run(
        [sys.executable, "-I", str(SCRIPTS / script), *(["--show"] if show else []), str(EXE), *map(str, docs)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    lines = proc.stdout.strip().splitlines()
    if proc.returncode != 0:
        # A traceback may hold a path, so a private run's stays out.
        print(proc.stdout + (proc.stderr if show else ""), end="")
        fail(label)
    else:
        summary = lines[-1].strip().split(": ", 1)[-1] if lines else ""
        print(f"ok   {label} ({summary})")


def parity(docs: list[Path]) -> None:
    """Reader parity with python-docx, which CI installs."""
    if not EXE.is_file():
        return
    if not has_docx():
        print("note parity with python-docx skipped: python-docx is not installed")
        return
    # python-docx refuses the macro-enabled content type.
    oracle("parity.py", "parity with python-docx", [d for d in docs if d.suffix == ".docx"])


def has_word() -> bool:
    """Windows with pywin32 and a registered Word."""
    if sys.platform != "win32":
        return False
    probe = "import winreg, win32com.client; winreg.OpenKey(winreg.HKEY_CLASSES_ROOT, 'Word.Application\\\\CLSID')"
    return subprocess.run([sys.executable, "-I", "-c", probe], capture_output=True).returncode == 0


def word_parity(docs: list[Path]) -> None:
    """Accepted and rejected views, and list labels, against Word's own,
    where Word is."""
    if not EXE.is_file():
        return
    if not has_word():
        print("note revision and numbering parity with Word skipped: needs Windows, Word, and pywin32")
        return
    oracle("revision_parity.py", "revision parity with Word", docs)
    oracle("numbering_parity.py", "numbering parity with Word", docs)
    oracle_output()
    if private := private_documents():
        oracle("numbering_parity.py", "private numbering parity with Word", private, show=False)


def oracle_output() -> None:
    """The label oracle prints a name no system code page holds through a
    pipe, where Python would otherwise use that code page."""
    missing = f"{chr(0x2022)}{chr(0xB098)}.docx"
    proc = subprocess.run(
        [sys.executable, "-I", str(SCRIPTS / "numbering_parity.py"), "--show", str(EXE), missing], capture_output=True
    )
    if f"could not inspect {missing}".encode() not in proc.stdout:
        fail("oracle output is not UTF-8")


def run_json(args: list[str]) -> tuple[int, dict]:
    proc = subprocess.run([str(EXE), *args], capture_output=True)
    return proc.returncode, envelope(proc)


def no_changes(env: dict) -> bool:
    result = env.get("result") or {}
    blocks = (result.get("summary") or {}).get("blocks") or {}
    moved = sum(blocks.get(k, 0) for k in ("changed", "onlyBase", "onlyOther", "moved"))
    return result.get("changes") == [] and moved == 0


def private_smoke() -> None:
    """Every private document is inspected, compared with itself (no
    changes), and compared with the next one. Prints counts and, for a
    failure, the document's index in sorted order: never a name, path, or
    anything read from a document."""
    docs = private_documents()
    if not docs or not EXE.is_file():
        return
    passed = failed = 0
    for i, doc in enumerate(docs):
        nxt = docs[(i + 1) % len(docs)]
        problems = []
        code, env = run_json(["inspect", str(doc)])
        if code != 0 or not env.get("ok"):
            problems.append("inspect")
        code, env = run_json(["compare", str(doc), str(doc)])
        if code != 0 or not env.get("ok") or not no_changes(env):
            problems.append("self-compare")
        code, env = run_json(["compare", str(doc), str(nxt)])
        if code != 0 or not env.get("ok"):
            problems.append("compare with the next")
        if problems:
            failed += 1
            fail(f"private smoke: document {i + 1}: {', '.join(problems)}")
        else:
            passed += 1
    if not failed:
        print(f"ok   private smoke ({len(docs)} documents, {passed} passed)")
    else:
        print(f"     private smoke: {len(docs)} documents, {passed} passed, {failed} failed")


def word_fixture_helpers() -> None:
    """The Word fixture script's leak matcher, which runs only on Windows
    with Word: a name part must match as a whole word, a path anywhere."""
    sys.path.insert(0, str(ROOT / "scripts"))
    from word_fixture import holds, leaks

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
    # A leak is reported by what the name is, never by the name.
    package = io.BytesIO()
    with zipfile.ZipFile(package, "w") as z:
        z.writestr("word/document.xml", "<w:t>Alex Han</w:t>")
    found = leaks("x.docx", package.getvalue(), {"Alex Han": "user name", "Han": "user name"})
    if found != ["x.docx:word/document.xml holds the user name"]:
        wrong.append(("leak report", repr(found)))
    if wrong:
        fail(f"word fixture leak matcher: wrong on {wrong}")
    else:
        print(f"ok   word fixture leak matcher ({len(cases) + 1} cases)")


class StandInWord:
    """What word_app.finish uses of Word: open documents by full name."""

    def __init__(self, names: list[str], protected: int = 0) -> None:
        self.open, self.did = names, []
        self.Visible = False
        self.DisplayAlerts = self.AutomationSecurity = 0
        self.ProtectedViewWindows = type("Windows", (), {"Count": protected})

    @property
    def Documents(self):  # noqa: N802 - Word's name
        word = self

        class Documents:
            Count = len(word.open)

            def __call__(self, i: int):
                name = word.open[i - 1]
                close = lambda *_: word.open.remove(name)  # noqa: E731
                return type("Document", (), {"FullName": name, "Close": close})()

        return Documents()

    def Quit(self, *_) -> None:  # noqa: N802
        self.did.append("quit")


def word_app_helpers() -> None:
    """The scripts' Word closes only their own documents, and is left to
    the user, shown and with its settings back, when it holds another."""
    from word_app import finish

    with tempfile.TemporaryDirectory() as folder:
        work = Path(folder, "work")
        work.mkdir()
        ours, sibling = str(work / "0.docx"), str(Path(folder, "work-2", "a.docx"))
        before = {"DisplayAlerts": -1, "AutomationSecurity": 1}
        wrong = []
        for names, protected, kept in [
            ([ours], 0, []),
            ([], 0, []),
            ([ours, sibling], 0, [sibling]),
            (["Document1", ours], 0, ["Document1"]),
            (["https://example.com/work/a.docx"], 0, ["https://example.com/work/a.docx"]),
            ([], 1, []),
        ]:
            word = StandInWord(list(names), protected)
            with contextlib.redirect_stdout(io.StringIO()):
                quitting = finish(word, before, work)
            left = bool(kept or protected)
            session = (word.Visible, word.DisplayAlerts, word.AutomationSecurity)
            if (quitting, word.did, word.open) != (not left, [] if left else ["quit"], kept) or (
                session != ((True, -1, 1) if left else (False, 0, 0))
            ):
                wrong.append((names, protected))
    if wrong:
        fail(f"word session: wrong on {wrong}")
    else:
        print("ok   word session (6 cases)")


def main() -> int:
    # A piped stdout otherwise takes the system code page (cp949).
    sys.stdout.reconfigure(encoding="utf-8")
    run_cargo()
    cli_smoke()
    skill()
    licence_notices()
    docs = fixtures()
    parity(docs)
    word_parity(docs)
    private_smoke()
    word_fixture_helpers()
    word_app_helpers()
    if errors:
        print(f"\n{len(errors)} check(s) failed")
        return 1
    print("\nall checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
