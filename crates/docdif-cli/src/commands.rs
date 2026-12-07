//! Runs one parsed command.

use serde_json::{Value, json};

use crate::cli::Command;
use crate::envelope::{CONTRACT_VERSION, Warning};

pub enum Output {
    Json { result: Value, warnings: Vec<Warning> },
}

pub fn run(command: &Command) -> Output {
    match command {
        Command::Version => Output::Json {
            result: json!({"version": crate::VERSION, "contract": CONTRACT_VERSION}),
            warnings: Vec::new(),
        },
    }
}
