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
    /// The board a scenario has arranged for the dispatcher under specification.
    gh_dispatch: Option<GhDispatch>,
    /// The metaconstants a scenario has bound, by name.
    ///
    /// A metaconstant stands in for a value whose particular value is not what
    /// the scenario turns on, so that the spec names the role a value plays
    /// rather than a number that happens to have been typed. Binding them to
    /// random values also keeps scenarios that reach shared state from
    /// colliding with one another.
    bindings: std::collections::HashMap<String, String>,
}

/// The result of one invocation of a script under specification.
///
/// The exit status is recorded alongside the streams because for some scripts it
/// is part of what they report, not merely an indication that they failed.
#[derive(Debug)]
struct ScriptOutcome {
    stdout: String,
    stderr: String,
    success: bool,
    exit_code: i32,
}

/// A board served by a stub of the GitHub API, for the dispatcher under
/// specification.
///
/// A scenario describes the board it cares about in these terms; the encoding
/// the stub reads is kept inside the step definitions so that the gherkin states
/// the board rather than the format it happens to be served in.
#[derive(Debug, Default)]
struct GhDispatch {
    /// The directory holding the fixtures for this scenario.
    dir: PathBuf,
    /// One row per issue on the board: number, status, urgency.
    board: Vec<(u32, String, String)>,
    /// Dependency edges, in the column layout the graph producer emits.
    edges: Vec<String>,
    /// The number of the project the board belongs to.
    project_number: u32,
    /// Whether the project is owned by a user or by an organization.
    owner_kind: String,
    /// The id the stub reports for the project.
    project_id: String,
    /// An argument the scenario hands to the dispatcher instead of none.
    argument: Option<String>,
    /// The repository the scenario states, overriding the one that is inferred.
    repo: Option<String>,
    /// The project reference the scenario states, overriding the project number.
    project_ref: Option<String>,
    /// Whether the scenario has arranged for the graph to be unavailable.
    graph_unavailable: bool,
    /// How many items the stub serves at a time, to exercise paging.
    page_size: Option<u32>,
    /// Whether the stub reports that no such project exists.
    project_missing: bool,
    /// After how many successful calls the stub faults, if it faults at all.
    fault_after: Option<u32>,
    /// The error the stub reports once it faults, if it reports an error.
    fault_error: Option<String>,
}

#[tokio::main]
async fn main() {
    use cucumber::World as _;

    World::run("tests/features").await;
}
