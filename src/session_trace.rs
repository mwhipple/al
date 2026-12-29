//! Provide one-call extraction of a session's tool-call trace from session logs.
//!
//! Reading a session log back is otherwise a schema-discovery exercise: the
//! record format is nested, and the values an analysis wants sit inside
//! `structuredContent` rather than at the top level of a record. This module
//! owns that knowledge so a caller does not have to re-derive it.
//!
//! Parsing goes through [Record], the same typed definition the writer uses,
//! so the schema is stated once rather than restated here as field paths. A
//! caller that knows the record format is not thereby required to know it.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;

use anyhow::{Context, Result, bail};
use rmcp::model::{CallToolResult, Role};
use serde::Serialize;

use oi_kit_providers::conversation::message::{Message, MessageContentBlock, ToolRequest, ToolResponse};

use crate::session_store::Record;

/// How a tool invocation ended.
///
/// A command's exit status and a tool's own failure are different things, and
/// so is a request that was never answered; collapsing them would lose the
/// distinction an analysis is being run to recover.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum InvocationOutcome {
    /// The command ran and reported an exit status.
    Exited {
        /// The exit status the command reported.
        code: i64,
        /// What the command wrote to standard output.
        stdout: String,
        /// What the command wrote to standard error.
        stderr: String,
    },
    /// The tool failed without producing an exit status.
    ToolFailed {
        /// What the log recorded as the reason.
        message: String,
    },
    /// The request was never answered.
    Unanswered,
}

/// One tool invocation recovered from a session log.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Invocation {
    /// The identifier the request and its response share.
    pub id: String,
    /// The name of the tool that was invoked.
    pub tool: String,
    /// The arguments the tool was invoked with.
    pub arguments: serde_json::Value,
    /// How the invocation ended.
    #[serde(flatten)]
    pub outcome: InvocationOutcome,
}

/// A session-level error, distinct from any command's exit status.
///
/// These describe the session rather than a command, so they are reported
/// separately rather than being folded into an invocation's outcome.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionError {
    /// The kind the log recorded for the error.
    pub kind: String,
    /// The message the log recorded for the error.
    pub message: String,
}

/// The trace recovered from one session log.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionTrace {
    /// The session identifier.
    pub id: String,
    /// When the session was created, in unix seconds.
    pub created_at: u64,
    /// The text of the message that initiated the session.
    pub task: Option<String>,
    /// The tool invocations, in the order they were made.
    pub invocations: Vec<Invocation>,
    /// The session-level errors, in the order they were recorded.
    pub session_errors: Vec<SessionError>,
}

/// Which sessions to trace from a directory.
#[derive(Clone, Debug, PartialEq)]
pub enum Selection {
    /// Every session in the directory.
    All,
    /// The first N sessions, in trace order.
    Count(usize),
    /// Only the named sessions.
    Named(Vec<String>),
}

/// Recover the trace from a single session log.
///
/// The final line is tolerated when it does not parse. The directory of session
/// logs holds the log of the session that is currently running, so its final
/// line can be partially written; a trace must be obtainable from a log that is
/// still being appended to. Anywhere else an unparseable record is fatal, since
/// a log this reader cannot understand must not be reported as an empty one.
pub fn trace_session(path: &Path) -> Result<SessionTrace> {
    let file = fs::File::open(path)
        .with_context(|| format!("cannot open session log {}", path.display()))?;
    let mut id: Option<String> = None;
    let mut created_at = 0;
    let mut task: Option<String> = None;
    let mut invocations: Vec<Invocation> = Vec::new();
    let mut session_errors: Vec<SessionError> = Vec::new();

    let lines: Vec<String> = BufReader::new(file)
        .lines()
        .collect::<std::result::Result<_, _>>()
        .with_context(|| format!("cannot read session log {}", path.display()))?;

    let last = lines.len().saturating_sub(1);
    for (index, line) in lines.iter().enumerate() {
        let Ok(record) = serde_json::from_str::<Record>(line) else {
            if index == last {
                continue;
            }
            bail!(
                "invalid session record at line {} of {}",
                index + 1,
                path.display()
            );
        };
        match record {
            Record::Created {
                id: session_id,
                created_at: when,
                ..
            } => {
                id = Some(session_id);
                created_at = when;
            }
            Record::Message { message } => {
                if task.is_none() && message.role == Role::User {
                    task = Some(text_of(&message));
                }
                for block in &message.content {
                    match block {
                        MessageContentBlock::ToolRequest(request) => {
                            invocations.push(invocation_of(request));
                        }
                        MessageContentBlock::ToolResponse(response) => {
                            apply_response(&mut invocations, response);
                        }
                        MessageContentBlock::Error(error) => {
                            session_errors.push(SessionError {
                                kind: kind_of(&error.kind),
                                message: error.message.clone(),
                            });
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    Ok(SessionTrace {
        id: id.context("session log carries no creation record")?,
        created_at,
        task,
        invocations,
        session_errors,
    })
}

/// Recover traces for the selected sessions in a directory.
///
/// Traces are ordered by creation time, ties broken by session identifier, so
/// that a selection of a count means the same thing on every run.
pub fn traces_in(directory: &Path, selection: &Selection) -> Result<Vec<SessionTrace>> {
    let mut traces = Vec::new();
    for entry in fs::read_dir(directory)
        .with_context(|| format!("cannot read session directory {}", directory.display()))?
    {
        let path = entry?.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl") {
            continue;
        }
        traces.push(trace_session(&path)?);
    }
    traces.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(select(traces, selection))
}

/// Reduce an ordered set of traces to the selected ones.
fn select(traces: Vec<SessionTrace>, selection: &Selection) -> Vec<SessionTrace> {
    match selection {
        Selection::All => traces,
        Selection::Count(count) => traces.into_iter().take(*count).collect(),
        Selection::Named(names) => traces
            .into_iter()
            .filter(|trace| names.contains(&trace.id))
            .collect(),
    }
}

/// Join the text a message carries, which is how a task is expressed.
fn text_of(message: &Message) -> String {
    message
        .content
        .iter()
        .filter_map(|block| match block {
            MessageContentBlock::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Record a request as an invocation, unanswered until its response arrives.
fn invocation_of(request: &ToolRequest) -> Invocation {
    match &request.tool_call {
        Ok(call) => Invocation {
            id: request.id.clone(),
            tool: call.name.to_string(),
            arguments: call
                .arguments
                .clone()
                .map_or(serde_json::Value::Null, serde_json::Value::Object),
            outcome: InvocationOutcome::Unanswered,
        },
        Err(error) => Invocation {
            id: request.id.clone(),
            tool: String::new(),
            arguments: serde_json::Value::Null,
            outcome: InvocationOutcome::ToolFailed {
                message: error.message.as_ref().to_string(),
            },
        },
    }
}

/// Attach a response to the invocation it answers, matched on the shared id.
fn apply_response(invocations: &mut [Invocation], response: &ToolResponse) {
    let outcome = match &response.tool_result {
        Ok(result) => outcome_of(result),
        Err(error) => InvocationOutcome::ToolFailed {
            message: error.message.as_ref().to_string(),
        },
    };
    if let Some(invocation) = invocations
        .iter_mut()
        .find(|invocation| invocation.id == response.id)
    {
        invocation.outcome = outcome;
    }
}

/// Read an invocation's outcome from the result the tool produced.
///
/// The exit status is carried as a typed field on `structuredContent` rather
/// than being recovered by parsing embedded text, so no string parsing is
/// involved here.
fn outcome_of(result: &CallToolResult) -> InvocationOutcome {
    let structured = result.structured_content.as_ref();
    match structured.and_then(|value| value.get("exit_code")).and_then(|code| code.as_i64()) {
        Some(code) => InvocationOutcome::Exited {
            code,
            stdout: string_of(structured, "stdout"),
            stderr: string_of(structured, "stderr"),
        },
        None => InvocationOutcome::ToolFailed {
            message: "the tool reported success without an exit status".to_owned(),
        },
    }
}

/// Read a string field from a structured result, treating absence as empty.
fn string_of(value: Option<&serde_json::Value>, key: &str) -> String {
    value
        .and_then(|value| value.get(key))
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_owned()
}

/// Name an error kind as the log spells it.
fn kind_of(kind: &oi_kit_provider_types::conversation::message::MessageErrorKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "other".to_owned())
}
