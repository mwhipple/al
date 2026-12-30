//! Cucumber harness for the `al` specifications.
//!
//! Feature files live in `tests/features`. This target is declared with
//! `harness = false` so that Cucumber, rather than libtest, drives execution
//! and reports an outcome per scenario.

mod steps;

use std::path::PathBuf;

use oi_kit_providers::conversation::message::Message;

/// Carry the state a scenario builds up between its steps.
#[derive(Debug, Default, cucumber::World)]
struct World {
    text: Option<String>,
    text_estimate: Option<usize>,
    messages: Vec<Message>,
    chat_estimate_without_system: Option<usize>,
    chat_estimate_with_system: Option<usize>,
    /// The `CARGO_HOME` a scenario has arranged for a script under specification.
    cargo_home: Option<PathBuf>,
    /// Every script invocation a scenario has made, in the order they were made.
    scripts: Vec<ScriptOutcome>,
    /// The C program a scenario has arranged for the check under specification.
    check_program: Option<PathBuf>,
    /// The harness root a scenario has arranged for the runner under specification.
    harness_root: Option<PathBuf>,
    /// The name of the case in that harness root.
    harness_case: Option<String>,
    /// The results the checks a scenario has installed are to report.
    check_results: Vec<i64>,
}

/// The result of one invocation of a script under specification.
#[derive(Debug)]
struct ScriptOutcome {
    stdout: String,
    stderr: String,
    success: bool,
}

#[tokio::main]
async fn main() {
    use cucumber::World as _;

    World::run("tests/features").await;
}
