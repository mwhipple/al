//! Step definitions specifying the behaviour of the `alphastring` functional
//! check.
//!
//! As with the other bash steps, the script is run as a subprocess, so what is
//! specified is its observable contract - the single number it writes to stdout -
//! rather than any particular way of producing it.
//!
//! The programs under test are written as fixtures rather than shipped, because
//! the scenario is about what the check reports for a given program, not about
//! any particular program.

use std::path::PathBuf;
use std::process::Stdio;

use cucumber::{given, then, when};
use tokio::process::Command;

use crate::{ScriptOutcome, World};

/// Where the programs under test are written, relative to the crate root.
///
/// They live under `target/` so that they are already outside version control
/// and are removed by `cargo clean`, matching the other script specifications.
const FIXTURE_ROOT: &str = "target/spec-fixtures";

/// The multiplier the check applies per failing input.
const FAILURE_UNIT: i64 = 15_000_000;

/// A program that sorts the characters of its argument into alphabetical order.
const SORTING: &str = r#"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int cmp(const void *a, const void *b) {
    return *(const unsigned char *)a - *(const unsigned char *)b;
}

int main(int argc, char **argv) {
    if (argc < 2) return 1;
    size_t n = strlen(argv[1]);
    char *buf = malloc(n + 1);
    if (!buf) return 1;
    memcpy(buf, argv[1], n + 1);
    qsort(buf, n, sizeof(char), cmp);
    printf("%s\n", buf);
    free(buf);
    return 0;
}
"#;

/// A program that prints its argument unchanged, which is the failure mode the
/// check exists to catch.
const ECHOING: &str = r#"
#include <stdio.h>

int main(int argc, char **argv) {
    if (argc < 2) return 1;
    printf("%s\n", argv[1]);
    return 0;
}
"#;

/// Arrange for a program that sorts its argument to be the program under test.
#[given("a C program that prints its argument in alphabetical order")]
async fn a_program_that_sorts(w: &mut World) {
    w.check_program = Some(write_program("sorting", SORTING));
}

/// Arrange for a program that does not sort to be the program under test.
#[given("a C program that prints its argument unchanged")]
async fn a_program_that_echoes(w: &mut World) {
    w.check_program = Some(write_program("echoing", ECHOING));
}

/// Run the check under specification against the arranged program.
#[when("the check is run against it")]
async fn the_check_is_run(w: &mut World) {
    let program = w
        .check_program
        .clone()
        .expect("a program should have been arranged before the check is run");

    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("eval/cases/alphastring/checks/functional");

    // A missing script is reported as such rather than surfacing as a generic
    // failure, so that the specification's absence is distinguishable from a
    // program the check has judged.
    if !script.exists() {
        panic!(
            "{} should exist before the check can be run against a program",
            script.display()
        );
    }

    let output = Command::new(&script)
        .arg(&program)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .unwrap_or_else(|e| panic!("{} should have run: {e}", script.display()));

    w.scripts.push(ScriptOutcome {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        success: output.status.success(),
    });
}

/// The check must report that every input was sorted correctly.
#[then("the check reports 0")]
async fn the_check_reports_zero(w: &mut World) {
    assert_eq!(
        reported(w),
        0,
        "a program that sorts every input should be reported as passing; stderr was: {}",
        latest(w).stderr
    );
}

/// The check must report a failure as a multiple of the unit, not merely as a
/// nonzero value.
#[then("the check reports a positive multiple of 15000000")]
async fn the_check_reports_a_multiple(w: &mut World) {
    let value = reported(w);
    assert!(
        value > 0,
        "a program that does not sort should be reported as failing; stderr was: {}",
        latest(w).stderr
    );
    assert_eq!(
        value % FAILURE_UNIT,
        0,
        "a failure should be reported as {FAILURE_UNIT} multiplied by the number of \
         failing inputs, so the value must be a multiple of {FAILURE_UNIT}; got {value}"
    );
}

/// Write a program under test and return its path.
fn write_program(name: &str, source: &str) -> PathBuf {
    let dir = fixture_root().join(format!("alphastring-{name}"));
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|e| panic!("the fixture directory should have been created: {e}"));

    let path = dir.join("program.c");
    std::fs::write(&path, source)
        .unwrap_or_else(|e| panic!("the program under test should have been written: {e}"));
    path
}

fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURE_ROOT)
}

/// The most recent invocation, failing the scenario if there has not been one.
fn latest(w: &World) -> &ScriptOutcome {
    w.scripts
        .last()
        .expect("a script should have been run before its result is inspected")
}

/// The single number the check reported on stdout.
fn reported(w: &World) -> i64 {
    let outcome = latest(w);
    let mut lines = outcome.stdout.lines().filter(|line| !line.trim().is_empty());

    let line = lines.next().unwrap_or_else(|| {
        panic!(
            "the check should have reported a number on stdout; stdout was: {:?}",
            outcome.stdout
        )
    });

    assert!(
        lines.next().is_none(),
        "the check should report exactly one number; stdout was: {:?}",
        outcome.stdout
    );

    line.trim().parse().unwrap_or_else(|e| {
        panic!(
            "the check should report a number, not {line:?}: {e}; stderr was: {}",
            outcome.stderr
        )
    })
}
