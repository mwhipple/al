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
use oi_kit_providers::{
    base::Provider,
    conversation::{
        Conversation,
        message::Message,
    },
    model::ModelConfig,
};
use std::{
    collections::HashSet,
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
    /// A whole replacement rather than a single message: the prior history is
    /// retained but hidden from the agent, and whatever the replacement holds
    /// is appended to it. Every message the replacement does not already hold
    /// is written to the log, so the new content is recorded without
    /// duplicating the history it stands in for.
    ///
    /// Persistence follows [Session::append_message]: a failure to persist is
    /// reported rather than propagated, since the conversation remains usable
    /// regardless of whether the log could be written.
    ///
    /// The log is append-only and carries no record that removes messages, so
    /// it retains the messages a replacement drops while the conversation does
    /// not. Replaying the log therefore yields the full history plus the
    /// replacement. That divergence is inert while resuming a session is out
    /// of scope, and is recorded here so it is not discovered late.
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

    /// Change the visibility of the message identified by `message_id`.
    ///
    /// Visibility is part of the conversation rather than a presentation
    /// concern, so it is held on the message itself. The log is append-only
    /// and carries no record that revises a message, so this is not persisted.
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
    /// Notes are read back off the conversation by whatever produced them, so
    /// dropping this would silently break that reader. As with visibility, the
    /// log carries no record that revises a message.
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

/// Build a session backed by a real log, for use by tests elsewhere in the
/// crate.
///
/// This is generic session construction and carries no knowledge of what a
/// caller intends to do with the session. The log path is reconstructed rather
/// than read from the store because the store keeps it private, and the
/// identifier the store exposes is the stem it names the file for.
#[cfg(test)]
pub(crate) fn session_with_log(
    messages: Vec<Message>,
) -> (Session, std::path::PathBuf, std::path::PathBuf) {
    let directory = std::env::temp_dir().join(format!("al-session-{}", uuid::Uuid::new_v4()));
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

/// Describe a usable session, for the tests that need a real log.
#[cfg(test)]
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
