//! Guard against an assistant repeating itself.
//!
//! A looping assistant re-emits the same text turn after turn. This operation
//! inspects the trailing window of the conversation, digests each assistant
//! message, and reports the first exact repetition it finds. When it reports
//! one it emits a configured nudge, giving the agent a chance to break out of
//! the repetition.
//!
//! The window and the nudge text are constructor parameters. There is
//! deliberately no configuration-file, CLI, TOML or YAML surface for them,
//! matching the precedent set by [`crate::recoverability`].

use anyhow::Result;
use async_trait::async_trait;
use oi_kit_agent::operation::{
    Emitter, Operation, OperationResult, applied, messages_since_kickoff, not_applicable,
};
use oi_kit_provider_types::conversation::Conversation;
use oi_kit_provider_types::conversation::message::Message;
use oi_kit_provider_types::maybe_send::{MaybeSend, MaybeSync};
use rmcp::model::Role;
use sha2::{Digest, Sha256};

/// Operation note namespace for everything this operation records.
const OPERATION: &str = "duplicate_assistant_message";

/// Operation note key recording that a nudge has been issued.
const NUDGED: &str = "nudged";

/// How many nudges one conversation may accumulate before the guard stops
/// emitting them. Mirrors the retry ceiling in oi-kit-agent's empty-response
/// operation: nudging on every turn while the repetition persists is noise
/// rather than guidance.
const MAX_NUDGES: usize = 3;

/// Detects repeated assistant messages and nudges the agent away from them.
pub struct DuplicateAssistantMessageOperation {
    window: usize,
    nudge: String,
}

impl DuplicateAssistantMessageOperation {
    /// `window` is how many trailing messages to inspect. `nudge` is the text
    /// emitted when a repetition is found.
    pub fn new(window: usize, nudge: impl Into<String>) -> Self {
        Self {
            window,
            nudge: nudge.into(),
        }
    }
}

/// Streaming SHA-256 over the message text.
fn digest(text: &str) -> Vec<u8> {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher.finalize().to_vec()
}

/// The text of the first entry whose digest and text both repeat an earlier
/// entry. The digest is only a candidate: a collision is confirmed by
/// comparing the text, so only exact repetitions are reported.
fn first_repetition<'a>(entries: &[(&[u8], &'a str)]) -> Option<&'a str> {
    for (index, (digest, text)) in entries.iter().enumerate() {
        let repeats = entries[..index]
            .iter()
            .any(|(seen_digest, seen_text)| seen_digest == digest && seen_text == text);
        if repeats {
            return Some(text);
        }
    }
    None
}

/// The text of the first assistant message in the trailing window that exactly
/// repeats an earlier assistant message within that same window.
fn repeated_assistant_text(messages: &[Message], window: usize) -> Option<String> {
    let start = messages.len().saturating_sub(window);
    let entries: Vec<(Vec<u8>, String)> = messages[start..]
        .iter()
        .filter(|message| message.role == Role::Assistant)
        .map(|message| {
            let text = message.as_concat_text();
            (digest(&text), text)
        })
        .collect();
    let pairs: Vec<(&[u8], &str)> = entries
        .iter()
        .map(|(digest, text)| (digest.as_slice(), text.as_str()))
        .collect();
    first_repetition(&pairs).map(str::to_owned)
}

/// How many nudges this operation has already emitted into the conversation.
fn nudges_emitted(messages: &[Message]) -> usize {
    messages
        .iter()
        .filter(|message| {
            message.role == Role::User
                && !message.is_user_visible()
                && !message.is_tool_response()
                && message.metadata.operation_note(OPERATION, NUDGED).is_some()
        })
        .count()
}

#[async_trait]
impl<S, E> Operation<S, E> for DuplicateAssistantMessageOperation
where
    S: MaybeSend + MaybeSync + 'static,
    E: From<Message> + MaybeSend + 'static,
{
    fn name(&self) -> &'static str {
        OPERATION
    }

    async fn run(
        &self,
        _session: &S,
        conversation: &Conversation,
        _emit: &Emitter,
    ) -> Result<OperationResult<E>> {
        let messages = messages_since_kickoff(conversation)?;
        if repeated_assistant_text(messages, self.window).is_none() {
            return not_applicable();
        }
        if nudges_emitted(messages) >= MAX_NUDGES {
            return not_applicable();
        }
        let mut nudge = Message::user().with_text(self.nudge.clone()).agent_only();
        nudge
            .metadata
            .set_operation_note(OPERATION, NUDGED, serde_json::json!(true));
        applied([nudge.into()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Effect, apply_effect};
    use crate::session::{Session, session_with_log};
    use crate::session_store::Record;
    use oi_kit_agent::machine::MachineSession;
    use oi_kit_agent::operation::MachineEffect;
    use std::fs;
    use tokio_util::sync::CancellationToken;

    const NUDGE: &str = "You have repeated yourself. Try a different approach.";

    /// Route effects the way the machine does, so the validation exercises the
    /// production path rather than a copy that could drift from it.
    fn apply_operation_effects(session: &mut Session, result: OperationResult<Effect>) {
        if let OperationResult::Applied(step) = result {
            for mut effect in step.effects {
                effect.ensure_message_ids();
                apply_effect(session, &effect);
            }
        }
    }

    fn user(text: &str) -> Message {
        Message::user()
            .with_text(text)
            .with_generated_id_if_missing()
    }

    fn assistant(text: &str) -> Message {
        Message::assistant()
            .with_text(text)
            .with_generated_id_if_missing()
    }

    async fn run_once(
        operation: &DuplicateAssistantMessageOperation,
        session: &Session,
    ) -> OperationResult<Effect> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let emitter = Emitter::new(tx, CancellationToken::new());
        let conversation = session
            .conversation()
            .expect("a session should carry a conversation")
            .clone();
        operation
            .run(session, &conversation, &emitter)
            .await
            .expect("the operation should run")
    }

    #[tokio::test]
    async fn a_repeated_assistant_message_is_nudged_and_observable_in_the_session_log() {
        let (mut session, directory, path) = session_with_log(vec![
            user("please help me"),
            assistant("I cannot do that."),
            assistant("I cannot do that."),
        ]);
        let operation = DuplicateAssistantMessageOperation::new(4, NUDGE);

        let result = run_once(&operation, &session).await;
        assert!(
            matches!(result, OperationResult::Applied(_)),
            "a repetition should be reported"
        );
        apply_operation_effects(&mut session, result);

        let contents = fs::read_to_string(&path).expect("session log should be readable");
        let records: Vec<Record> = contents
            .lines()
            .map(|line| serde_json::from_str(line).expect("line should be a record"))
            .collect();
        assert!(
            records.iter().any(|record| matches!(
                record,
                Record::Message { message }
                    if message.role == Role::User
                        && !message.is_user_visible()
                        && message.as_concat_text() == NUDGE
            )),
            "the configured nudge should be observable in the session log"
        );

        fs::remove_dir_all(&directory).ok();
    }

    #[tokio::test]
    async fn distinct_assistant_messages_are_not_reported() {
        let (session, directory, _path) = session_with_log(vec![
            user("please help me"),
            assistant("first answer"),
            assistant("second answer"),
        ]);
        let operation = DuplicateAssistantMessageOperation::new(4, NUDGE);

        assert!(
            matches!(
                run_once(&operation, &session).await,
                OperationResult::NotApplicable
            ),
            "distinct assistant messages should not be reported"
        );

        fs::remove_dir_all(&directory).ok();
    }

    #[tokio::test]
    async fn a_repetition_outside_the_window_is_not_reported() {
        let (session, directory, _path) = session_with_log(vec![
            user("please help me"),
            assistant("I cannot do that."),
            assistant("something else"),
            assistant("and something else"),
            assistant("I cannot do that."),
        ]);
        // The window covers only the two trailing messages, so the repeated
        // text falls outside it.
        let operation = DuplicateAssistantMessageOperation::new(2, NUDGE);

        assert!(
            matches!(
                run_once(&operation, &session).await,
                OperationResult::NotApplicable
            ),
            "a repetition outside the window should not be reported"
        );

        fs::remove_dir_all(&directory).ok();
    }

    #[tokio::test]
    async fn nudges_stop_once_the_ceiling_is_reached() {
        let (mut session, directory, _path) = session_with_log(vec![
            user("please help me"),
            assistant("I cannot do that."),
            assistant("I cannot do that."),
        ]);
        let operation = DuplicateAssistantMessageOperation::new(8, NUDGE);

        for attempt in 1..=MAX_NUDGES {
            let result = run_once(&operation, &session).await;
            assert!(
                matches!(result, OperationResult::Applied(_)),
                "attempt {attempt} should be reported"
            );
            apply_operation_effects(&mut session, result);
        }

        assert!(
            matches!(
                run_once(&operation, &session).await,
                OperationResult::NotApplicable
            ),
            "the guard should stop nudging once the ceiling is reached"
        );

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn a_shared_digest_alone_is_not_a_repetition() {
        let shared = b"shared".as_slice();
        let entries = [(shared, "first"), (shared, "second"), (shared, "third")];

        assert_eq!(
            first_repetition(&entries),
            None,
            "a shared digest with differing text is not a repetition"
        );
    }

    #[test]
    fn a_shared_digest_with_matching_text_is_a_repetition() {
        let shared = b"shared".as_slice();
        let entries = [(shared, "first"), (shared, "second"), (shared, "first")];

        assert_eq!(
            first_repetition(&entries),
            Some("first"),
            "matching digest and text is a repetition"
        );
    }
}
