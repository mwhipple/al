//! Step definitions specifying the behaviour of the bash scripts in `scripts/`.
//!
//! The scripts are run as subprocesses, so what is specified is their observable
//! contract - what they write to stdout, what they write to stderr, and the
//! status they exit with - rather than any particular way of producing it.
//!
//! A scenario arranges the environment a script needs through its own `Given`
//! step. The specification therefore states its preconditions instead of
//! inheriting whatever happens to be on the machine running the suite.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use cucumber::{given, then, when};
use tokio::process::Command;

use crate::{ScriptOutcome, World};

/// Where throwaway registries are built, relative to the crate root.
///
/// They live under `target/` so that they are already outside version control
/// and are removed by `cargo clean`, rather than needing teardown of their own.
const FIXTURE_ROOT: &str = "target/spec-fixtures";

/// Arrange for a registry holding one source directory to be the registry in use.
#[given(expr = "a registry containing {string} at version {string}")]
async fn a_registry_containing(w: &mut World, crate_name: String, version: String) {
    w.cargo_home = Some(registry_fixture(&crate_name, &version));
}

/// Run the script under specification against the arranged environment.
#[when(expr = "the crate {string} is resolved")]
async fn the_crate_is_resolved(w: &mut World, crate_name: String) {
    w.scripts.push(resolve(&crate_name, w.cargo_home.as_deref()).await);
}

#[then("the command succeeds")]
async fn the_command_succeeds(w: &mut World) {
    let outcome = latest(w);
    assert!(
        outcome.success,
        "the script should have succeeded; stderr was: {}",
        outcome.stderr
    );
}

#[then("the command fails")]
async fn the_command_fails(w: &mut World) {
    let outcome = latest(w);
    assert!(
        !outcome.success,
        "the script should have failed; stdout was: {}",
        outcome.stdout
    );
}

#[then("the path on stdout is an absolute path")]
async fn the_path_on_stdout_is_absolute(w: &mut World) {
    let path = only_path_on_stdout(latest(w));
    assert!(
        Path::new(&path).is_absolute(),
        "stdout is captured directly by the caller, so the path must be absolute; got {path:?}"
    );
}

#[then(expr = "the diagnostics name {string}")]
async fn the_diagnostics_name(w: &mut World, needle: String) {
    let outcome = latest(w);
    assert!(
        outcome.stderr.contains(&needle),
        "a failure must name what was searched for, so the caller does not have to re-probe; stderr was: {}",
        outcome.stderr
    );
}

#[then("both resolutions name the same absolute path")]
async fn both_resolutions_name_the_same_absolute_path(w: &mut World) {
    assert_eq!(
        w.scripts.len(),
        2,
        "both spellings should have been resolved before they are compared"
    );

    let mut paths = Vec::with_capacity(w.scripts.len());
    for outcome in &w.scripts {
        assert!(
            outcome.success,
            "both spellings should resolve; stderr was: {}",
            outcome.stderr
        );
        paths.push(only_path_on_stdout(outcome));
    }

    assert_eq!(
        paths[0], paths[1],
        "'-' and '_' name the same crate, so both spellings must resolve to one directory"
    );
    assert!(
        Path::new(&paths[0]).is_absolute(),
        "the resolved path must be absolute; got {:?}",
        paths[0]
    );
}

/// Build a throwaway registry holding one source directory, and return the
/// `CARGO_HOME` that makes it the registry in use.
///
/// The script locates the registry through `CARGO_HOME`, so pointing it at a
/// fixture specifies the script's contract rather than depending on whatever
/// happens to be in the registry of whoever runs the suite.
fn registry_fixture(crate_name: &str, version: &str) -> PathBuf {
    let cargo_home = fixture_root().join(format!("{crate_name}-{version}"));

    // The index directory is named index.crates.io-<hash>, and the hash varies
    // by machine and by cargo version. The script discovers it from the local
    // layout rather than spelling it out, so any name exercises that discovery.
    let source_dir = cargo_home
        .join("registry/src/index.crates.io-specification")
        .join(format!("{crate_name}-{version}"));

    std::fs::create_dir_all(&source_dir)
        .unwrap_or_else(|e| panic!("the fixture registry should have been created: {e}"));

    cargo_home
}

fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURE_ROOT)
}

/// Run `scripts/crate_source_path` and capture what it reported.
async fn resolve(crate_name: &str, cargo_home: Option<&Path>) -> ScriptOutcome {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/crate_source_path");

    let mut command = Command::new(&script);
    command.arg(crate_name);
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());

    if let Some(cargo_home) = cargo_home {
        command.env("CARGO_HOME", cargo_home);
    }

    let output = command
        .output()
        .await
        .unwrap_or_else(|e| panic!("{} should have run: {e}", script.display()));

    ScriptOutcome {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        success: output.status.success(),
        exit_code: output.status.code().unwrap_or(-1),
    }
}

/// The most recent invocation, failing the scenario if there has not been one.
fn latest(w: &World) -> &ScriptOutcome {
    w.scripts
        .last()
        .expect("a script should have been run before its result is inspected")
}

/// The single path a successful invocation put on stdout.
fn only_path_on_stdout(outcome: &ScriptOutcome) -> String {
    let mut lines = outcome.stdout.lines().filter(|line| !line.trim().is_empty());

    let path = lines.next().unwrap_or_else(|| {
        panic!(
            "stdout should have carried a path; stdout was: {:?}",
            outcome.stdout
        )
    });

    assert!(
        lines.next().is_none(),
        "one crate at one version should yield one path; stdout was: {:?}",
        outcome.stdout
    );

    path.to_string()
}
