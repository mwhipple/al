//! Provide CLI UI.
//!
//! The means to interface with the system (Views/UIs) are
//! split out into the concept of UI. This makes use of the
//! concepts of Inputs and Sinks.
//!
//! UIs leverage compile-time polymorphism which seems sufficient.
//!
//! ## Input
//!
//! Inputs tend to be related to the main loops of programs,
//! and it therefore seems straightforward to have them
//! call into the system rather than expecting to be called
//! (reversion of control?).
//! Inputs therefore only exist as a concept only, but are
//! not more formally modeled.
//!
//! ## Sink
//!
//! A Sink receives output from the system, and therefore
//! needs to be attached somewhere to be called.
//! The trait is currently defined in [Runtime] but documented
//! here for cohesion with Input and to be alongside
//! the active implementation.
//!
//! The trait itself is [Sinker] which produces Sinks,
//! which is stolen from oi-kit/ngrc. The specifics needs
//! related to object lifespans will need further investigation,
//! but this contract should satisfy more cases regardless.
//!
//! Sink is used as a general term given that the underlying
//! contract is indifferent to how the outputs are used
//! (e.g., whether they are displayed), but more specific
//! terms may be used, such as [Rendererer] below.
//!
//! ## I/O Conventions
//!
//! Streams should be used according to POSIX standards:
//! <https://pubs.opengroup.org/onlinepubs/9799919799/>
//!
//! Any data expecting to pass to and from a typical user
//! should therefore make use of stdout and stdin respectively.
//! stderr should be used for ancillary messages or
//! failure type errors. From another perspective: any text that
//! fits within a session should use stdin/stdout, and anything
//! that falls outside of a session (including ungraceful
//! termination) should use stderr. If some error is handled,
//! it should likely be translated to an appropriate session message
//! sent over stdout, but could also be complemented by a
//! a stderr diagnostic (log) message.
use crate::recoverability::Recoverability;
use crate::runtime::{Runtime, Sinker};

use anyhow::Result;
use log::{error, info, warn};
use oi_kit_agent::{events::AgentEvent, machine::MachineSession};
use oi_kit_provider_types::conversation::message::MessageErrorKind;
use oi_kit_providers::conversation::message::MessageContent;
use std::io::{self, Error, Read, Write};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Process exit status used when a run ends on an unrecoverable error.
///
/// A normal exit is 0 and an `Err` returned from `main` is 1, so this is
/// distinct from both. It gives whatever drives `al` from a script a signal
/// that the run ended on an error that continuing could not recover from,
/// and that a subsequent session may be able to proceed.
///
/// The value follows `EX_TEMPFAIL` from sysexits.h, which carries the same
/// "failed here, but retrying elsewhere may succeed" meaning.
pub const EXIT_UNRECOVERABLE_ERROR: i32 = 75;

/// What to do after a turn ended in an error.
///
/// This is separated from [cli_input] so the decision can be exercised
/// without a model and without running [std::process::exit].
#[derive(Debug, PartialEq, Eq)]
enum ErrorAction {
    /// The session may continue, so the user is invited to send another message.
    Continue,
    /// The run must end, exiting with [EXIT_UNRECOVERABLE_ERROR].
    EndRun,
}

/// The recoverability policy for this instance.
///
/// A context overflow ends the run while every other kind may continue. This
/// is instance configuration rather than a default on the handler itself, so
/// that [Recoverability] stays indifferent to specific error kinds and the
/// full policy is present during construction.
///
/// It is supplied to the [Runtime] as well, because the same policy now
/// configures the state-machine operation that stops the run.
pub(crate) fn instance_recoverability() -> Recoverability {
    Box::new(|kind| !matches!(kind, MessageErrorKind::ContextLengthExceeded))
}

/// Decide what to do after `kind` was observed as a trailing error.
///
/// The classification comes entirely from `recoverability`, so no error kind
/// is special-cased here and the behavior can be adjusted programmatically.
fn error_action(kind: &MessageErrorKind, recoverability: &Recoverability) -> ErrorAction {
    if recoverability(kind) {
        ErrorAction::Continue
    } else {
        ErrorAction::EndRun
    }
}

/// Produce an input driven by the CLI
/// which will call `runtime` and respect `cancel`.
///
/// This currently makes use of standard streams
/// (which could presumably be redirected).
pub async fn cli_input<S: Sinker>(
    mut runtime: Runtime<S>,
    cancel: CancellationToken,
) -> Result<()> {
    let recoverability = instance_recoverability();
    let mut lines = stdin_lines();
    let mut unrecoverable: Option<MessageErrorKind> = None;
    loop {
        if cancel.is_cancelled() {
            break;
        }

        // Retrieve prompt (or cancel).
        print!("\n> ");
        io::stdout().flush()?;
        let prompt = match tokio::select! {
            biased; // prefer options in order listed.
            _ = cancel.cancelled() => break,
            line = lines.recv() => line,
        } {
            Some(line) => line?,
            None => break,
        };
        // Skip empty prompts.
        if prompt.trim().is_empty() {
            continue;
        }
        let session = runtime
            .process_from_user(&prompt)
            .await
            .map_err(anyhow::Error::from)?;
        if let Some(kind) = session
            .conversation()
            .and_then(|conv| conv.last().and_then(|message| message.error_kind()))
        {
            match error_action(&kind, &recoverability) {
                ErrorAction::EndRun => {
                    unrecoverable = Some(kind);
                    break;
                }
                ErrorAction::Continue => {
                    println!("Request failed. Send another message to retry.");
                }
            }
        }
    }

    if let Some(kind) = unrecoverable {
        // `process_from_user` has already settled the renderer, and the
        // renderer has already shown the error itself (including the
        // context-length guidance), so this is an ancillary diagnostic on
        // stderr rather than a session message. It deliberately does not
        // suggest retrying, which would contradict that rendering.
        eprintln!("Unrecoverable error ({kind:?}); ending the run.");
        // Release the provider (and with it the backend context) before
        // exiting, so that process teardown does not run the backend's
        // cleanup assertions against a context that is still in use.
        drop(runtime);
        std::process::exit(EXIT_UNRECOVERABLE_ERROR);
    }

    Ok(())
}

/// Spawn to provide more controlled handling of interrupts
/// to allow exiting without blocking the stdin task.
///
/// Only one line is queued ahead of the current turn.
fn stdin_lines() -> tokio::sync::mpsc::Receiver<io::Result<String>> {
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    std::thread::spawn(move || {
        let mut input = vec![];
        let _ = match io::stdin().lock().read_to_end(&mut input) {
            Err(e) => tx.blocking_send(Err(e)),
            Ok(_) => match str::from_utf8(&input) {
                Ok(input_string) => tx.blocking_send(Ok(input_string.to_string())),
                Err(e) => tx.blocking_send(Err(std::io::Error::other(e))),
            },
        };
    });
    rx
}

/// Provide a [Sinker] to render output in the CLI.
///
/// A Rendererer produces a Renderer.
pub struct Rendererer;

impl Sinker for Rendererer {
    fn sink(&self, mut rx: UnboundedReceiver<AgentEvent>) -> JoinHandle<Result<(), Error>> {
        tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                info!("Rendering event");
                if let AgentEvent::Message(message) = event {
                    for content in message.content {
                        match content {
                            MessageContent::Text(text) => {
                                print!("{}", text.text);
                                io::stdout().flush()?;
                            }
                            MessageContent::Error(error) => {
                                error!("{:?}", error);
                                match error.kind {
                                    MessageErrorKind::ContextLengthExceeded => println!(
                                        "{}\n\n See: https://github.com/mwhipple/al/discussions/37",
                                        error.message
                                    ),
                                    _ => println!("\n{}", error.message),
                                }
                            }
                            MessageContent::SystemNotification(note) => {
                                info!("Notification: {}", note.msg);
                                println!("\n{}", note.msg);
                            }
                            MessageContent::ToolRequest(req) => {
                                println!("Invoking {:?}", req);
                            }
                            MessageContent::ToolResponse(_) => {}
                            _ => {
                                warn!("Unsupported event: {}", content);
                            }
                        }
                    }
                }
            }
            println!();
            Ok::<_, io::Error>(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// End-to-end verification can only produce the error the backend
    /// actually raises (a context overflow), so the recoverable corner
    /// case is exercised here by supplying the predicate directly.
    #[test]
    fn unrecoverable_errors_end_the_run() {
        let recoverability = instance_recoverability();
        assert_eq!(
            error_action(&MessageErrorKind::ContextLengthExceeded, &recoverability),
            ErrorAction::EndRun
        );
    }

    #[test]
    fn recoverable_errors_keep_the_session_going() {
        let recoverability = instance_recoverability();
        for kind in [
            MessageErrorKind::Authentication,
            MessageErrorKind::CreditsExhausted,
            MessageErrorKind::ResourceExhausted,
            MessageErrorKind::Other,
        ] {
            assert_eq!(
                error_action(&kind, &recoverability),
                ErrorAction::Continue,
                "{kind:?} should not end the run"
            );
        }
    }

    #[test]
    fn a_supplied_predicate_can_make_the_overflow_recoverable() {
        let recoverability: Recoverability = Box::new(|_| true);
        assert_eq!(
            error_action(&MessageErrorKind::ContextLengthExceeded, &recoverability),
            ErrorAction::Continue,
            "the decision should follow the supplied configuration"
        );
    }
}
