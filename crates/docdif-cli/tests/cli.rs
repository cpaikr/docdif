//! The CLI as an external process: the process contract.

use std::process::Command;

use serde_json::Value;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn docdif<const N: usize>(args: [&str; N]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_docdif")).args(args).output().unwrap();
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

#[test]
fn bare_docdif_prints_help() {
    let bare = docdif([]);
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
    assert_eq!(env["warnings"], serde_json::json!([]));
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
