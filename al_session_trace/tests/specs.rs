//! Cucumber harness for the `al_session_trace` specifications.
//!
//! Feature files live in `tests/features`. This target is declared with
//! `harness = false` so that Cucumber, rather than libtest, drives execution
//! and reports an outcome per scenario.
//!
//! The harness belongs to this crate rather than to `al` because the binary
//! under specification is built here: `CARGO_BIN_EXE_<name>` only resolves for
//! binaries in the same package as the test target, so the specification of the
//! extractor has to live beside the extractor.

mod steps;

/// Carry the state a scenario builds up between its steps.
#[derive(Debug, Default, cucumber::World)]
struct World {
    /// Every script invocation a scenario has made, in the order they were made.
    scripts: Vec<ScriptOutcome>,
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
