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
use crate::session_store::SessionMetadata;
use log::{debug, trace};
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
    path::PathBuf,
    sync::{Arc, Mutex},
};
use uuid::Uuid;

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
}
impl Session {
    /// Apply the provided `message` to the session.
    pub fn append_message(&mut self, message: Message) {
        debug!("Appending to session {:?}", message);
        self.conversation.push(message.with_generated_id_if_missing());
        debug!("Conversation length {}", self.conversation.len());
        trace!("Conversation:\n {:?}", &self.conversation);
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
    /// Record what was known about the session at the point it was created.
    metadata: SessionMetadata,
    /// Record ongoing session information.
    session: Arc<Mutex<Session>>,
}

impl ExecutionEnvironment {
    /// Initialize a session for the current environment,
    /// using the provided `provider` and `model_config` for inference.
    pub fn start_session<P: Provider + 'static>(
        provider: P,
        model_config: ModelConfig,
        cwd: PathBuf,
        metadata: SessionMetadata,
    ) -> Self {
        let id = Uuid::new_v4().to_string();
        ExecutionEnvironment {
            model_config,
            provider: Arc::new(provider),
            metadata,
            session: Arc::new(Mutex::new(Session {
                conversation: Conversation::empty(),
                cwd,
                id,
            })),
        }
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