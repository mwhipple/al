//! al-session-trace - emit a session's tool-call trace in a single invocation.
//!
//! Reading a session log back otherwise requires knowing the record schema:
//! which content items carry a tool call, where the exit status sits, and how a
//! tool-level failure differs from a non-zero exit. That knowledge lives in
//! [al::session_trace], and this is only the way to reach it.

use std::env;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use al::cfg::Config;
use al::session_trace::{Selection, traces_in};

/// Run the tool, letting an error reach stderr through `main`'s return.
fn main() -> Result<()> {
    let (directory, selection) = arguments()?;
    let directory = resolve_directory(directory)?;
    let traces = traces_in(&directory, &selection)?;
    println!("{}", serde_json::to_string_pretty(&traces)?);
    Ok(())
}

/// Read the session directory and the selection from the command line.
fn arguments() -> Result<(Option<PathBuf>, Selection)> {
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

    let selection = match (count, names.is_empty()) {
        (Some(count), true) => Selection::Count(count),
        (None, false) => Selection::Named(names),
        (None, true) => Selection::All,
        (Some(_), false) => bail!("--count and --session cannot be combined"),
    };

    Ok((directory, selection))
}

/// Resolve the session directory, falling back to the configured one.
///
/// The fallback follows the same convention the assistant itself uses: the
/// configuration is named by `AL_CONFIG_FILE`, and the session directory is one
/// of its values.
fn resolve_directory(directory: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(directory) = directory {
        return Ok(directory);
    }
    let path = env::var("AL_CONFIG_FILE")
        .context("no session directory was given and AL_CONFIG_FILE is not set")?;
    let config = Config::from_path(path)?;
    config
        .session_directory()
        .context("the configuration names no session directory")
}

/// Describe the invocation on stdout, which is where usage belongs.
fn usage() {
    println!(
        "Usage: session_trace [OPTIONS] [SESSION_DIRECTORY]

Emit the tool-call trace of one or more sessions as JSON on stdout.

Options:
  --count N         trace only the first N sessions
  --session ID      trace only the named session; may be repeated
  -h, --help        show this message

Without SESSION_DIRECTORY the directory configured under [session] is used,
which is located through AL_CONFIG_FILE."
    );
}
