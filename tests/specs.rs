//! Cucumber harness for the `al` specifications.
//!
//! Feature files live in `tests/features`. This target is declared with
//! `harness = false` so that Cucumber, rather than libtest, drives execution
//! and reports an outcome per scenario.

mod steps;

use oi_kit_providers::conversation::message::Message;

/// Carry the state a scenario builds up between its steps.
#[derive(Debug, Default, cucumber::World)]
struct World {
    text: Option<String>,
    text_estimate: Option<usize>,
    messages: Vec<Message>,
    chat_estimate_without_system: Option<usize>,
    chat_estimate_with_system: Option<usize>,
    script: Option<ScriptOutcome>,
}

/// The result of the most recent invocation of a script under specification.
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
