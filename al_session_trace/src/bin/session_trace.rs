//! al-session-trace - emit a session's tool-call trace in a single invocation.
//!
//! Reading a session log back otherwise requires knowing the record schema:
//! which content items carry a tool call, where the exit status sits, and how a
//! tool-level failure differs from a non-zero exit. That knowledge lives in
//! [al_session_trace], and this is only the way to reach it.
//!
//! What to read is supplied by the caller. This tool holds no configuration of
//! its own: it does not look up where sessions are kept, so it can be pointed at
//! any log without being coupled to how the assistant was configured.

use std::env;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use al_session_trace::{Selection, traces_in};

/// Run the tool, letting an error reach stderr through `main`'s return.
fn main() -> Result<()> {
    let (directory, selection) = arguments()?;
    let traces = traces_in(&directory, &selection)?;
    println!("{}", serde_json::to_string_pretty(&traces)?);
    Ok(())
}

/// Read the session directory and the selection from the command line.
fn arguments() -> Result<(PathBuf, Selection)> {
    let mut directory = None;
    let mut count = None;
    let mut names = Vec::new();

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--count" => {
                let value = args.next().context("--count requires a number")?;
                count = Some(
                    value
                        .parse::<usize>()
                        .with_context(|| format!("--count expects a number, got {value:?}"))?,
                );
            }
            "--session" => {
                names.push(args.next().context("--session requires a session identifier")?);
            }
            "--help" | "-h" => {
                usage();
                std::process::exit(0);
            }
            other => {
                if other.starts_with('-') {
                    bail!("unrecognised argument {other:?}");
                }
                if directory.is_some() {
                    bail!("only one session directory may be given");
                }
                directory = Some(PathBuf::from(other));
            }
        }
    }

    let directory = directory.context(
        "a session directory must be given; this tool does not read any configuration to find one",
    )?;

    let selection = match (count, names.is_empty()) {
        (Some(count), true) => Selection::Count(count),
        (None, false) => Selection::Named(names),
        (None, true) => Selection::All,
        (Some(_), false) => bail!("--count and --session cannot be combined"),
    };

    Ok((directory, selection))
}

/// Describe the invocation on stdout, which is where usage belongs.
fn usage() {
    println!(
        "Usage: session_trace [OPTIONS] SESSION_DIRECTORY

Emit the tool-call trace of one or more sessions as JSON on stdout.

Options:
  --count N         trace only the first N sessions
  --session ID      trace only the named session; may be repeated
  -h, --help        show this message

SESSION_DIRECTORY names the directory holding the session logs to read. It is
required: this tool reads no configuration, so it never infers where sessions
are kept."
    );
}
