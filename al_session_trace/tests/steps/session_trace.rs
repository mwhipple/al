//! Step definitions specifying the session trace.
//!
//! The trace is obtained by running the binary, so what is specified is its
//! observable contract - the JSON it writes to stdout - rather than the way the
//! log is walked to produce it. A caller that needs a session's tool invocations
//! should not have to know the record schema to get them.

use cucumber::{given, then, when};
use serde_json::Value;
use tokio::process::Command;

use crate::{ScriptOutcome, World};

/// The committed fixture logs the scenarios read.
///
/// The record format is versioned and stable, so a fixture can state the shapes
/// a trace must survive without depending on any session that happened to run.
const FIXTURE_DIRECTORY: &str = "tests/fixtures/session_trace";

/// The binary under specification, built by cargo for this test target.
const TRACE: &str = env!("CARGO_BIN_EXE_session_trace");

/// Run the trace binary over the fixture directory.
async fn request(extra: &[&str]) -> ScriptOutcome {
    let mut command = Command::new(TRACE);
    command.arg(FIXTURE_DIRECTORY);
    for argument in extra {
        command.arg(argument);
    }
    let output = command
        .output()
        .await
        .expect("the trace binary could not be run");
    ScriptOutcome {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        success: output.status.success(),
    }
}

/// Turn an ordinal word into the zero-based index it names.
fn ordinal_index(word: &str) -> usize {
    match word {
        "first" => 0,
        "second" => 1,
        "third" => 2,
        "fourth" => 3,
        other => panic!("the fixture does not name an ordinal {other:?}"),
    }
}

/// The sessions the most recent invocation traced.
fn traces(w: &World) -> Vec<Value> {
    let outcome = w
        .scripts
        .last()
        .expect("a scenario must request a trace before asserting on it");
    assert!(
        outcome.success,
        "the trace should have succeeded; stderr was: {}",
        outcome.stderr
    );
    let value: Value = serde_json::from_str(&outcome.stdout).unwrap_or_else(|error| {
        panic!(
            "the trace should be JSON on stdout: {error}; stdout was: {}",
            outcome.stdout
        )
    });
    value
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("the trace should be an array of sessions"))
}

/// The first session the most recent invocation traced.
fn first_session(w: &World) -> Value {
    let sessions = traces(w);
    sessions
        .first()
        .cloned()
        .expect("the fixture directory holds at least one session")
}

/// One invocation of the first session, named by ordinal.
fn invocation(w: &World, ordinal: &str) -> Value {
    let session = first_session(w);
    let invocations = session
        .get("invocations")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    invocations
        .into_iter()
        .nth(ordinal_index(ordinal))
        .unwrap_or_else(|| panic!("the session should have an invocation at {ordinal}"))
}

#[given("the session log fixture directory")]
async fn the_session_log_fixture_directory(_w: &mut World) {
    let path = std::path::Path::new(FIXTURE_DIRECTORY);
    assert!(
        path.is_dir(),
        "the scenarios read a committed fixture, so the directory must exist: {}",
        path.display()
    );
}

#[when("the trace is requested for that directory")]
async fn the_trace_is_requested(w: &mut World) {
    w.scripts.push(request(&[]).await);
}

#[when(expr = "a sample of {int} sessions is requested")]
async fn a_sample_is_requested(w: &mut World, count: usize) {
    w.scripts
        .push(request(&["--count", &count.to_string()]).await);
}

#[when(expr = "the session {string} is requested")]
async fn the_session_is_requested(w: &mut World, id: String) {
    w.scripts.push(request(&["--session", &id]).await);
}

#[then(expr = "the first session's task is {string}")]
async fn the_task_is(w: &mut World, expected: String) {
    let session = first_session(w);
    let task = session.get("task").and_then(Value::as_str);
    assert_eq!(
        task,
        Some(expected.as_str()),
        "the initiating task text must be recovered without the caller knowing the record schema"
    );
}

#[then(expr = "the first session made {int} tool invocations")]
async fn the_invocation_count(w: &mut World, expected: usize) {
    let session = first_session(w);
    let count = session
        .get("invocations")
        .and_then(Value::as_array)
        .map(Vec::len);
    assert_eq!(
        count,
        Some(expected),
        "every tool invocation must appear in the trace, in the order it was made"
    );
}

#[then(expr = "the first session's {word} invocation ran {string}")]
async fn the_invocation_ran(w: &mut World, ordinal: String, expected: String) {
    let found = invocation(w, &ordinal);
    let command = found.pointer("/arguments/command").and_then(Value::as_str);
    assert_eq!(
        command,
        Some(expected.as_str()),
        "the arguments must be reported as the log recorded them"
    );
}

#[then(expr = "the first session's {word} invocation exited {int}")]
async fn the_invocation_exited(w: &mut World, ordinal: String, expected: i64) {
    let found = invocation(w, &ordinal);
    let code = found.get("code").and_then(Value::as_i64);
    assert_eq!(
        code,
        Some(expected),
        "the exit status must be reported rather than left for the caller to extract"
    );
}

#[then(expr = "the first session's {word} invocation reported stderr {string}")]
async fn the_invocation_stderr(w: &mut World, ordinal: String, expected: String) {
    let found = invocation(w, &ordinal);
    let stderr = found.get("stderr").and_then(Value::as_str);
    assert_eq!(
        stderr,
        Some(expected.as_str()),
        "output must be captured for a non-zero exit"
    );
}

#[then(expr = "the first session's {word} invocation failed at the tool level")]
async fn the_invocation_failed_at_the_tool_level(w: &mut World, ordinal: String) {
    let found = invocation(w, &ordinal);
    let outcome = found.get("outcome").and_then(Value::as_str);
    assert_eq!(
        outcome,
        Some("tool_failed"),
        "a tool-level failure carries no exit code, so it must not be reported as one"
    );
}

#[then(expr = "the first session's {word} invocation reported {string}")]
async fn the_invocation_reported(w: &mut World, ordinal: String, expected: String) {
    let found = invocation(w, &ordinal);
    let message = found.get("message").and_then(Value::as_str);
    assert_eq!(
        message,
        Some(expected.as_str()),
        "a tool-level failure must say what went wrong"
    );
}

#[then(expr = "the first session's {word} invocation was never answered")]
async fn the_invocation_was_never_answered(w: &mut World, ordinal: String) {
    let found = invocation(w, &ordinal);
    let outcome = found.get("outcome").and_then(Value::as_str);
    assert_eq!(
        outcome,
        Some("unanswered"),
        "a request with no response must be reported as such rather than aborting the trace"
    );
}

#[then(expr = "the first session reported {int} session-level error of kind {string}")]
async fn the_session_level_errors(w: &mut World, expected: usize, kind: String) {
    let session = first_session(w);
    let errors = session
        .get("session_errors")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        errors.len(),
        expected,
        "session-level errors are reported separately from a command's exit status"
    );
    let reported = errors
        .first()
        .and_then(|error| error.get("kind"))
        .and_then(Value::as_str);
    assert_eq!(
        reported,
        Some(kind.as_str()),
        "the kind distinguishes one session-level error from another"
    );
}

#[then(expr = "{int} session is traced")]
async fn the_session_count(w: &mut World, expected: usize) {
    let sessions = traces(w);
    assert_eq!(
        sessions.len(),
        expected,
        "selection must limit which sessions are traced"
    );
}

#[then(expr = "the traced session is {string}")]
async fn the_traced_session_is(w: &mut World, expected: String) {
    let sessions = traces(w);
    let id = sessions
        .first()
        .and_then(|session| session.get("id"))
        .and_then(Value::as_str);
    assert_eq!(
        id,
        Some(expected.as_str()),
        "selection must name the sessions it returns"
    );
}

/// The most recent invocation of the binary under specification.
fn latest(w: &World) -> &ScriptOutcome {
    w.scripts
        .last()
        .expect("a scenario must request a trace before asserting on it")
}

/// The trace completed without failing.
///
/// A trace that cannot read a log must say so rather than reporting an empty
/// trace, so success is part of the observable contract and not an assumption
/// made by the other steps.
#[then("the command succeeds")]
async fn the_command_succeeds(w: &mut World) {
    let outcome = latest(w);
    assert!(
        outcome.success,
        "the trace should have succeeded; stderr was: {}",
        outcome.stderr
    );
}
