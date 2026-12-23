//! Apply context compaction to a session.
//!
//! Compaction is a specialized use of a conversation: it replaces the whole
//! conversation with a summary rather than appending to it. That knowledge
//! belongs here rather than in [crate::session], whose responsibility is the
//! conversation itself. The session module provides the conversation level
//! mutators this module builds on, and the direction is one way: compaction
//! references sessions, and sessions do not reference compaction.
//!
//! Two entry points are provided. [SessionCompaction] adapts a session to
//! receive the result of [oi_kit_context_management::compact], which writes
//! back through [CompactionOutput]. [exceeds_compaction_threshold] decides
//! whether a conversation has outgrown its allocated window.
//!
//! Neither is reached from production code today. The machine drives
//! compaction through [oi_kit_agent::compaction::CompactionOperation], which
//! makes its own threshold comparison and routes the result back through
//! [crate::runtime]. They are kept because the ticket plan calls for them and
//! because they describe the decision the operation makes internally.
use crate::session::Session;
use log::debug;
use oi_kit_context_management::{CompactionOutput, DEFAULT_COMPACTION_THRESHOLD};
use oi_kit_providers::conversation::{Conversation, message::Message, token_usage::ProviderUsage};
use std::num::NonZero;

/// Replace the conversation of `session` with a compacted form.
///
/// The summary stands in for the prior history, so the conversation is
/// replaced rather than appended to.
pub fn apply_compaction(session: &mut Session, summary: Message) {
    session.replace_conversation(Conversation::new_unvalidated(vec![
        summary.with_generated_id_if_missing(),
    ]));
}

/// Route a compaction result into a [Session].
///
/// [oi_kit_context_management::compact] writes back through
/// [CompactionOutput], so this adapts a session to receive the summary that
/// [apply_compaction] installs.
pub struct SessionCompaction<'a> {
    /// The session receiving the compacted form.
    session: &'a mut Session,
}

impl<'a> SessionCompaction<'a> {
    /// Adapt `session` to receive a compaction result.
    pub fn new(session: &'a mut Session) -> Self {
        Self { session }
    }
}

impl CompactionOutput for SessionCompaction<'_> {
    fn set_summary(&mut self, summary: Message) {
        apply_compaction(self.session, summary);
    }

    fn set_usage(&mut self, _usage: ProviderUsage) {
        // The session log carries no usage record in production, so there is
        // nowhere for this to land. Populating Record::Usage is out of scope.
        debug!("Compaction usage is not recorded in the session log");
    }
}

/// Decide whether a conversation has outgrown its allocated context window.
///
/// Compaction is selected when the tokens already in use exceed
/// [DEFAULT_COMPACTION_THRESHOLD] of the window allocated for the run. Below
/// that the conversation still fits, and summarizing would discard context
/// that is still useful; above it the window is close enough that the next
/// request is likely to overflow.
///
/// The comparison is strictly greater, matching the threshold comparison the
/// compaction crate makes for itself, so a conversation sitting exactly on the
/// threshold is not compacted.
///
/// A `None` window means no size was allocated for the run, so there is
/// nothing to compare against and compaction is not selected.
pub fn exceeds_compaction_threshold(tokens: usize, context_size: Option<NonZero<u32>>) -> bool {
    context_size.is_some_and(|size| {
        let fraction = tokens as f64 / size.get() as f64;
        debug!("Context usage is {fraction:.2} of the allocated window");
        fraction > DEFAULT_COMPACTION_THRESHOLD
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Effect, apply_effect};
    use crate::session::{Session, session_with_log};
    use crate::session_store::Record;
    use crate::token_estimator::CharacterTokenEstimator;
    use async_trait::async_trait;
    use oi_kit_agent::compaction::CompactionOperation;
    use oi_kit_agent::machine::MachineSession;
    use oi_kit_agent::operation::{Emitter, MachineEffect, Operation, OperationResult};
    use oi_kit_context_management::{CompactionModel, compact};
    use oi_kit_provider_types::errors::ProviderError;
    use oi_kit_providers::conversation::message::MessageMetadata;
    use oi_kit_providers::conversation::token_usage::Usage;
    use std::fs;
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    #[test]
    fn applying_a_compaction_result_replaces_the_conversation_and_logs_the_summary() {
        let (mut session, directory, path) = session_with_log(vec![
            Message::user().with_text("first"),
            Message::user().with_text("second"),
        ]);

        let summary = Message::user()
            .with_text("a summary of the prior history")
            .with_metadata(MessageMetadata::agent_only().with_compaction_summary());
        apply_compaction(&mut session, summary);

        let conversation = session
            .conversation()
            .expect("a session should carry a conversation");
        assert_eq!(
            conversation.len(),
            1,
            "the summary should stand in for the prior history"
        );
        assert!(
            conversation
                .last()
                .expect("a compacted conversation should hold a message")
                .is_compaction_summary(),
            "the retained message should be marked as a compaction summary"
        );

        let contents = fs::read_to_string(&path).expect("session log should be readable");
        let records: Vec<Record> = contents
            .lines()
            .map(|line| serde_json::from_str(line).expect("line should be a record"))
            .collect();
        match records.last().expect("the log should hold a record") {
            Record::Message { message } => assert!(
                message.is_compaction_summary(),
                "the logged message should be the compaction summary"
            ),
            _ => panic!("the summary should be logged as a message record"),
        }

        fs::remove_dir_all(&directory).ok();
    }

    /// A model that returns a fixed summary, standing in for a real provider.
    struct StubModel;

    #[async_trait]
    impl CompactionModel for StubModel {
        async fn complete(
            &self,
            _system: &str,
            _messages: &[Message],
        ) -> Result<(Message, ProviderUsage), ProviderError> {
            Ok((
                Message::assistant().with_text("a summary of the prior history"),
                ProviderUsage::new("stub".to_string(), Usage::default()),
            ))
        }
    }

    #[tokio::test]
    async fn compacting_a_session_leaves_a_summary_marked_as_compaction() {
        let (mut session, directory, _path) = session_with_log(vec![
            Message::user().with_text("first"),
            Message::user().with_text("second"),
        ]);

        let messages = session
            .conversation()
            .expect("a session should carry a conversation")
            .messages()
            .clone();
        let mut output = SessionCompaction::new(&mut session);
        compact(&StubModel, None, &messages, &mut output)
            .await
            .expect("compaction should succeed");

        let conversation = session
            .conversation()
            .expect("a session should carry a conversation");
        assert_eq!(
            conversation.len(),
            1,
            "the summary should stand in for the prior history"
        );
        let summary = conversation
            .last()
            .expect("a compacted conversation should hold a message");
        assert!(
            summary.is_compaction_summary(),
            "the retained message should carry the compaction summary metadata"
        );
        assert_eq!(summary.as_concat_text(), "a summary of the prior history");

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn compaction_is_skipped_below_the_threshold_and_selected_above_it() {
        let window = NonZero::new(1000).expect("a test window should be non-zero");

        assert!(
            !exceeds_compaction_threshold(799, Some(window)),
            "a conversation under the threshold still fits and should not be compacted"
        );
        assert!(
            exceeds_compaction_threshold(801, Some(window)),
            "a conversation over the threshold should be compacted"
        );
    }

    #[test]
    fn a_conversation_sitting_on_the_threshold_is_not_compacted() {
        let window = NonZero::new(1000).expect("a test window should be non-zero");
        let on_threshold = (1000.0 * DEFAULT_COMPACTION_THRESHOLD) as usize;

        assert!(
            !exceeds_compaction_threshold(on_threshold, Some(window)),
            "the comparison is strictly greater, so reaching the threshold is not enough"
        );
    }

    #[test]
    fn compaction_is_not_selected_without_an_allocated_window() {
        assert!(
            !exceeds_compaction_threshold(usize::MAX, None),
            "with no window allocated there is nothing to compare against"
        );
    }
    /// A context window small enough that the sample conversation is over the
    /// compaction threshold.
    const CONTEXT_LIMIT: usize = 100;

    /// Route the effects an operation produced through the routing the machine
    /// uses, including the identifier pass the machine makes before applying.
    ///
    /// Skipping the identifier pass would let the test exercise a path the
    /// machine never takes, so it is reproduced here rather than omitted.
    fn apply_operation_effects(session: &mut Session, result: OperationResult<Effect>) {
        if let OperationResult::Applied(step) = result {
            for mut effect in step.effects {
                effect.ensure_message_ids();
                apply_effect(session, &effect);
            }
        }
    }

    /// Drive the compaction operation the machine runs and confirm the summary
    /// it produces is observable in the session log.
    ///
    /// This is the validation the ticket asks for: whether compaction ran is
    /// readable from `sessions/<id>.jsonl` without new instrumentation. The
    /// model is stubbed so no provider is reached, but the operation, the
    /// estimator, the effect routing and the log are the production ones.
    ///
    /// In-band compaction is a two pass protocol. The first pass finds the
    /// conversation over the threshold and asks for a summary; the reply the
    /// model would have produced stands in for the inference step, and the
    /// second pass harvests it and replaces the conversation.
    #[tokio::test]
    async fn compaction_driven_by_the_operation_is_observable_in_the_session_log() {
        let (mut session, directory, path) = session_with_log(vec![
            Message::user()
                .with_text("first ".repeat(60))
                .with_generated_id_if_missing(),
            Message::assistant()
                .with_text("second ".repeat(60))
                .with_generated_id_if_missing(),
            Message::user()
                .with_text("third ".repeat(60))
                .with_generated_id_if_missing(),
        ]);

        let operation = CompactionOperation::new(
            Arc::new(StubModel),
            Arc::new(CharacterTokenEstimator),
            CONTEXT_LIMIT,
            DEFAULT_COMPACTION_THRESHOLD,
        );
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let emitter = Emitter::new(tx, CancellationToken::new());

        let conversation = session
            .conversation()
            .expect("a session should carry a conversation")
            .clone();
        let requested = operation
            .run(&session, &conversation, &emitter)
            .await
            .expect("the operation should run");
        apply_operation_effects(&mut session, requested);
        assert!(
            session
                .conversation()
                .expect("a session should carry a conversation")
                .len()
                > 3,
            "the first pass should append a request to the conversation"
        );

        // The reply the model produces in band, standing in for inference.
        session.append_message(Message::assistant().with_text("a summary of the prior history"));

        let conversation = session
            .conversation()
            .expect("a session should carry a conversation")
            .clone();
        let compacted = operation
            .run(&session, &conversation, &emitter)
            .await
            .expect("the operation should run");
        apply_operation_effects(&mut session, compacted);

        let contents = fs::read_to_string(&path).expect("session log should be readable");
        let records: Vec<Record> = contents
            .lines()
            .map(|line| serde_json::from_str(line).expect("line should be a record"))
            .collect();
        assert!(
            records.iter().any(|record| matches!(
                record,
                Record::Message { message } if message.is_compaction_summary()
            )),
            "the compaction summary should be observable in the session log"
        );

        fs::remove_dir_all(&directory).ok();
    }
}
