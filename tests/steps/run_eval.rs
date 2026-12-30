//! Step definitions specifying the behaviour of the evaluation harness runner.
//!
//! As with the other bash steps, `run_eval` is run as a subprocess, so what is
//! specified is its observable contract - the line it appends to the log for a
//! config and case - rather than any particular way of producing it.
//!
//! A stand-in stands in for `al`, selected through the harness's own override,
//! so that the contract is specified without a model. The ticket's prove-out
//! runs a real model; what these scenarios pin down is the shape of what such a
//! run logs, which is the part a caller relies on.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};

use cucumber::{given, then, when};
use tokio::process::Command;

use crate::{ScriptOutcome, World};

/// Where harness roots are built, relative to the crate root.
///
/// They live under `target/` so that they are already outside version control
/// and are removed by `cargo clean`, matching the other script specifications.
const FIXTURE_ROOT: &str = "target/spec-fixtures";

/// Distinguishes one scenario's harness root from another's.
static HARNESS_SEQ: AtomicUsize = AtomicUsize::new(0);

/// Arrange a harness root holding one config and one case.
#[given(expr = "a harness root with a config named {string} and a case named {string}")]
async fn a_harness_root(w: &mut World, config: String, case: String) {
    let seq = HARNESS_SEQ.fetch_add(1, Ordering::SeqCst);
    let root = fixture_root().join(format!("run_eval-{seq}"));

    // Start from an empty root, so that a scenario cannot inherit a log or a
    // check left behind by an earlier one.
    if root.exists() {
        std::fs::remove_dir_all(&root)
            .unwrap_or_else(|e| panic!("the previous fixture should have been removed: {e}"));
    }

    let checks = root.join("cases").join(&case).join("checks");
    std::fs::create_dir_all(&checks)
        .unwrap_or_else(|e| panic!("the harness root should have been created: {e}"));
    std::fs::create_dir_all(root.join("configs"))
        .unwrap_or_else(|e| panic!("the harness root should have been created: {e}"));

    std::fs::write(root.join("configs").join(format!("{config}.ini")), "[model]\n")
        .unwrap_or_else(|e| panic!("the config should have been written: {e}"));

    // The prompt declares the path at which the case's program is to be created.
    // It is a path inside the fixture, so that a run touches nothing outside it.
    let prompt = format!(
        "Write a C program to the file {}\n",
        root.join("produced.c").display()
    );
    std::fs::write(root.join("cases").join(&case).join("prompt"), &prompt)
        .unwrap_or_else(|e| panic!("the prompt should have been written: {e}"));

    w.harness_root = Some(root);
    w.harness_case = Some(case);
    w.check_results.clear();
}

/// Arrange for a stand-in to stand in for `al`.
///
/// The stand-in records the config it was given and the prompt it was given, so
/// that a scenario can assert what the harness handed to `al` without running
/// one. It exits successfully, having accepted the prompt and closed its stdin.
#[given("a stand-in for al")]
async fn a_stand_in_for_al(w: &mut World) {
    let root = harness_root(w);
    let record = root.join("al-received");
    std::fs::create_dir_all(&record)
        .unwrap_or_else(|e| panic!("the recording directory should have been created: {e}"));

    let body = format!(
        "#!/usr/bin/env bash\n\
         set -uo pipefail\n\
         printf '%s' \"${{AL_CONFIG_FILE:-}}\" > '{rec}/config'\n\
         cat > '{rec}/stdin'\n\
         exit 0\n",
        rec = record.display()
    );

    write_executable(&root.join("stand-in-al"), &body);
}

/// Install a check that reports the given result.
///
/// Checks are named in installation order, so that the order they are run in is
/// the order the scenario installed them.
#[given(expr = "a check reporting {int}")]
async fn a_check_reporting(w: &mut World, reported: i64) {
    let root = harness_root(w);
    let case = harness_case(w);
    let index = w.check_results.len();

    let checks = root.join("cases").join(case).join("checks");
    std::fs::create_dir_all(&checks)
        .unwrap_or_else(|e| panic!("the checks directory should have been created: {e}"));

    let body = format!("#!/usr/bin/env bash\nprintf '%s\\n' {reported}\n");
    write_executable(&checks.join(format!("check-{index}")), &body);

    w.check_results.push(reported);
}

/// Run the harness under specification for one config and case.
#[when(expr = "the harness is run for config {string} and case {string}")]
async fn the_harness_is_run(w: &mut World, config: String, case: String) {
    let root = harness_root(w);
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("eval/run_eval");

    // A missing runner is reported as such rather than surfacing as a generic
    // failure, so that the specification's absence is distinguishable from a
    // run the harness has logged.
    if !script.exists() {
        panic!("{} should exist before the harness can be run", script.display());
    }

    let output = Command::new(&script)
        .arg(&config)
        .arg(&case)
        .env("EVAL_ROOT", root)
        .env("AL_BIN", root.join("stand-in-al"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .unwrap_or_else(|e| panic!("{} should have run: {e}", script.display()));

    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

    w.scripts.push(ScriptOutcome {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: stderr.clone(),
        success: output.status.success(),
    });

    assert!(
        output.status.success(),
        "the harness should have run for config {config} and case {case}; stderr was: {stderr}"
    );
}

#[then(expr = "the log {string} holds one line")]
async fn the_log_holds_one_line(w: &mut World, name: String) {
    let lines = log_lines(w, &name);
    assert_eq!(
        lines.len(),
        1,
        "one run should append one line to the log for the config and case; log was: {lines:?}"
    );
}

#[then(expr = "the log {string} holds two lines")]
async fn the_log_holds_two_lines(w: &mut World, name: String) {
    let lines = log_lines(w, &name);
    assert_eq!(
        lines.len(),
        2,
        "a second run should append another line rather than replacing the first; log was: {lines:?}"
    );
}

#[then("the line begins with a timestamp of the form YYYY-MM-DDTHH:MM")]
async fn the_line_begins_with_a_timestamp(w: &mut World) {
    let line = only_line(w);
    let field = line.split_whitespace().next().unwrap_or_else(|| {
        panic!("the line should have begun with a timestamp; line was: {line:?}")
    });

    assert_timestamp(field);
}

#[then("the rest of the line is a series of numbers")]
async fn the_rest_of_the_line_is_a_series_of_numbers(w: &mut World) {
    let line = only_line(w);
    let mut fields = line.split_whitespace();

    fields.next().unwrap_or_else(|| {
        panic!("the line should have begun with a timestamp; line was: {line:?}")
    });

    let rest: Vec<&str> = fields.collect();
    assert!(
        !rest.is_empty(),
        "the elapsed time and each check's result follow the timestamp; line was: {line:?}"
    );

    for field in &rest {
        assert!(
            field.parse::<u64>().is_ok(),
            "every field after the timestamp must be a number, so that the line sums to a \
             score; got {field:?} in {line:?}"
        );
    }
}

#[then(expr = "the line carries the results {int} and {int}")]
async fn the_line_carries_the_results(w: &mut World, first: i64, second: i64) {
    let line = only_line(w);

    // The timestamp and the elapsed time come first; what follows is the result
    // of each check.
    let reported: Vec<i64> = line
        .split_whitespace()
        .skip(2)
        .map(|field| {
            field.parse().unwrap_or_else(|e| {
                panic!(
                    "each check's result should be a number, not {field:?}: {e}; line was: {line:?}"
                )
            })
        })
        .collect();

    // Compared as a multiset, because the ticket states that each check's result
    // is carried but does not fix the order they are carried in.
    let mut want = vec![first, second];
    want.sort_unstable();
    let mut got = reported;
    got.sort_unstable();

    assert_eq!(
        got, want,
        "the line should carry the result of each check; line was: {line:?}"
    );
}

#[then(expr = "al was given the config {string}")]
async fn al_was_given_the_config(w: &mut World, config: String) {
    let root = harness_root(w);
    let recorded = std::fs::read_to_string(root.join("al-received").join("config"))
        .unwrap_or_else(|e| panic!("the stand-in should have recorded the config: {e}"));

    assert!(
        recorded.ends_with(&format!("configs/{config}.ini")),
        "al must be run with the indicated config, so it should have been given \
         configs/{config}.ini; it was given {recorded:?}"
    );
}

#[then("al was given the prompt of the case")]
async fn al_was_given_the_prompt_of_the_case(w: &mut World) {
    let root = harness_root(w);
    let case = harness_case(w);

    let prompt = std::fs::read_to_string(root.join("cases").join(case).join("prompt"))
        .unwrap_or_else(|e| panic!("the case's prompt should have been written: {e}"));
    let received = std::fs::read_to_string(root.join("al-received").join("stdin"))
        .unwrap_or_else(|e| panic!("the stand-in should have recorded the prompt: {e}"));

    assert_eq!(
        received, prompt,
        "al must be given the case's prompt, and its stdin closed once the prompt is read so \
         that the run is bounded"
    );
}

/// The harness root a scenario has arranged.
fn harness_root(w: &World) -> &Path {
    w.harness_root
        .as_deref()
        .expect("a harness root should have been arranged before it is used")
}

/// The case a scenario has arranged.
fn harness_case(w: &World) -> &str {
    w.harness_case
        .as_deref()
        .expect("a case should have been arranged before it is used")
}

fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURE_ROOT)
}

/// Write an executable script.
fn write_executable(path: &Path, body: &str) {
    std::fs::write(path, body)
        .unwrap_or_else(|e| panic!("{} should have been written: {e}", path.display()));

    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|e| panic!("{} should have been made executable: {e}", path.display()));
}

/// The non-empty lines the named log holds.
fn log_lines(w: &World, name: &str) -> Vec<String> {
    let root = harness_root(w);
    let path = root.join("runs").join(name);

    let content = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "{} should have been written by the run: {e}",
            path.display()
        )
    });

    content
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// The single line the harness's one log holds.
fn only_line(w: &World) -> String {
    let root = harness_root(w);
    let runs = root.join("runs");

    let mut logs: Vec<PathBuf> = std::fs::read_dir(&runs)
        .unwrap_or_else(|e| {
            panic!(
                "the run should have created {}: {e}",
                runs.display()
            )
        })
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| match path.extension() {
            Some(extension) => extension == "log",
            None => false,
        })
        .collect();
    logs.sort();

    assert_eq!(
        logs.len(),
        1,
        "one config and one case should yield one log; found {logs:?}"
    );

    let content = std::fs::read_to_string(&logs[0])
        .unwrap_or_else(|e| panic!("{} should have been readable: {e}", logs[0].display()));

    let mut lines = content.lines().filter(|line| !line.trim().is_empty());

    let line = lines.next().unwrap_or_else(|| {
        panic!(
            "the log should have held a line; log was: {content:?}",
        )
    });

    assert!(
        lines.next().is_none(),
        "the log should have held one line; log was: {content:?}"
    );

    line.to_string()
}

/// Assert that a field is a timestamp of the form `YYYY-MM-DDTHH:MM`.
///
/// The shape is checked rather than the value, because the ticket fixes the
/// format a caller parses and not the instant at which a run happened.
fn assert_timestamp(field: &str) {
    let bytes = field.as_bytes();

    assert_eq!(
        bytes.len(),
        16,
        "a timestamp is YYYY-MM-DDTHH:MM, which is 16 characters; got {field:?}"
    );

    for (index, byte) in bytes.iter().enumerate() {
        let is_digit_position = matches!(index, 0..=3 | 5..=6 | 8..=9 | 11..=12 | 14..=15);
        if is_digit_position {
            assert!(
                byte.is_ascii_digit(),
                "the date and time of a timestamp are digits; got {field:?}"
            );
        }
    }

    assert_eq!(&field[4..5], "-", "the year and month are separated by '-'");
    assert_eq!(&field[7..8], "-", "the month and day are separated by '-'");
    assert_eq!(&field[10..11], "T", "the date and time are separated by 'T'");
    assert_eq!(&field[13..14], ":", "the hour and minute are separated by ':'");

    let number = |range: std::ops::Range<usize>| -> u32 {
        field[range.clone()]
            .parse()
            .unwrap_or_else(|e| panic!("a timestamp's fields are numbers: {e}; got {field:?}"))
    };

    let (month, day, hour, minute) = (number(5..7), number(8..10), number(11..13), number(14..16));

    assert!(
        (1..=12).contains(&month),
        "a timestamp's month is 1-12; got {field:?}"
    );
    assert!(
        (1..=31).contains(&day),
        "a timestamp's day is 1-31; got {field:?}"
    );
    assert!(
        hour < 24,
        "a timestamp's hour is 0-23; got {field:?}"
    );
    assert!(
        minute < 60,
        "a timestamp's minute is 0-59; got {field:?}"
    );
}
