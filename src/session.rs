//! Model an inference session.
//!
//! This is also being used to attempt to drive some separation
//! between inference instantiation and subsequent interactions
//! while also hoping to extend some of the coherence for some
//! underlying concepts: a single configuration should produce
//! a session which can then inform subsequent logic.
//!
//! A wrinkle in the above is working through some of the
//! multi-threading concerns while also satisfying some of
//! related type constraints.
//!
//! This started off as cribbing from `ngrc`, but elides
//! the store construct to reduce the conceptual overhead.
//! Persistence could be added through some form of decoration.
//!
//! In the current state this could be folded into the `runtime`
//! module, but is left separate for future persistency.
//!
//! As implied below, this is used by the oi-kit StateMachine,
//! and specifically seems to inform some of the state transitions.
//! The specifics of this should be documented as it is discovered,
//! but the immediate takeaway is that session is logically
//! significant and should be kept in decent shape.
//!
//! This module depends on [crate::session_store] to describe a session.
use crate::session_store::{NoopStore, Record, SessionLog, SessionMetadata, SessionStore};
use anyhow::Result;
use log::{debug, error, trace};
use oi_kit_agent::machine::MachineSession;
use oi_kit_context_management::{CompactionOutput, DEFAULT_COMPACTION_THRESHOLD};
use oi_kit_providers::{
    base::Provider,
    conversation::{
        Conversation,
        message::Message,
        token_usage::ProviderUsage,
    },
    model::ModelConfig,
};
use std::{
    collections::HashSet,
    num::NonZero,
    path::PathBuf,
    sync::{Arc, Mutex},
};

/// Capture some of the more mutable data and align with some traits.
// Clone helps provides sane Mutex behavior.
#[derive(Clone)]
pub struct Session {
    /// Record the session and enable [MachineSession] use.
    conversation: Conversation,
    /// Track the current working directory.
    pub cwd: PathBuf,
    /// Record the identifier for the execution (to support [MachineSession]).
    pub id: String,
    /// Append records to the session log.
    ///
    /// This is shared rather than owned so that the clones taken to snapshot
    /// a session still refer to the same log, while [Session::append_message]
    /// can still reach it through `&mut self`.
    ///
    /// This is a [SessionLog] rather than a [SessionStore] so that a session
    /// with no configured storage directory can hold a [NoopStore] instead.
    store: Arc<Mutex<Box<dyn SessionLog + Send>>>,
}
impl Session {
    /// Apply the provided `message` to the session.
    ///
    /// The message is also appended to the session log. A failure to persist
    /// is reported rather than propagated, since the conversation remains
    /// usable regardless of whether the log could be written.
    pub fn append_message(&mut self, message: Message) {
        debug!("Appending to session {:?}", message);
        let message = message.with_generated_id_if_missing();
        self.conversation.push(message.clone());
        debug!("Conversation length {}", self.conversation.len());
        trace!("Conversation:\n {:?}", &self.conversation);
        match self.store.lock() {
            Ok(mut store) => {
                if let Err(e) = store.write_records(&[Record::Message { message }]) {
                    error!("Failed to append to the session log: {e}");
                }
            }
            Err(e) => error!("The session log is poisoned: {e}"),
        }
    }

    /// Replace the conversation with `conversation`.
    ///
    /// Compaction produces a whole replacement rather than a single message: the
    /// prior history is retained but hidden from the agent, and the summary,
    /// continuation and reissued prompt are appended to it. Every message the
    /// replacement does not already hold is written to the log, so the summary
    /// is recorded without duplicating the history it stands in for.
    ///
    /// Persistence follows [Session::append_message]: a failure to persist is
    /// reported rather than propagated, since the conversation remains usable
    /// regardless of whether the log could be written.
    ///
    /// The log is append-only and carries no record that removes messages, so
    /// it retains the messages compacted away while the conversation does not.
    /// Replaying the log therefore yields the full history plus the summary.
    /// That divergence is inert while resuming a session is out of scope, and
    /// is recorded here so it is not discovered late.
    pub fn replace_conversation(&mut self, conversation: Conversation) {
        let retained: HashSet<&str> = self
            .conversation
            .messages()
            .iter()
            .filter_map(|message| message.id.as_deref())
            .collect();
        let added: Vec<Record> = conversation
            .messages()
            .iter()
            .filter(|message| match message.id.as_deref() {
                Some(id) => !retained.contains(id),
                None => true,
            })
            .map(|message| Record::Message {
                message: message.clone(),
            })
            .collect();

        self.conversation = conversation;
        debug!("Conversation replaced with length {}", self.conversation.len());

        if added.is_empty() {
            return;
        }
        match self.store.lock() {
            Ok(mut store) => {
                if let Err(e) = store.write_records(&added) {
                    error!("Failed to append to the session log: {e}");
                }
            }
            Err(e) => error!("The session log is poisoned: {e}"),
        }
    }

    /// Replace the conversation with a compacted form.
    ///
    /// The summary stands in for the prior history, so the conversation is
    /// replaced rather than appended to.
    pub fn apply_compaction(&mut self, summary: Message) {
        self.replace_conversation(Conversation::new_unvalidated(vec![
            summary.with_generated_id_if_missing(),
        ]));
    }

    /// Change the visibility of the message identified by `message_id`.
    ///
    /// Compaction archives the exchange it summarized and re-reveals a prompt it
    /// abandoned, so visibility is part of the compacted result rather than a
    /// presentation concern. The log is append-only and carries no record that
    /// revises a message, so this is not persisted.
    pub fn set_message_visibility(
        &mut self,
        message_id: &str,
        user_visible: bool,
        agent_visible: bool,
    ) {
        match self.message_mut(message_id) {
            Some(message) => {
                message.metadata.user_visible = user_visible;
                message.metadata.agent_visible = agent_visible;
            }
            None => debug!("No message {message_id} in the conversation"),
        }
    }

    /// Record an operation note on the message identified by `message_id`.
    ///
    /// The in-band compaction path reads its request note back off the
    /// conversation to harvest the reply, so dropping this would silently break
    /// it. As with visibility, the log carries no record that revises a message.
    pub fn set_message_operation_note(
        &mut self,
        message_id: &str,
        operation: &str,
        key: &str,
        value: serde_json::Value,
    ) {
        match self.message_mut(message_id) {
            Some(message) => message.metadata.set_operation_note(operation, key, value),
            None => debug!("No message {message_id} in the conversation"),
        }
    }

    /// Find the message identified by `message_id` within the conversation.
    fn message_mut(&mut self, message_id: &str) -> Option<&mut Message> {
        self.conversation
            .messages_mut()
            .iter_mut()
            .find(|message| message.id.as_deref() == Some(message_id))
    }
}

/// Route a compaction result into a [Session].
///
/// [oi_kit_context_management::compact] writes back through
/// [CompactionOutput], so this adapts a session to receive the summary that
/// [Session::apply_compaction] installs.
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
        self.session.apply_compaction(summary);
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

/// Capture the execution environment.
///
/// This includes relatively immutable content,
/// along with the Session that requires additional controls.
///
/// This object itself should only provide methods that
/// do not introduce mutability.
///
/// The provide will use a dynamic reference to match
/// signatures in oi-kit
///
/// Many of the original ideas behind how responsibilities
/// would be divied up may not fit within oi-kit expectations -
/// so that should all be revisited at some point.
pub struct ExecutionEnvironment {
    /// Record the model configuration used for the session.
    model_config: ModelConfig,
    /// Provide access to the provider used for this execution.
    provider: Arc<dyn Provider>,
    /// Record ongoing session information.
    session: Arc<Mutex<Session>>,
}

impl ExecutionEnvironment {
    /// Initialize a session for the current environment,
    /// using the provided `provider` and `model_config` for inference.
    ///
    /// The session log is created here and the session identifier is taken
    /// from it, so that the identifier and the log cannot drift apart.
    ///
    /// Where `directory` is `None` no log is written and a [NoopStore] is
    /// used instead, so the identifier still comes from the store.
    pub fn start_session<P: Provider + 'static>(
        provider: P,
        model_config: ModelConfig,
        cwd: PathBuf,
        directory: Option<PathBuf>,
        metadata: SessionMetadata,
    ) -> Result<Self> {
        let store: Box<dyn SessionLog + Send> = match directory {
            Some(directory) => Box::new(SessionStore::create(&directory, metadata)?),
            None => Box::new(NoopStore::new()),
        };
        let id = store.id().to_string();
        Ok(ExecutionEnvironment {
            model_config,
            provider: Arc::new(provider),
            session: Arc::new(Mutex::new(Session {
                conversation: Conversation::empty(),
                cwd,
                id,
                store: Arc::new(Mutex::new(store)),
            })),
        })
    }

    /// Provide the configured model config.
    pub fn model_config(&self) -> ModelConfig {
        self.model_config.clone()
    }

    /// Provide the configured provider.
    pub fn provider(&self) -> Arc<dyn Provider> {
        self.provider.clone()
    }

    /// Produce the contained session.
    pub fn session(&self) -> Arc<Mutex<Session>> {
        Arc::clone(&self.session)
    }
}

/// Satisfy constraints for [oi_kit_agent::machine::StateMachine].
impl MachineSession for Session {
    fn id (&self) -> &str {
        &self.id
    }
    fn conversation(&self) -> Option<&Conversation> {
        debug!("Accessing conversation");
        Some(&self.conversation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use oi_kit_context_management::{CompactionModel, compact};
    use oi_kit_provider_types::errors::ProviderError;
    use oi_kit_providers::conversation::message::MessageMetadata;
    use oi_kit_providers::conversation::token_usage::Usage;
    use std::fs;
    use uuid::Uuid;
    use crate::runtime::{Effect, apply_effect};
    use crate::token_estimator::CharacterTokenEstimator;
    use oi_kit_agent::compaction::CompactionOperation;
    use oi_kit_agent::operation::{Emitter, MachineEffect, Operation, OperationResult};
    use tokio_util::sync::CancellationToken;

    fn sample_metadata() -> SessionMetadata {
        SessionMetadata::new(
            PathBuf::from("/tmp/al-session"),
            "Test".to_string(),
            "Qwen3.6-35B-A3B-GGUF".to_string(),
            "unsloth".to_string(),
            "Qwen3.6-35B-A3B-GGUF".to_string(),
            "Qwen3.6-35B-A3B-UD-Q4_K_S.gguf".to_string(),
            PathBuf::from("/tmp/models/Qwen3.6-35B-A3B-UD-Q4_K_S.gguf"),
            Some(2048),
            Some("You are Al, my personal AI assistant.".to_string()),
        )
        .expect("sample metadata should describe a usable session")
    }

    /// Build a session backed by a real log, along with the directory holding
    /// it and the path of the log itself.
    ///
    /// The path is reconstructed rather than read from the store because the
    /// store keeps it private, and the identifier it exposes is the stem the
    /// store names the file for.
    fn session_with_log(
        messages: Vec<Message>,
    ) -> (Session, std::path::PathBuf, std::path::PathBuf) {
        let directory = std::env::temp_dir().join(format!("al-session-{}", Uuid::new_v4()));
        let store =
            SessionStore::create(&directory, sample_metadata()).expect("store should be created");
        let id = store.id().to_string();
        let path = directory.join(format!("{id}.jsonl"));
        let session = Session {
            conversation: Conversation::new_unvalidated(messages),
            cwd: PathBuf::from("/tmp"),
            id,
            store: Arc::new(Mutex::new(Box::new(store) as Box<dyn SessionLog + Send>)),
        };
        (session, directory, path)
    }

    #[test]
    fn applying_a_compaction_result_replaces_the_conversation_and_logs_the_summary() {
        let (mut session, directory, path) = session_with_log(vec![
            Message::user().with_text("first"),
            Message::user().with_text("second"),
        ]);

        let summary = Message::user()
            .with_text("a summary of the prior history")
            .with_metadata(MessageMetadata::agent_only().with_compaction_summary());
        session.apply_compaction(summary);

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
