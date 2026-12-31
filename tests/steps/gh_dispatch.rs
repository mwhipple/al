//! Step definitions specifying the behaviour of the issue dispatcher.
//!
//! The dispatcher reaches the GitHub API through the `gh` CLI and the issue
//! graph through a sibling script. Both are replaced here by stubs that answer
//! with responses conforming to the GitHub GraphQL schema, so a scenario can
//! describe a board and assert on what the dispatcher decided and what it
//! changed on it, rather than on how either dependency happens to be reached.
//!
//! The dispatcher is run as a subprocess, so what is specified is its observable
//! contract - what it writes to stdout, what it writes to stderr, the status it
//! exits with, and what it changed on the board - rather than any particular way
//! of producing it.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};

use cucumber::{given, then, when};
use tokio::process::Command;

use crate::{GhDispatch, ScriptOutcome, World};

use super::{interpolate, interpolate_number};

/// Where a scenario's fixtures are written, relative to the crate root.
///
/// They live under `target/` so that they are already outside version control
/// and are removed by `cargo clean`, rather than needing teardown of their own.
const FIXTURE_ROOT: &str = "target/spec-fixtures/gh_dispatch";

/// The stubs that stand in for the dispatcher's dependencies.
const STUB_DIR: &str = "tests/fixtures";

/// The repository the dispatcher is told it is running in.
///
/// Stated rather than inherited: reading it from the checkout would make the
/// specification depend on wherever the suite happens to be run from.
const REPO: &str = "mwhipple/al";

/// The id the stub reports for the project under specification.
const PROJECT_ID: &str = "PVT_kwHOAA6cYM4BvPFd";

/// Distinguishes one scenario's fixtures from another's.
static SCENARIO: AtomicU64 = AtomicU64::new(0);

/// Arrange for the dispatcher's dependencies to be stubbed.
///
/// This is the single step the background points at: everything a scenario says
/// about the board is served through the stubs this installs.
#[given("the GitHub API is stubbed")]
async fn the_github_api_is_stubbed(w: &mut World) {
    let dir = crate_root()
        .join(FIXTURE_ROOT)
        .join(SCENARIO.fetch_add(1, Ordering::SeqCst).to_string());

    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("the fixture directory should be writable");

    w.gh_dispatch = Some(GhDispatch {
        dir,
        project_id: PROJECT_ID.to_string(),
        ..Default::default()
    });
}

/// Say which project on the board is the one being dispatched.
#[given(expr = "a project numbered {word}")]
async fn a_project_numbered(w: &mut World, number: String) {
    dispatch(w).project_number = interpolate_number(w, &number);
}

/// Say which kind of owner holds the project.
///
/// The dispatcher cannot know in advance whether a project is owned by a user
/// or an organization, so it asks one and then the other. Naming the kind lets
/// a scenario exercise either half of that.
#[given(expr = "the project is owned by an {string}")]
async fn the_project_is_owned_by(w: &mut World, kind: String) {
    dispatch(w).owner_kind = kind;
}

/// Put an issue on the board, with a priority.
#[given(expr = "an issue numbered {word} in status {string} with urgency {string}")]
async fn an_issue_with_urgency(w: &mut World, number: String, status: String, urgency: String) {
    let number = interpolate_number(w, &number);
    dispatch(w).board.push((number, status, urgency));
}

/// Put an issue on the board that has no priority set.
#[given(expr = "an issue numbered {word} in status {string} with no urgency")]
async fn an_issue_without_urgency(w: &mut World, number: String, status: String) {
    let number = interpolate_number(w, &number);
    dispatch(w).board.push((number, status, String::new()));
}

/// Record that one issue is blocked by another, and the state of the blocker.
///
/// The state of the blocker is what decides whether the block still applies, so
/// it is part of what a scenario says rather than something the stub decides.
#[given(expr = "issue {word} is blocked by issue {word} whose state is {string}")]
async fn issue_is_blocked_by(w: &mut World, from: String, to: String, state: String) {
    let root = format!("https://github.com/{REPO}");
    let from = interpolate_number(w, &from);
    let to = interpolate_number(w, &to);
    dispatch(w).edges.push(format!(
        "{root}/issues/{from}\t{root}/issues/{to}\tblockedBy\tOPEN\t{state}\tstub"
    ));
}

/// Run the dispatcher against the board the scenario has described.
#[when("the dispatcher runs")]
async fn the_dispatcher_runs(w: &mut World) {
    let d = dispatch(w);
    let dir = d.dir.clone();

    fs::create_dir_all(dir.join("bin")).expect("the fixture directory should be writable");
    install_stub(&format!("{STUB_DIR}/fake_gh"), &dir.join("bin/gh"));
    install_stub(&format!("{STUB_DIR}/fake_graph"), &dir.join("bin/gh_issue_graph"));

    fs::write(dir.join("board.tsv"), render_board(&d.board))
        .expect("the board fixture should be written");
    fs::write(dir.join("edges.tsv"), render_edges(&d.edges))
        .expect("the graph fixture should be written");

    let script = crate_root().join("scripts/gh_dispatch");
    let mut command = Command::new(&script);
    command
        .current_dir(crate_root())
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", dir.join("bin").display()))
        .env(
            "PROJECT",
            d.project_ref
                .clone()
                .unwrap_or_else(|| d.project_number.to_string()),
        )
        .env("REPO", d.repo.clone().unwrap_or_else(|| REPO.to_string()))
        .env("FAKE_GH_BOARD", dir.join("board.tsv"))
        .env("FAKE_GH_PROJECT_ID", &d.project_id)
        .env("FAKE_GH_OWNER_KIND", &d.owner_kind)
        .env("FAKE_GH_EDGES", dir.join("edges.tsv"))
        .env("FAKE_GH_LOG", dir.join("mutations.tsv"))
        .env("FAKE_GH_CALLS", dir.join("calls.tsv"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // The graph is a dependency like any other, so a scenario can arrange for it
    // to be missing rather than leaving the run to happen to find one.
    command.env(
        "GH_DISPATCH_GRAPH",
        if d.graph_unavailable {
            dir.join("bin/no_such_graph")
        } else {
            dir.join("bin/gh_issue_graph")
        },
    );

    if let Some(size) = d.page_size {
        command.env("FAKE_GH_PAGE_SIZE", size.to_string());
    }
    if d.project_missing {
        command.env("FAKE_GH_PROJECT_MISSING", "1");
    }
    if let Some(after) = d.fault_after {
        command.env("FAKE_GH_FAULT_AFTER", after.to_string());
    }
    if let Some(message) = &d.fault_error {
        command.env("FAKE_GH_FAULT_ERROR", message);
    }
    if let Some(argument) = &d.argument {
        command.arg(argument);
    }

    let output = command
        .output()
        .await
        .unwrap_or_else(|e| panic!("{} should have run: {e}", script.display()));

    w.scripts.push(ScriptOutcome {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        success: output.status.success(),
        exit_code: output.status.code().unwrap_or(-1),
    });
}

/// Assert on the status the dispatcher exited with.
#[then(expr = "the dispatcher exits with status {int}")]
async fn the_dispatcher_exits_with_status(w: &mut World, expected: i32) {
    let outcome = latest(w);
    assert_eq!(
        outcome.exit_code, expected,
        "expected exit status {expected}; stderr was: {}",
        outcome.stderr
    );
}

/// Assert on which issue was dispatched, and to which role.
#[then(expr = "the dispatch names issue {word} and the role {string}")]
async fn the_dispatch_names_issue_and_role(w: &mut World, number: String, role: String) {
    let outcome = latest(w);
    let row = outcome.stdout.lines().find(|line| !line.trim().is_empty()).unwrap_or_else(|| {
        panic!("nothing was dispatched; stderr was: {}", outcome.stderr)
    });

    let fields: Vec<&str> = row.split('\t').collect();
    let expected_number = interpolate_number(w, &number).to_string();

    assert_eq!(
        fields.first().copied(),
        Some(expected_number.as_str()),
        "the dispatched issue was not {expected_number}: {row:?}"
    );
    assert_eq!(
        fields.last().copied(),
        Some(role.as_str()),
        "the dispatched role was not {role}: {row:?}"
    );
}

/// Assert that the dispatcher chose nothing to work on.
#[then("nothing is dispatched")]
async fn nothing_is_dispatched(w: &mut World) {
    let outcome = latest(w);
    assert!(
        outcome.stdout.trim().is_empty(),
        "something was dispatched: {:?}",
        outcome.stdout
    );
}

/// Assert on what the dispatcher changed on the board.
#[then(expr = "the board records a move of the item for issue {word} to the option {string}")]
async fn the_board_records_a_move(w: &mut World, number: String, option: String) {
    let number = interpolate_number(w, &number);
    let recorded = recorded_mutations(w);
    let item = format!("PVTI_{number}");
    let option_id = status_option_id(&option);

    assert!(
        recorded.iter().any(|row| {
            let fields: Vec<&str> = row.split('\t').collect();
            fields.first().copied() == Some(item.as_str())
                && fields.last().copied() == Some(option_id.as_str())
        }),
        "issue {number} was not moved to {option}; the board recorded: {recorded:?}"
    );
}

/// Assert that the dispatcher left the board as it found it.
#[then("the board is unchanged")]
async fn the_board_is_unchanged(w: &mut World) {
    let recorded = recorded_mutations(w);
    assert!(recorded.is_empty(), "the board was changed: {recorded:?}");
}

/// The option id the board uses for a Status option of the given name.
///
/// These name options on the board rather than constants in the dispatcher, so
/// that a scenario can say where an issue was moved to without naming an
/// encoding the dispatcher happens to use.
fn status_option_id(name: &str) -> String {
    match name {
        "Backlog" => "f75ad846".to_string(),
        other => panic!("the board has no Status option named {other:?}"),
    }
}

/// The mutations the stub recorded, one per line.
fn recorded_mutations(w: &World) -> Vec<String> {
    let path = dispatch_ref(w).dir.join("mutations.tsv");
    fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// Render the board as the rows the stub serves.
fn render_board(board: &[(u32, String, String)]) -> String {
    board
        .iter()
        .map(|(number, status, urgency)| format!("{number}\t{status}\t{urgency}\n"))
        .collect()
}

/// Render the dependency edges as the rows the graph stub serves.
fn render_edges(edges: &[String]) -> String {
    let mut rendered = String::new();
    for edge in edges {
        rendered.push_str(edge);
        rendered.push('\n');
    }
    rendered
}

/// Put a stub where the dispatcher will find it, and make it runnable.
fn install_stub(source: &str, destination: &Path) {
    let source = crate_root().join(source);
    fs::copy(&source, destination)
        .unwrap_or_else(|e| panic!("{} should have been installed: {e}", source.display()));

    let mut permissions = fs::metadata(destination)
        .unwrap_or_else(|e| panic!("{} should exist: {e}", destination.display()))
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(destination, permissions)
        .unwrap_or_else(|e| panic!("{} should be runnable: {e}", destination.display()));
}

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The board under specification, failing if none has been arranged.
fn dispatch(w: &mut World) -> &mut GhDispatch {
    w.gh_dispatch
        .as_mut()
        .expect("the GitHub API should have been stubbed before the board is described")
}

/// The board under specification, for inspection.
fn dispatch_ref(w: &World) -> &GhDispatch {
    w.gh_dispatch
        .as_ref()
        .expect("the GitHub API should have been stubbed before the board is inspected")
}

/// Invoke the dispatcher with an argument, for the paths that turn on how it was
/// called rather than on what is on the board.
#[given(expr = "the dispatcher is invoked with {string}")]
async fn the_dispatcher_is_invoked_with(w: &mut World, argument: String) {
    dispatch(w).argument = Some(argument);
}

/// State the repository the dispatcher is told it is running in.
///
/// Stating it rather than inheriting it keeps the specification independent of
/// whichever checkout the suite happens to be run from.
#[given(expr = "the repository is {string}")]
async fn the_repository_is(w: &mut World, repo: String) {
    dispatch(w).repo = Some(repo);
}

/// State the project reference the dispatcher is given.
#[given(expr = "the project is {string}")]
async fn the_project_is(w: &mut World, project: String) {
    dispatch(w).project_ref = Some(project);
}

/// Arrange for the project to be one that cannot be found.
#[given("no such project exists")]
async fn no_such_project_exists(w: &mut World) {
    dispatch(w).project_missing = true;
}

/// Arrange for the graph to be missing, which is a precondition the dispatcher
/// checks before it does any work.
#[given("the graph is unavailable")]
async fn the_graph_is_unavailable(w: &mut World) {
    dispatch(w).graph_unavailable = true;
}

/// Arrange for the board to be served in small pages, so that reading it across
/// several pages is exercised rather than assumed.
#[given(expr = "the board is served in pages of {int}")]
async fn the_board_is_served_in_pages(w: &mut World, size: u32) {
    dispatch(w).page_size = Some(size);
}

/// Arrange for a call to the API to fail.
///
/// Which call fails is not what the scenario is about, so the dispatcher is left
/// to get as far as it would before the failure lands.
#[given("a call to the API fails")]
async fn a_call_to_the_api_fails(w: &mut World) {
    dispatch(w).fault_after = Some(1);
}

/// Arrange for a call to the API to report an error.
#[given(expr = "a call to the API reports an error {string}")]
async fn a_call_to_the_api_reports_an_error(w: &mut World, message: String) {
    dispatch(w).fault_after = Some(1);
    dispatch(w).fault_error = Some(message);
}


/// Assert on what the dispatcher reported.
///
/// Which stream a diagnostic went to is not part of what a scenario is stating,
/// so both are considered.
#[then(expr = "the dispatcher reports {string}")]
async fn the_dispatcher_reports(w: &mut World, expected: String) {
    let expected = interpolate(w, &expected);
    let outcome = latest(w);
    let reported = format!("{}{}", outcome.stdout, outcome.stderr);
    assert!(
        reported.contains(&expected),
        "expected the dispatcher to report {expected:?}; it reported: {reported:?}"
    );
}

/// The most recent invocation, failing the scenario if there has not been one.
fn latest(w: &World) -> &ScriptOutcome {
    w.scripts
        .last()
        .expect("the dispatcher should have been run before its result is inspected")
}
