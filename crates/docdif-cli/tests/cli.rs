//! The CLI as an external process: the process contract.

use std::ffi::OsStr;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use docdif_fixtures::{
    Content, RawDocument, agreement, basic, clause_lists, content, list_level, notes, numbered, numbered_document,
    paragraph, styled, table, tracked,
};
use serde_json::{Value, json};

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn docdif<I, S>(args: I) -> Run
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    // A comparison would otherwise ask GitHub for the latest release;
    // tests/release_check.rs covers that against a local origin.
    let out =
        Command::new(env!("CARGO_BIN_EXE_docdif")).args(args).env("DOCDIF_NO_UPDATE_CHECK", "1").output().unwrap();
    Run {
        code: out.status.code().unwrap(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

/// The one stdout document, checked to be a single newline-terminated JSON
/// envelope with an empty stderr.
fn envelope(run: &Run) -> Value {
    assert!(run.stderr.is_empty(), "stderr: {}", run.stderr);
    assert!(run.stdout.ends_with('\n') && run.stdout.matches('\n').count() == 1, "{}", run.stdout);
    let env: Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(env["ok"], run.code == 0);
    assert_eq!(env["metadata"]["tool"], "docdif");
    assert_eq!(env["metadata"]["contract"], "1");
    env
}

/// A successful envelope for `command`: exit 0, no error.
fn success(run: &Run, command: &str) -> Value {
    let env = envelope(run);
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert_eq!(env["command"], command);
    assert!(env["error"].is_null());
    assert!(env["warnings"].is_array());
    env
}

/// A failed envelope: exit `code`, `error.code` `error`, and no result.
fn failure(run: &Run, command: &str, code: i32, error: &str) -> Value {
    let env = envelope(run);
    assert_eq!(run.code, code, "{}", run.stdout);
    assert_eq!(env["command"], command);
    assert_eq!(env["error"]["code"], error, "{}", run.stdout);
    assert!(env["error"]["message"].as_str().is_some_and(|m| !m.is_empty()));
    assert!(env["result"].is_null());
    env
}

/// A `--format text` listing: exit 0, plain text, newline-terminated.
fn listing(run: &Run) -> &str {
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert!(run.stderr.is_empty(), "stderr: {}", run.stderr);
    assert!(run.stdout.ends_with('\n') && !run.stdout.starts_with('{'), "{}", run.stdout);
    &run.stdout
}

fn warning_codes(env: &Value) -> Vec<&str> {
    env["warnings"].as_array().unwrap().iter().map(|w| w["code"].as_str().unwrap()).collect()
}

/// An empty directory for one test's files.
fn scratch(test: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli").join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> String {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_str().unwrap().to_owned()
}

/// A ZIP holding the four members of an Office package whose main part has
/// `content_type`.
fn office_package(content_type: &str) -> Vec<u8> {
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PKG: &str = "http://schemas.openxmlformats.org/package/2006";
    let members = [
        (
            "[Content_Types].xml",
            format!(
                r#"<?xml version="1.0"?><Types xmlns="{PKG}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/main/part.xml" ContentType="{content_type}"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<?xml version="1.0"?><Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="main/part.xml"/></Relationships>"#
            ),
        ),
        ("main/part.xml", r#"<?xml version="1.0"?><root/>"#.to_owned()),
    ];
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in members {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Two invented documents with one change of each kind: a reworded clause,
/// a changed fee, a deleted clause, and an inserted one.
fn revised_pair(dir: &Path) -> (String, String) {
    let base = [
        paragraph("The courier collects parcels every morning."),
        paragraph("Deliveries reach the depot before noon on weekdays."),
        table(&[&["Route", "Stops"], &["North", "12"], &["South", "9"]]),
        paragraph("Lost parcels are reported to the dispatch office."),
    ]
    .concat();
    let other = [
        paragraph("Refrigerated goods travel in the blue van only."),
        paragraph("The courier collects parcels every morning."),
        paragraph("Deliveries reach the depot before two o'clock on weekdays."),
        table(&[&["Route", "Stops"], &["North", "14"], &["South", "9"]]),
    ]
    .concat();
    (
        write(dir, "base.docx", &RawDocument::new(&base).to_bytes()),
        write(dir, "other.docx", &RawDocument::new(&other).to_bytes()),
    )
}

fn total(counts: &Value) -> u64 {
    counts.as_object().unwrap().values().map(|v| v.as_u64().unwrap()).sum()
}

// --- M0: the envelope and invocation ---

#[test]
fn bare_docdif_prints_help() {
    let bare = docdif::<_, &str>([]);
    let help = docdif(["--help"]);
    assert_eq!(bare.code, 0);
    assert!(bare.stderr.is_empty());
    assert!(bare.stdout.starts_with("Compare Word documents"), "{}", bare.stdout);
    assert_eq!(bare.stdout, help.stdout);
}

#[test]
fn version_flag_is_plain_text() {
    let run = docdif(["--version"]);
    assert_eq!(run.code, 0);
    assert_eq!(run.stdout, format!("docdif {}\n", env!("CARGO_PKG_VERSION")));
}

#[test]
fn version_command_is_an_envelope() {
    let run = docdif(["version"]);
    let env = envelope(&run);
    assert_eq!(run.code, 0);
    assert_eq!(env["command"], "version");
    assert_eq!(env["result"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(env["warnings"], json!([]));
    assert!(env["error"].is_null());
}

#[test]
fn invalid_invocation_is_a_json_failure_with_exit_2() {
    let run = docdif(["no-such-command"]);
    let env = envelope(&run);
    assert_eq!(run.code, 2);
    assert_eq!(env["error"]["code"], "invalid_invocation");
    assert!(env["command"].as_str().is_some());
    assert!(env["error"]["hint"].as_str().unwrap().contains("docdif --help"));
}

#[test]
fn a_typo_after_an_unknown_flag_points_to_the_root_help() {
    let run = docdif(["--bogus", "no-such-command"]);
    let env = envelope(&run);
    assert_eq!(run.code, 2);
    assert_eq!(env["error"]["hint"], "run `docdif --help` for commands");
}

#[test]
fn pretty_indents_failures_too() {
    let run = docdif(["version", "--pretty", "--nope"]);
    assert_eq!(run.code, 2);
    assert!(run.stdout.starts_with("{\n  "), "{}", run.stdout);
}

#[test]
fn bad_arguments_to_a_command_exit_2_and_point_to_its_help() {
    let dir = scratch("bad_arguments");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    for args in [
        vec!["compare", doc.as_str()],
        vec!["text", doc.as_str(), "--format", "html"],
        vec!["compare", doc.as_str(), doc.as_str(), "--kind", "comment"],
        vec!["compare", doc.as_str(), doc.as_str(), "--limit", "-1"],
        vec!["inspect"],
    ] {
        let command = args[0];
        let env = failure(&docdif(&args), command, 2, "invalid_invocation");
        assert_eq!(env["error"]["hint"], format!("run `docdif {command} --help` for options and examples"), "{args:?}");
    }
}

#[test]
fn every_help_is_plain_text_with_examples() {
    for command in ["inspect", "text", "revisions", "compare", "version", "upgrade"] {
        for args in [vec![command, "--help"], vec!["help", command]] {
            let run = docdif(&args);
            assert_eq!(run.code, 0, "{args:?}");
            assert!(run.stderr.is_empty());
            assert!(run.stdout.contains(&format!("Usage: docdif {command}")), "{}", run.stdout);
            assert!(run.stdout.contains("Examples:\n"), "{}", run.stdout);
        }
    }
}

// --- inspect ---

#[test]
fn inspect_counts_structure_without_text() {
    let dir = scratch("inspect");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    let env = success(&docdif(["inspect", &doc]), "inspect");
    let r = &env["result"];
    assert_eq!(r["file"], "basic.docx");
    assert_eq!(r["format"], "docx");
    assert_eq!(r["revisions"], "accept");
    assert_eq!((r["paragraphs"].as_u64(), r["headings"].as_u64(), r["tables"].as_u64()), (Some(8), Some(4), Some(1)));
    assert_eq!(r["trackedChanges"], 0);
    assert!(r["styles"].as_array().unwrap().iter().any(|s| s["name"] == "heading 2" && s["paragraphs"] == 3));
    assert_eq!(env["warnings"], json!([]));
    assert!(!env.to_string().contains("Lantern Bindery"), "inspect prints no document text");

    let text = docdif(["inspect", &doc, "--format", "text"]);
    let text = listing(&text);
    assert!(text.lines().any(|l| l.starts_with("paragraphs") && l.ends_with(" 8")), "{text}");
    assert!(!text.contains("Lantern Bindery"));
}

#[test]
fn inspect_warns_about_tracked_changes_and_what_is_not_compared() {
    let dir = scratch("inspect_warnings");
    let doc = write(&dir, "tracked.docx", &tracked().to_bytes());
    let accepted = success(&docdif(["inspect", &doc]), "inspect");
    let rejected = success(&docdif(["inspect", &doc, "--revisions", "reject"]), "inspect");
    assert_eq!(accepted["result"]["trackedChanges"], 3);
    assert_eq!(
        (accepted["result"]["paragraphs"].as_u64(), rejected["result"]["paragraphs"].as_u64()),
        (Some(3), Some(4))
    );
    assert_eq!(rejected["result"]["revisions"], "reject");
    assert_eq!(warning_codes(&accepted), ["tracked_changes"]);

    let text = docdif(["inspect", &doc, "--format", "text"]);
    assert!(listing(&text).contains("warning tracked_changes: "), "{}", text.stdout);

    // Notes, headers, and footers are compared now; comments are not.
    let doc = write(&dir, "notes.docx", &notes().to_bytes());
    let env = success(&docdif(["inspect", &doc]), "inspect");
    assert_eq!(env["result"]["footnotes"], 1);
    assert_eq!((env["result"]["headers"].as_u64(), env["result"]["footers"].as_u64()), (Some(1), Some(1)));
    assert!(warning_codes(&env).is_empty(), "{env}");
    let comment = r#"<w:comment w:id="0" w:author="Reviewer"><w:p><w:r><w:t>Check.</w:t></w:r></w:p></w:comment>"#;
    let doc = write(&dir, "comments.docx", &RawDocument::new(&paragraph("Body")).comments(comment).to_bytes());
    let env = success(&docdif(["inspect", &doc]), "inspect");
    assert_eq!(warning_codes(&env), ["not_compared"]);
    assert!(env["warnings"][0]["message"].as_str().unwrap().contains("comments (1)"), "{env}");
}

// --- text ---

#[test]
fn text_lists_paragraphs_and_tables_with_their_headings() {
    let dir = scratch("text");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    let env = success(&docdif(["text", &doc]), "text");
    let blocks = env["result"]["blocks"].as_array().unwrap();
    assert_eq!(env["result"]["file"], "basic.docx");
    assert_eq!(blocks.len(), 9);
    assert_eq!(blocks[1]["paragraph"], 2);
    assert_eq!(blocks[1]["heading"], json!(["Service agreement"]));
    assert_eq!(blocks[1]["text"], "This agreement is between the Harbour Library and the Lantern Bindery.");
    assert_eq!(blocks[6]["table"], 1);
    assert_eq!(blocks[6]["rows"][1], json!(["Rebinding", "120"]));
    assert_eq!(blocks[8]["text"], "이 계약의 기간은 서명한 날부터 1년으로 한다.");

    let text = docdif(["text", &doc, "--format", "text"]);
    let text = listing(&text);
    assert_eq!(text.lines().count(), 11, "{text}");
    assert!(text.contains("Rebinding | 120"), "{text}");
}

#[test]
fn text_filters_by_heading_and_paragraph() {
    let dir = scratch("text_filters");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());

    // Case is ignored; the heading itself and the table under it are kept.
    let env = success(&docdif(["text", &doc, "--heading", "FEES"]), "text");
    let blocks = env["result"]["blocks"].as_array().unwrap();
    let ids: Vec<_> = blocks.iter().map(|b| (b["paragraph"].as_u64(), b["table"].as_u64())).collect();
    assert_eq!(ids, [(Some(5), None), (Some(6), None), (None, Some(1))]);

    let env = success(&docdif(["text", &doc, "--heading", "제3조"]), "text");
    assert_eq!(env["result"]["blocks"].as_array().unwrap().len(), 2);

    let env = success(&docdif(["text", &doc, "--heading", "no such heading"]), "text");
    assert_eq!(env["result"]["blocks"], json!([]));

    // A paragraph range leaves tables out.
    let env = success(&docdif(["text", &doc, "--paragraph", "5-7"]), "text");
    let paragraphs: Vec<_> =
        env["result"]["blocks"].as_array().unwrap().iter().map(|b| b["paragraph"].clone()).collect();
    assert_eq!(paragraphs, [json!(5), json!(6), json!(7)]);

    let env = success(&docdif(["text", &doc, "--paragraph", "2"]), "text");
    assert_eq!(env["result"]["blocks"].as_array().unwrap().len(), 1);

    let env = success(&docdif(["text", &doc, "--paragraph", "99"]), "text");
    assert_eq!(env["result"]["blocks"], json!([]));

    let text = docdif(["text", &doc, "--heading", "scope", "--format", "text"]);
    assert_eq!(listing(&text).lines().count(), 2, "{}", text.stdout);
}

#[test]
fn an_empty_text_selection_still_prints_a_listing() {
    let dir = scratch("text_empty");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    let text = docdif(["text", &doc, "--heading", "no such heading", "--format", "text"]);
    assert_eq!(
        listing(&text),
        "no paragraphs or tables
"
    );
}

#[test]
fn a_bad_paragraph_range_is_an_invalid_argument() {
    let dir = scratch("text_bad_range");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    for spec in ["0", "3-1", "x", "", "-3", "2-", "1-2-3"] {
        let arg = format!("--paragraph={spec}");
        let env = failure(&docdif(["text", &doc, &arg]), "text", 1, "invalid_argument");
        assert!(env["error"]["hint"].as_str().unwrap().contains("--paragraph 4-9"), "{spec}");
    }
    // The range is checked before the file is read.
    let missing = dir.join("missing.docx");
    failure(
        &docdif([OsStr::new("text"), missing.as_os_str(), OsStr::new("--paragraph=0")]),
        "text",
        1,
        "invalid_argument",
    );
}

#[test]
fn text_reads_the_view_asked_for() {
    let dir = scratch("text_view");
    let doc = write(&dir, "tracked.docx", &tracked().to_bytes());
    let accepted = success(&docdif(["text", &doc, "--paragraph", "2"]), "text");
    let rejected = success(&docdif(["text", &doc, "--paragraph", "2", "--revisions", "reject"]), "text");
    assert_eq!(accepted["result"]["blocks"][0]["text"], "The bindery repairs the damaged bindings.");
    assert_eq!(rejected["result"]["blocks"][0]["text"], "The bindery repairs the bindings. Cleaning is included.");
    assert_eq!(rejected["result"]["revisions"], "reject");
}

// --- revisions ---

#[test]
fn revisions_lists_tracked_changes_without_repeating_them_as_a_warning() {
    let dir = scratch("revisions");
    let doc = write(&dir, "tracked.docx", &tracked().to_bytes());
    let env = success(&docdif(["revisions", &doc]), "revisions");
    let r = &env["result"];
    assert_eq!(r["file"], "tracked.docx");
    assert_eq!(r["summary"], json!({"delete": 1, "insert": 1, "paragraphDelete": 1}));
    let first = &r["revisions"][0];
    assert_eq!((first["kind"].as_str(), first["author"].as_str()), (Some("insert"), Some("Reviewer")));
    assert_eq!(first["text"], "damaged ");
    assert_eq!(first["date"], "2026-01-05T09:00:00Z");
    assert_eq!(r["revisions"].as_array().unwrap().len(), 3);
    assert!(!warning_codes(&env).contains(&"tracked_changes"));

    let text = docdif(["revisions", &doc, "--format", "text"]);
    let text = listing(&text);
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(text.contains("paragraphDelete") && text.contains("\"damaged \""), "{text}");

    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    let env = success(&docdif(["revisions", &doc]), "revisions");
    assert_eq!(env["result"]["revisions"], json!([]));
}

// --- compare ---

#[test]
fn compare_reports_each_side_and_its_changes() {
    let dir = scratch("compare");
    let (base, other) = revised_pair(&dir);
    let env = success(&docdif(["compare", &base, &other]), "compare");
    let r = &env["result"];
    assert_eq!(r["format"], "docx");
    assert_eq!(
        r["base"],
        json!({"file": "base.docx", "paragraphs": 3, "tables": 1, "revisions": "accept", "trackedChanges": 0})
    );
    assert_eq!(r["other"]["file"], "other.docx");
    assert_eq!(r["fellBack"], false);
    assert_eq!(r["omitted"], json!({}));
    assert!(r.get("blocks").is_none(), "blocks are listed only with --all");
    let changes = r["changes"].as_array().unwrap();
    assert_eq!(r["listed"].as_u64(), Some(changes.len() as u64));
    assert_eq!(total(&r["summary"]["changes"]), changes.len() as u64);
    for kind in ["paragraph", "text", "table"] {
        assert!(changes.iter().any(|c| c["kind"] == kind), "no {kind} change in {changes:?}");
    }
    let reworded = changes.iter().find(|c| c["kind"] == "text").unwrap();
    assert_eq!(reworded["status"], "changed");
    assert_eq!((reworded["base"]["paragraph"].as_u64(), reworded["other"]["paragraph"].as_u64()), (Some(2), Some(3)));
    assert!(reworded["id"].as_str().is_some_and(|id| !id.is_empty()));
    assert!(reworded["marks"]["base"].as_array().is_some_and(|m| !m.is_empty()));
    assert_eq!(warning_codes(&env), Vec::<&str>::new());

    let text = docdif(["compare", &base, &other, "--format", "text"]);
    let text = listing(&text);
    assert!(text.starts_with("blocks: "), "{text}");
    assert!(text.contains("  - Deliveries reach the depot before noon on weekdays."), "{text}");
    assert!(text.contains("  + Deliveries reach the depot before two o'clock on weekdays."), "{text}");
}

#[test]
fn a_document_compared_with_itself_has_no_changes() {
    let dir = scratch("compare_same");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    let env = success(&docdif(["compare", &doc, &doc]), "compare");
    assert_eq!(env["result"]["changes"], json!([]));
    assert_eq!(env["result"]["listed"], 0);
    assert_eq!(env["result"]["summary"]["blocks"]["same"], 9);
}

#[test]
fn compare_reads_tracked_changes_as_asked() {
    let dir = scratch("compare_revisions");
    let doc = write(&dir, "tracked.docx", &tracked().to_bytes());
    let run = |extra: &[&str]| {
        let mut args = vec!["compare", doc.as_str(), doc.as_str()];
        args.extend_from_slice(extra);
        success(&docdif(&args), "compare")["result"].clone()
    };
    let sides = |r: &Value| (r["base"]["revisions"].clone(), r["other"]["revisions"].clone());

    // Both sides read alike: nothing differs.
    for extra in [&[][..], &["--revisions", "accept"], &["--revisions", "reject"]] {
        let r = run(extra);
        assert_eq!(r["changes"], json!([]), "{extra:?}");
    }
    assert_eq!(sides(&run(&["--revisions", "reject"])), (json!("reject"), json!("reject")));

    // The base read as the original, the other as Word shows it: the tracked
    // changes become differences.
    let r = run(&["--base-revisions", "reject"]);
    assert_eq!(sides(&r), (json!("reject"), json!("accept")));
    assert_eq!((r["base"]["paragraphs"].as_u64(), r["other"]["paragraphs"].as_u64()), (Some(4), Some(3)));
    assert_eq!(r["summary"]["changes"], json!({"paragraph": 1, "text": 2}));
    let deleted = r["changes"].as_array().unwrap().iter().find(|c| c["kind"] == "paragraph").unwrap();
    assert_eq!(deleted["status"], "onlyBase");

    // An override wins over --revisions, on either side.
    let r = run(&["--revisions", "reject", "--other-revisions", "accept"]);
    assert_eq!(sides(&r), (json!("reject"), json!("accept")));
    assert_eq!(r["summary"]["changes"], json!({"paragraph": 1, "text": 2}));
    let r = run(&["--revisions", "reject", "--base-revisions", "accept"]);
    assert_eq!(sides(&r), (json!("accept"), json!("reject")));
    let inserted = r["changes"].as_array().unwrap().iter().find(|c| c["kind"] == "paragraph").unwrap();
    assert_eq!(inserted["status"], "onlyOther");
}

#[test]
fn compare_warns_once_per_side_with_tracked_changes() {
    let dir = scratch("compare_warnings");
    let base = write(&dir, "basic.docx", &basic().to_bytes());
    let other = write(&dir, "tracked.docx", &tracked().to_bytes());
    let env = success(&docdif(["compare", &base, &other]), "compare");
    assert_eq!(warning_codes(&env), ["tracked_changes"]);
    assert!(env["warnings"][0]["message"].as_str().unwrap().contains("tracked.docx"));
    assert_eq!(env["warnings"][0]["side"], "other");
    let text = docdif(["compare", &base, &other, "--format", "text"]);
    assert!(listing(&text).trim_end().ends_with("read with all of them accepted"), "{}", text.stdout);
}

#[test]
fn warnings_name_the_side_of_two_inputs_with_one_file_name() {
    let dir = scratch("compare_same_name");
    let (v1, v2) = (dir.join("v1"), dir.join("v2"));
    std::fs::create_dir_all(&v1).unwrap();
    std::fs::create_dir_all(&v2).unwrap();
    let base = write(&v1, "contract.docx", &tracked().to_bytes());
    let other = write(&v2, "contract.docx", &tracked().to_bytes());
    let env = success(&docdif(["compare", &base, &other]), "compare");
    let warnings = env["warnings"].as_array().unwrap();
    let seen: Vec<(&str, &str)> =
        warnings.iter().map(|w| (w["side"].as_str().unwrap(), w["message"].as_str().unwrap())).collect();
    assert_eq!(seen.len(), 2, "{warnings:?}");
    assert_eq!(seen[0].0, "base");
    assert!(seen[0].1.starts_with("contract.docx (base) has "), "{}", seen[0].1);
    assert_eq!(seen[1].0, "other");
    assert!(seen[1].1.starts_with("contract.docx (other) has "), "{}", seen[1].1);
    // One file in two views is told apart the same way.
    let env = success(&docdif(["compare", &base, &base, "--base-revisions", "reject"]), "compare");
    let messages: Vec<&str> =
        env["warnings"].as_array().unwrap().iter().map(|w| w["message"].as_str().unwrap()).collect();
    assert!(messages[0].contains("(base)") && messages[0].ends_with("rejected"), "{messages:?}");
    assert!(messages[1].contains("(other)") && messages[1].ends_with("accepted"), "{messages:?}");
    // Different names keep their short labels.
    let renamed = write(&v2, "contract-v2.docx", &tracked().to_bytes());
    let env = success(&docdif(["compare", &base, &renamed]), "compare");
    assert!(env["warnings"][0]["message"].as_str().unwrap().starts_with("contract.docx has "), "{env}");
}

#[test]
fn kind_and_limit_say_what_they_left_out() {
    let dir = scratch("compare_kind_limit");
    let (base, other) = revised_pair(&dir);
    let compare = |extra: &[&str]| {
        let mut args = vec!["compare", base.as_str(), other.as_str()];
        args.extend_from_slice(extra);
        success(&docdif(&args), "compare")["result"].clone()
    };
    let full = compare(&[]);
    let counts = full["summary"]["changes"].clone();
    let all = total(&counts);
    assert!(all >= 3, "{counts}");
    let kinds = |r: &Value| -> Vec<String> {
        r["changes"].as_array().unwrap().iter().map(|c| c["kind"].as_str().unwrap().to_owned()).collect()
    };

    // --kind keeps only the kinds named; the summary still counts every change.
    let r = compare(&["--kind", "text"]);
    assert!(kinds(&r).iter().all(|k| k == "text") && !kinds(&r).is_empty());
    assert_eq!(r["summary"]["changes"], counts);
    assert_eq!(r["listed"].as_u64().unwrap() + total(&r["omitted"]), all);
    assert!(r["omitted"].get("text").is_none(), "{}", r["omitted"]);
    assert_eq!(r["omitted"]["table"], counts["table"]);

    let r = compare(&["--kind", "paragraph,table"]);
    assert!(kinds(&r).iter().all(|k| k == "paragraph" || k == "table"));
    assert_eq!(r["omitted"], json!({"text": counts["text"]}));
    let r = compare(&["--kind", "paragraph", "--kind", "table"]);
    assert_eq!(r["omitted"], json!({"text": counts["text"]}));

    // --limit cuts the list; 0 lists every change.
    let r = compare(&["--limit", "1"]);
    assert_eq!(r["listed"], 1);
    assert_eq!(r["changes"].as_array().unwrap().len(), 1);
    assert_eq!(total(&r["omitted"]), all - 1);
    assert_eq!(compare(&["--limit", "0"])["listed"].as_u64(), Some(all));

    let text = docdif(["compare", &base, &other, "--limit", "1", "--format", "text"]);
    assert!(listing(&text).lines().any(|l| l.starts_with("omitted: ")), "{}", text.stdout);
}

#[test]
fn all_lists_every_block_pair() {
    let dir = scratch("compare_all");
    let (base, other) = revised_pair(&dir);
    let env = success(&docdif(["compare", &base, &other, "--all", "--kind", "text"]), "compare");
    let r = &env["result"];
    let blocks = r["blocks"].as_array().unwrap();
    assert_eq!(blocks.len() as u64, total(&r["summary"]["blocks"]));
    assert!(blocks.iter().any(|b| b["status"] == "same"), "unchanged pairs are listed too");
    assert!(blocks.iter().any(|b| b["status"] == "changed"));

    // The text listing lists them too, one line per pair.
    let text = docdif(["compare", &base, &other, "--all", "--format", "text"]);
    let pairs: Vec<&str> = listing(&text).lines().filter(|l| l.starts_with("pair ")).collect();
    assert_eq!(pairs.len(), blocks.len(), "{}", text.stdout);
    assert!(pairs.contains(&"pair      same      p1 -> p2"), "{}", text.stdout);
    assert!(pairs.contains(&"pair      onlyOther - -> p1"), "{}", text.stdout);
    let text = docdif(["compare", &base, &other, "--format", "text"]);
    assert!(!listing(&text).lines().any(|l| l.starts_with("pair ")), "{}", text.stdout);
}

#[test]
fn align_position_pairs_blocks_by_index() {
    let dir = scratch("compare_align");
    let base = write(&dir, "base.docx", &RawDocument::new(&[paragraph("One."), paragraph("Two.")].concat()).to_bytes());
    let other = write(
        &dir,
        "other.docx",
        &RawDocument::new(&[paragraph("Zero."), paragraph("One."), paragraph("Two.")].concat()).to_bytes(),
    );
    let content = success(&docdif(["compare", &base, &other]), "compare");
    assert_eq!(content["result"]["summary"]["blocks"]["same"], 2);
    let position = success(&docdif(["compare", &base, &other, "--align", "position"]), "compare");
    assert_eq!(position["result"]["summary"]["blocks"]["same"], 0);
}

// --- failures ---

#[test]
fn a_missing_file_is_file_not_found() {
    let dir = scratch("missing");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    let missing = dir.join("missing.docx").to_str().unwrap().to_owned();
    for args in [
        vec!["inspect", missing.as_str()],
        vec!["text", missing.as_str()],
        vec!["revisions", missing.as_str()],
        vec!["compare", doc.as_str(), missing.as_str()],
        vec!["compare", missing.as_str(), doc.as_str()],
    ] {
        failure(&docdif(&args), args[0], 1, "file_not_found");
    }
    failure(&docdif(["inspect", dir.to_str().unwrap()]), "inspect", 1, "file_not_found");
}

#[test]
fn a_file_that_is_not_a_zip_is_an_invalid_archive() {
    let dir = scratch("not_zip");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    let junk = write(&dir, "junk.docx", b"plain text, not a package");
    failure(&docdif(["inspect", &junk]), "inspect", 1, "invalid_archive");
    failure(&docdif(["compare", &doc, &junk]), "compare", 1, "invalid_archive");
}

#[test]
fn other_office_packages_and_legacy_files_are_unsupported() {
    let dir = scratch("unsupported");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    let pptx = write(
        &dir,
        "deck.pptx",
        &office_package("application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"),
    );
    let xlsx = write(
        &dir,
        "book.xlsx",
        &office_package("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"),
    );
    let ole = write(&dir, "legacy.doc", &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0, 0, 0]);
    for (file, says) in [(&pptx, "PowerPoint"), (&xlsx, "Excel"), (&ole, "legacy")] {
        let env = failure(&docdif(["inspect", file]), "inspect", 1, "unsupported_format");
        assert!(env["error"]["message"].as_str().unwrap().contains(says), "{}", env["error"]);
        // Another Office package is not a format docdif compares, so it is
        // refused as unsupported rather than as a mismatch.
        failure(&docdif(["compare", &doc, file]), "compare", 1, "unsupported_format");
    }
}

#[test]
fn two_formats_are_a_format_mismatch() {
    let dir = scratch("mismatch");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    let pdf = write(&dir, "scan.pdf", b"%PDF-1.7\n%invented\n");
    let env = failure(&docdif(["compare", &doc, &pdf]), "compare", 1, "format_mismatch");
    assert!(env["error"]["message"].as_str().unwrap().contains("pdf"));
    failure(&docdif(["compare", &pdf, &doc]), "compare", 1, "format_mismatch");
    // A PDF alone, or two PDFs, is a format docdif does not read yet.
    failure(&docdif(["inspect", &pdf]), "inspect", 1, "unsupported_format");
    failure(&docdif(["compare", &pdf, &pdf]), "compare", 1, "unsupported_format");
}

#[test]
fn hwpx_is_told_apart_from_word_by_its_mimetype() {
    let dir = scratch("hwpx");
    let doc = write(&dir, "basic.docx", &basic().to_bytes());
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in [("mimetype", "application/hwp+zip"), ("Contents/section0.xml", "<sec/>")] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    // Named .docx, so only its content can say what it is.
    let hwpx = write(&dir, "report.docx", &zip.finish().unwrap().into_inner());
    let env = failure(&docdif(["inspect", &hwpx]), "inspect", 1, "unsupported_format");
    assert!(env["error"]["message"].as_str().unwrap().contains("hwpx"), "{}", env["error"]);
    let env = failure(&docdif(["compare", &doc, &hwpx]), "compare", 1, "format_mismatch");
    assert!(env["error"]["message"].as_str().unwrap().contains("hwpx"), "{}", env["error"]);
    failure(&docdif(["compare", &hwpx, &doc]), "compare", 1, "format_mismatch");
}

#[cfg(unix)]
#[test]
fn a_fifo_is_refused_without_waiting_for_a_writer() {
    let dir = scratch("fifo");
    let fifo = dir.join("pipe.docx");
    assert!(Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    let fifo = fifo.to_str().unwrap();
    failure(&docdif(["inspect", fifo]), "inspect", 1, "file_not_found");
}

// --- compare -o ---

#[test]
fn output_writes_the_result_and_prints_a_summary() {
    let dir = scratch("output");
    let (base, other) = revised_pair(&dir);
    let out = dir.join("result.json");
    let out_arg = out.to_str().unwrap();
    let env = success(&docdif(["compare", &base, &other, "-o", out_arg]), "compare");
    let summary = &env["result"];
    assert_eq!(summary["output"], out_arg);
    assert!(summary["summary"]["changes"].is_object());
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(written["summary"], summary["summary"]);
    assert_eq!(written["listed"], summary["listed"]);
    assert_eq!(written["base"]["file"], "base.docx");

    // An existing file is kept unless --force.
    std::fs::write(&out, "keep me").unwrap();
    failure(&docdif(["compare", &base, &other, "--output", out_arg]), "compare", 1, "output_exists");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "keep me");
    let env = success(&docdif(["compare", &base, &other, "-o", out_arg, "--force", "--format", "text"]), "compare");
    assert_eq!(env["result"]["output"], out_arg);
    let written = std::fs::read_to_string(&out).unwrap();
    assert!(written.starts_with("blocks: ") && written.ends_with('\n'), "{written}");
}

#[test]
fn an_html_report_goes_to_a_file_and_the_summary_to_stdout() {
    let dir = scratch("html");
    let (base, other) = content_pair(&dir);
    let env = failure(&docdif(["compare", &base, &other, "--format", "html"]), "compare", 1, "invalid_argument");
    assert!(env["error"]["hint"].as_str().unwrap().contains("-o report.html"), "{env}");

    let out = dir.join("report.html");
    let out_arg = out.to_str().unwrap();
    let args = ["compare", &base, &other, "--format", "html", "-o", out_arg];
    let env = success(&docdif(args), "compare");
    let listed = env["result"]["listed"].as_u64().unwrap();
    assert_eq!((env["result"]["output"].as_str(), listed), (Some(out_arg), 6));
    assert_eq!(total(&env["result"]["summary"]["changes"]), listed);
    let html = std::fs::read_to_string(&out).unwrap();
    assert!(html.starts_with("<!doctype html><html lang=\"ko\">") && html.ends_with("</html>\n"));
    assert!(html.contains("– / 6") && html.contains(">base.docx<") && html.contains(">other.docx<"));

    // An existing file is kept unless --force.
    failure(&docdif(args), "compare", 1, "output_exists");
    success(&docdif(args.iter().chain(&["--force"])), "compare");

    // --limit leaves nothing out of a report; --kind does, and it says so.
    let env = success(&docdif(args.iter().chain(&["--force", "--limit", "1"])), "compare");
    assert_eq!(env["result"]["listed"], 6);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), html);
    let env = success(&docdif(args.iter().chain(&["--force", "--kind", "note"])), "compare");
    assert_eq!(env["result"]["listed"], 1);
    assert!(std::fs::read_to_string(&out).unwrap().contains("표시하지 않은 차이: "));
}

#[test]
fn a_report_of_one_document_shows_its_warnings_and_says_nothing_changed() {
    let dir = scratch("html_same");
    let doc = write(&dir, "tracked.docx", &tracked().to_bytes());
    let out = dir.join("same.html");
    let env = success(&docdif(["compare", &doc, &doc, "--format", "html", "-o", out.to_str().unwrap()]), "compare");
    assert_eq!(env["result"]["listed"], 0);
    let html = std::fs::read_to_string(&out).unwrap();
    assert!(html.contains("차이가 없습니다.") && html.contains("<b>변경 내용 추적</b>"));
    // Only compare writes a report.
    failure(&docdif(["text", &doc, "--format", "html"]), "text", 2, "invalid_invocation");
}

#[test]
fn output_never_replaces_a_compared_document() {
    let dir = scratch("output_input");
    let (base, other) = revised_pair(&dir);
    let before = std::fs::read(&other).unwrap();
    for target in [&base, &other] {
        for force in [false, true] {
            let mut args = vec!["compare", base.as_str(), other.as_str(), "-o", target.as_str()];
            if force {
                args.push("--force");
            }
            let env = failure(&docdif(&args), "compare", 1, "output_exists");
            assert!(env["error"]["message"].as_str().unwrap().contains("compared document"), "{env}");
        }
    }
    // The same file by another spelling is still the input.
    let respelled = dir.join(".").join("other.docx");
    let run = docdif([
        OsStr::new("compare"),
        OsStr::new(&base),
        OsStr::new(&other),
        OsStr::new("-o"),
        respelled.as_os_str(),
        OsStr::new("--force"),
    ]);
    failure(&run, "compare", 1, "output_exists");
    assert_eq!(std::fs::read(&other).unwrap(), before);
}

// --- M2 kinds ---

/// The content fixture and a variant with a changed footnote, header,
/// footer, picture, text box, and second section, and a recomputed date.
fn content_pair(dir: &Path) -> (String, String) {
    let changed = Content {
        footnote: "Fees include tax.".into(),
        header: "Bindery services agreement".into(),
        footer: "Sheet ".into(),
        picture: [40, 40, 200],
        text_box: "Courier route: south gate".into(),
        date: "8 December 2026".into(),
        landscape: true,
        ..Content::default()
    };
    (
        write(dir, "base.docx", &content(&Content::default()).to_bytes()),
        write(dir, "other.docx", &content(&changed).to_bytes()),
    )
}

#[test]
fn compare_lists_notes_headers_pictures_text_boxes_and_sections() {
    let dir = scratch("compare_content");
    let (base, other) = content_pair(&dir);
    let env = success(&docdif(["compare", &base, &other]), "compare");
    let r = &env["result"];
    assert_eq!(
        r["summary"]["changes"],
        json!({"footer": 1, "header": 1, "note": 1, "picture": 1, "section": 1, "textbox": 1})
    );
    // The recomputed date is counted, not listed.
    assert_eq!(r["summary"]["computed"], 1);
    let ids: Vec<&str> = r["changes"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "body:p3:p3:i1-1",
            "body:p4:p4:x1-1",
            "note:f1:f1:note",
            "header:s1.default:s1.default:header",
            "footer:s1.default:s1.default:footer",
            "section:s2:s2:section"
        ]
    );
    let note = &r["changes"][2];
    assert_eq!(note["base"], json!({"paragraph": 2, "footnote": 1, "text": "Fees exclude tax."}));
    let header = &r["changes"][3];
    assert_eq!(header["other"], json!({"section": 1, "type": "default", "text": "Bindery services agreement"}));
    assert_eq!(r["changes"][4]["other"], json!({"section": 1, "type": "default", "text": "Sheet 1"}));
    assert!(r["changes"][0]["other"]["image"].as_str().unwrap().starts_with("fnv1a64:"));

    // --kind takes the new kinds; the rest are counted as omitted.
    let only = success(&docdif(["compare", &base, &other, "--kind", "note,header"]), "compare");
    let kinds: Vec<&str> =
        only["result"]["changes"].as_array().unwrap().iter().map(|c| c["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["note", "header"]);
    assert_eq!(only["result"]["omitted"], json!({"footer": 1, "picture": 1, "section": 1, "textbox": 1}));
    // Each new kind alone: its one change, and the rest omitted.
    let all = json!({"footer": 1, "header": 1, "note": 1, "picture": 1, "section": 1, "textbox": 1});
    for kind in ["footer", "picture", "textbox", "section"] {
        let env = success(&docdif(["compare", &base, &other, "--kind", kind]), "compare");
        let changes = env["result"]["changes"].as_array().unwrap();
        let kinds: Vec<&str> = changes.iter().map(|c| c["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, [kind]);
        let mut omitted = all.clone();
        omitted.as_object_mut().unwrap().remove(kind);
        assert_eq!(env["result"]["omitted"], omitted, "{kind}");
    }

    let text = docdif(["compare", &base, &other, "--format", "text"]);
    let text = listing(&text);
    assert!(text.lines().next().unwrap().ends_with("; 6 change(s) listed; 1 computed"), "{text}");
    for line in [
        "picture   changed   p3i1 -> p3i1  [Bindery service agreement]",
        "textbox   changed   p4x1 -> p4x1  [Bindery service agreement]",
        "note      changed   f1@p2 -> f1@p2  [Bindery service agreement]",
        "header    changed   s1.default -> s1.default",
        "section   changed   s2 -> s2",
        "  + Courier route: south gate",
    ] {
        assert!(text.lines().any(|l| l == line), "no {line:?} in {text}");
    }
}

#[test]
fn inspect_and_text_show_what_hangs_off_paragraphs() {
    let dir = scratch("inspect_content");
    let (base, _) = content_pair(&dir);
    let env = success(&docdif(["inspect", &base]), "inspect");
    let r = &env["result"];
    for (key, n) in [
        ("sections", 2),
        ("headers", 2),
        ("footers", 1),
        ("footnotes", 1),
        ("endnotes", 1),
        ("pictures", 1),
        ("textBoxes", 1),
        ("fields", 3),
        ("computedFields", 2),
    ] {
        assert_eq!(r[key], n, "{key}");
    }
    assert_eq!(env["warnings"], json!([]));

    let text = docdif(["text", &base, "--format", "text"]);
    let text = listing(&text);
    assert!(
        text.contains(
            "p3    [Normal] Each repaired volume is photographed. 
      [1 picture]
"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "p4    [Normal] The courier's route is in the box.
      [text box] Courier route: north gate
"
        ),
        "{text}"
    );
    let json = success(&docdif(["text", &base]), "text");
    let blocks = json["result"]["blocks"].as_array().unwrap();
    assert_eq!(blocks[2]["pictures"], 1);
    assert_eq!(blocks[3]["textBoxes"], json!(["Courier route: north gate"]));
}

#[test]
fn hostile_nesting_up_to_the_parsers_limit_still_gives_one_envelope() {
    let dir = scratch("hostile_nesting");
    // Just inside the parser's nesting limit: text boxes in text boxes,
    // and content controls in content controls.
    let mut boxes = paragraph("core");
    for _ in 0..62 {
        boxes = format!("<w:p><w:r><w:drawing><w:txbxContent>{boxes}</w:txbxContent></w:drawing></w:r></w:p>");
    }
    let mut controls = paragraph("core");
    for _ in 0..125 {
        controls = format!("<w:sdt><w:sdtContent>{controls}</w:sdtContent></w:sdt>");
    }
    for (name, blocks) in [("boxes.docx", boxes), ("controls.docx", controls)] {
        let path = write(&dir, name, &RawDocument::new(&blocks).to_bytes());
        let run = docdif(["compare", &path, &path]);
        let env = envelope(&run);
        assert_eq!(run.code, 0, "{name}: {}", run.stdout);
        assert_eq!(env["result"]["summary"]["changes"], json!({}), "{name}");
    }
}

#[test]
fn numbered_paragraphs_show_the_label_word_does() {
    let dir = scratch("labels");
    let doc = write(&dir, "agreement.docx", &agreement().to_bytes());
    let env = success(&docdif(["text", &doc]), "text");
    let blocks = env["result"]["blocks"].as_array().unwrap();
    // The label is apart from the text, and part of the heading paths.
    assert_eq!((&blocks[1]["label"], &blocks[1]["text"]), (&json!("제1조"), &json!("Scope")));
    assert_eq!(blocks[2]["heading"], json!(["Service agreement", "제1조 Scope"]));
    assert_eq!(blocks[2]["label"], "1.1");
    assert!(blocks[0].get("label").is_none());
    assert_eq!(blocks[7]["rows"], json!([["Rebinding", "120"], ["Cleaning", "40"]]));
    assert_eq!(blocks[7]["rowLabels"], json!([["가.", ""], ["나.", ""]]));
    assert_eq!(env["warnings"], json!([]));

    let text = docdif(["text", &doc, "--heading", "제2조", "--format", "text"]);
    assert_eq!(
        listing(&text),
        "p5    [heading 2] 제2조 Fees\n\
         p6    [Normal] 2.1 The library pays the fees below.\n\
         p7    [Normal] (a) Fees exclude tax.\n\
         t1r1   가. Rebinding | 120\n\
         t1r2   나. Cleaning | 40\n"
    );
    let env = success(&docdif(["inspect", &doc]), "inspect");
    assert_eq!(env["result"]["numbered"], 8);
}

#[test]
fn compare_lists_changed_numbering_and_counts_renumbering() {
    let dir = scratch("numbering");
    let article = styled("Heading2", "Terms");
    let clause = |level, text: &str| numbered(1, level, text);
    let (repairs, returns, pays) =
        ("The bindery repairs the bindings.", "Volumes are returned in a week.", "The library pays each invoice.");
    let save = |name: &str, blocks: &[String]| write(&dir, name, &numbered_document(&blocks.concat()).to_bytes());
    let base = save("base.docx", &[article.clone(), clause(1, repairs), clause(1, returns), clause(1, pays)]);
    let other = save(
        "other.docx",
        &[article, clause(1, "Couriers collect the crates."), clause(1, repairs), clause(1, returns), clause(2, pays)],
    );
    let env = success(&docdif(["compare", &base, &other]), "compare");
    let r = &env["result"];
    assert_eq!(r["summary"]["changes"], json!({"numbering": 1, "paragraph": 1}));
    assert_eq!(r["summary"]["computed"], 2);
    let change = &r["changes"][1];
    assert_eq!((&change["id"], &change["status"]), (&json!("body:p4:p5:numbering"), &json!("changed")));
    assert_eq!(change["heading"], json!(["제1조 Terms"]));
    assert_eq!(
        change["base"],
        json!({"paragraph": 4, "label": "1.3", "numbering": "1.3 (level 2, \"%1.%2\" decimal, decimal)", "text": pays})
    );
    assert_eq!(change["other"]["label"], "(a)");

    let text = docdif(["compare", &base, &other, "--format", "text"]);
    let text = listing(&text);
    assert!(text.contains("\n  + 1.1 Couriers collect the crates.\n"), "{text}");
    assert!(text.contains("\n  + (a) (level 3, \"(%3)\" lowerLetter): The library pays each invoice.\n"), "{text}");

    let env = success(&docdif(["compare", &base, &other, "--kind", "numbering"]), "compare");
    assert_eq!((&env["result"]["listed"], &env["result"]["omitted"]), (&json!(1), &json!({"paragraph": 1})));
}

#[test]
fn a_number_format_docdif_does_not_know_is_a_warning() {
    let dir = scratch("unknown_format");
    let lists = clause_lists().replace(&list_level(1, "decimal", "%1.%2"), &list_level(1, "hebrew1", "%2."));
    let doc = numbered_document(&numbered(1, 1, "The bindery repairs the bindings.")).numbering(&lists);
    let env = success(&docdif(["text", &write(&dir, "hebrew.docx", &doc.to_bytes())]), "text");
    assert_eq!(warning_codes(&env), ["numbering_unknown"]);
    assert!(env["warnings"][0]["message"].as_str().unwrap().contains("number format hebrew1 (1)"), "{env}");
    assert!(env["result"]["blocks"][0].get("label").is_none());
}
