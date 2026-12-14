//! The JSON process contract (version 1), shared in shape with `dsd`,
//! `xldif`, and `pptdif`.
//!
//! Every JSON invocation prints one newline-terminated object:
//! `{ok, command, result, warnings, error, metadata}`. `ok` is true exactly
//! when the exit status is 0. `error.code` is a stable category; messages
//! and hints are for people.
//!
//! A success may also carry `advisories`: notices about docdif itself (a
//! newer release), apart from the result and its `warnings`. The key is
//! omitted when there are none, so output without advisories is unchanged.

use serde::Serialize;
use serde_json::{Value, json};

pub const CONTRACT_VERSION: &str = "1";

#[derive(Debug, Clone, Serialize)]
pub struct Warning {
    pub code: String,
    pub message: String,
    /// The input a `compare` warning is about: `base` or `other`. Absent
    /// for a warning about the comparison itself and for one-file commands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<&'static str>,
}

impl From<docdif::docx::model::Warning> for Warning {
    fn from(w: docdif::docx::model::Warning) -> Self {
        Self { code: w.code.to_owned(), message: w.message, side: None }
    }
}

/// A failed invocation.
#[derive(Debug)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
    pub hint: Option<String>,
    usage: bool,
}

impl Failure {
    /// The command failed: exit status 1.
    pub fn new(code: &'static str, message: impl Into<String>, hint: Option<String>) -> Self {
        Self { code, message: message.into(), hint, usage: false }
    }

    /// The arguments could not be parsed: exit status 2.
    pub fn usage(message: String, hint: String) -> Self {
        Self { code: "invalid_invocation", message, hint: Some(hint), usage: true }
    }

    /// A command panicked: a bug in docdif, reported like any other failure.
    pub fn internal(detail: &str) -> Self {
        Self {
            code: "internal_error",
            message: format!("docdif hit an internal error: {detail}"),
            hint: Some(
                "this is a bug in docdif, not a problem with the invocation; the message may quote document text"
                    .to_owned(),
            ),
            usage: false,
        }
    }

    pub const fn exit_code(&self) -> u8 {
        if self.usage { 2 } else { 1 }
    }
}

impl From<docdif::Error> for Failure {
    fn from(e: docdif::Error) -> Self {
        Self { code: e.code.as_str(), message: e.message, hint: e.hint, usage: false }
    }
}

pub struct Envelope(Value);

fn metadata() -> Value {
    json!({"tool": "docdif", "version": crate::VERSION, "contract": CONTRACT_VERSION})
}

impl Envelope {
    pub fn success(command: &str, result: Value, warnings: &[Warning]) -> Self {
        let mut envelope = json!({
            "ok": true,
            "command": command,
            "result": Value::Null,
            "warnings": warnings,
            "error": Value::Null,
            "metadata": metadata(),
        });
        envelope["result"] = result;
        Self(envelope)
    }

    /// Adds `advisories` when there is at least one.
    pub fn with_advisories(mut self, advisories: Vec<Value>) -> Self {
        if !advisories.is_empty() {
            self.0["advisories"] = Value::Array(advisories);
        }
        self
    }

    pub fn failure(command: &str, failure: &Failure) -> Self {
        let mut error = json!({"code": failure.code, "message": failure.message});
        if let Some(hint) = &failure.hint {
            error["hint"] = json!(hint);
        }
        Self(json!({
            "ok": false,
            "command": if command.is_empty() { Value::Null } else { json!(command) },
            "result": Value::Null,
            "warnings": [],
            "error": error,
            "metadata": metadata(),
        }))
    }

    pub fn render(&self, pretty: bool) -> String {
        let mut text = if pretty { serde_json::to_string_pretty(&self.0) } else { serde_json::to_string(&self.0) }
            .expect("JSON values always serialize");
        text.push('\n');
        text
    }
}
