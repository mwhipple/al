//! Guard against an assistant repeating itself.
//!
//! A looping assistant re-emits the same text turn after turn. This operation
//! inspects the trailing window of the conversation, digests each assistant
//! message, and reports a repetition only when the most recent assistant
//! message exactly repeats an earlier one. A repetition that a later, distinct
//! message has already superseded carries no clear implication that the agent
//! is looping, so it is not reported. When a repetition is reported the
//! operation emits a configured nudge, giving the agent a chance to break out
//! of it.
//!
//! The window and the nudge text are constructor parameters. There is
//! deliberately no configuration-file, CLI, TOML or YAML surface for them,
//! matching the precedent set by [`crate::recoverability`].

use anyhow::Result;
use async_trait::async_trait;
use oi_kit_agent::operation::{
    Emitter, Operation, OperationResult, applied, messages_since_kickoff, not_applicable,
};
use oi_kit_provider_types::{
    conversation::{Conversation, message::Message},
    maybe_send::{MaybeSend, MaybeSync},
};
use rmcp::model::Role;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// This is the name of this operation.
const OPERATION: &str = "duplicate_assistant_message";

/// This operation detects repeated assistant messages and nudges the agent
/// away from them.
pub struct DuplicateAssistantMessageOperation {
    window: usize,
    nudge: String,
    digests: Mutex<DigestCache>,
}

impl DuplicateAssistantMessageOperation {
    /// `window` is how many trailing messages to inspect. `nudge` is the text
    /// emitted when a repetition is found.
    pub fn new(window: usize, nudge: impl Into<String>) -> Self {
        Self {
            window,
            nudge: nudge.into(),
            digests: Mutex::new(DigestCache::new()),
        }
    }
}

/// Digest the message text with streaming SHA-256.
fn digest(text: &str) -> Vec<u8> {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher.finalize().to_vec()
}

/// Digests retained across checks, keyed by message id.
///
/// A digest only pays for itself if a later check can reuse it, so this cache
/// is what makes digesting worthwhile rather than an extra pass over the text
/// on every turn. Entries are keyed by message id and pruned to the messages
/// currently in the window, which bounds the cache by the window size.
struct DigestCache {
    digests: HashMap<String, Vec<u8>>,
}

impl DigestCache {
    fn new() -> Self {
        Self {
            digests: HashMap::new(),
        }
    }

    /// Return the digest of `text`, reusing the digest already held for the
    /// message when it carries an id that has been seen before. A message
    /// without an id cannot be keyed, so its digest is computed and not
    /// retained, which keeps the result independent of the cache.
    fn digest_of(&mut self, message: &Message, text: &str) -> Vec<u8> {
        match message.id.as_deref() {
            Some(id) => self
                .digests
                .entry(id.to_owned())
                .or_insert_with(|| digest(text))
                .clone(),
            None => digest(text),
        }
    }

    /// Drop the digests of messages that are no longer in the window.
    fn retain_window(&mut self, window: &[Message]) {
        let retained: HashSet<&str> = window
            .iter()
            .filter(|message| message.role == Role::Assistant)
            .filter_map(|message| message.id.as_deref())
            .collect();
        self.digests.retain(|id, _| retained.contains(id.as_str()));
    }
}

/// Return the text of the last entry when its digest and text both repeat an
/// earlier entry. Only the trailing entry is considered, because a repetition
/// that a later, distinct message has superseded carries no clear implication
/// that the agent is looping. The digest is only a candidate: a collision is
/// confirmed by comparing the text, so only exact repetitions are reported.
fn trailing_repetition<'a>(entries: &[(&[u8], &'a str)]) -> Option<&'a str> {
    let (last, earlier) = entries.split_last()?;
    let (last_digest, last_text) = *last;
    let repeats = earlier
        .iter()
        .any(|(seen_digest, seen_text)| *seen_digest == last_digest && *seen_text == last_text);
    repeats.then_some(last_text)
}

/// Return the text of the most recent assistant message in the trailing window
/// when it exactly repeats an earlier assistant message within that same
/// window.
fn repeated_assistant_text(
    messages: &[Message],
    window: usize,
    cache: &mut DigestCache,
) -> Option<String> {
    let start = messages.len().saturating_sub(window);
    let trailing = &messages[start..];
    let entries: Vec<(Vec<u8>, String)> = trailing
        .iter()
        .filter(|message| message.role == Role::Assistant)
        .map(|message| {
            let text = message.as_concat_text();
            (cache.digest_of(message, &text), text)
        })
        .collect();
    cache.retain_window(trailing);
    let pairs: Vec<(&[u8], &str)> = entries
        .iter()
        .map(|(digest, text)| (digest.as_slice(), text.as_str()))
        .collect();
    trailing_repetition(&pairs).map(str::to_owned)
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
        let mut digests = self.digests.lock().unwrap();
        if repeated_assistant_text(messages, self.window, &mut digests).is_none() {
            return not_applicable();
        }
        let nudge = Message::user().with_text(self.nudge.clone()).agent_only();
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
    async fn a_repetition_superseded_by_a_distinct_message_is_not_reported() {
        let (session, directory, _path) = session_with_log(vec![
            user("please help me"),
            assistant("I cannot do that."),
            assistant("I cannot do that."),
            assistant("Actually I can."),
        ]);
        let operation = DuplicateAssistantMessageOperation::new(4, NUDGE);

        assert!(
            matches!(
                run_once(&operation, &session).await,
                OperationResult::NotApplicable
            ),
            "a repetition superseded by a distinct most recent message should not be reported"
        );

        fs::remove_dir_all(&directory).ok();
    }

    #[tokio::test]
    async fn a_repetition_at_the_most_recent_message_is_reported() {
        let (session, directory, _path) = session_with_log(vec![
            user("please help me"),
            assistant("I cannot do that."),
            assistant("Attempting..."),
            assistant("I cannot do that."),
        ]);
        let operation = DuplicateAssistantMessageOperation::new(4, NUDGE);

        assert!(
            matches!(
                run_once(&operation, &session).await,
                OperationResult::Applied(_)
            ),
            "a repetition at the most recent assistant message should be reported"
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

    #[test]
    fn a_shared_digest_alone_is_not_a_repetition() {
        let shared = b"shared".as_slice();
        let entries = [(shared, "first"), (shared, "second"), (shared, "third")];

        assert_eq!(
            trailing_repetition(&entries),
            None,
            "a shared digest with differing text is not a repetition"
        );
    }

    #[test]
    fn a_shared_digest_with_matching_text_is_a_repetition() {
        let shared = b"shared".as_slice();
        let entries = [(shared, "first"), (shared, "second"), (shared, "first")];

        assert_eq!(
            trailing_repetition(&entries),
            Some("first"),
            "matching digest and text is a repetition"
        );
    }

    #[test]
    fn a_digest_is_reused_across_checks_for_the_same_message_id() {
        let mut cache = DigestCache::new();
        let message = assistant("first text");

        let first = cache.digest_of(&message, "first text");
        // Asking for a different text under the same id must return the digest
        // already held, which is only possible if the digest was reused rather
        // than recomputed.
        let second = cache.digest_of(&message, "entirely different text");

        assert_eq!(first, second, "the cached digest should be reused");
        assert_ne!(
            first,
            digest("entirely different text"),
            "a reused digest should not be the digest of the new text"
        );
    }

    #[test]
    fn a_message_without_an_id_is_not_retained() {
        let mut cache = DigestCache::new();
        let mut message = assistant("text");
        message.id = None;

        let computed = cache.digest_of(&message, "text");

        assert_eq!(computed, digest("text"));
        assert!(
            cache.digests.is_empty(),
            "a message that cannot be keyed should not be retained"
        );
    }

    #[test]
    fn digests_aged_out_of_the_window_are_dropped() {
        let mut cache = DigestCache::new();
        let aged_out = assistant("aged out");
        let current = assistant("current");
        cache.digest_of(&aged_out, "aged out");
        cache.digest_of(&current, "current");

        cache.retain_window(std::slice::from_ref(&current));

        assert_eq!(
            cache.digests.len(),
            1,
            "only the message still in the window should be retained"
        );
        assert!(cache.digests.contains_key(current.id.as_deref().unwrap()));
    }

    #[tokio::test]
    async fn a_repeated_assistant_message_is_reported_on_a_repeated_check() {
        let (session, directory, _path) = session_with_log(vec![
            user("please help me"),
            assistant("I cannot do that."),
            assistant("I cannot do that."),
        ]);
        let operation = DuplicateAssistantMessageOperation::new(4, NUDGE);

        // The second check runs over the same messages, so it exercises the
        // cached-digest path rather than recomputing every digest.
        assert!(
            matches!(
                run_once(&operation, &session).await,
                OperationResult::Applied(_)
            ),
            "a repetition should be reported on the first check"
        );
        assert!(
            matches!(
                run_once(&operation, &session).await,
                OperationResult::Applied(_)
            ),
            "a repetition should still be reported when digests are reused"
        );

        fs::remove_dir_all(&directory).ok();
    }
}
