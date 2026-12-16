//! Append-only session storage.
//!
//! The log is authoritative; memory is a replayed view. Each session is
//! persisted as a single `<id>.jsonl` file holding one JSON record per line,
//! which keeps the artifact directly parseable by subsequent analysis without
//! introducing a database or a bespoke binary format.
//!
//! Model and configuration information is emitted as discrete
//! [Record::Created] and [Record::Metadata] events rather than attached to
//! message records, since it does not change from message to message and
//! applies until the next such event is emitted.
//!
//! This module is locally a leaf: it depends on the provider types and serde,
//! but on nothing else in the crate.
use anyhow::{Result, bail};
use oi_kit_providers::conversation::message::{Message, MessageUsage};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The version of the record format written by this module.
///
/// Readers should reject logs carrying a version they do not understand
/// rather than attempting to interpret them.
pub const FORMAT_VERSION: u32 = 1;

/// Capture what was known about a session at the point it was created.
///
/// This is deliberately limited to what the program already holds - the
/// provider and model in use, plus the configuration that shaped the run -
/// rather than being an open-ended expansion.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionMetadata {
    /// The working directory the session ran from.
    pub cwd: PathBuf,
    /// The name of the provider used for inference.
    pub provider: String,
    /// The model requested for inference.
    pub model: String,
    /// The owner of the repository the model was resolved from.
    pub model_owner: String,
    /// The repository the model was resolved from.
    pub model_repo: String,
    /// The model file within that repository.
    pub model_file: String,
    /// The local path to the model file.
    pub model_path: PathBuf,
    /// The context size allocated for the run.
    ///
    /// This is carried here rather than read from `ModelConfig` because that
    /// type marks its own context limit as skipped during serialization.
    pub context_size: Option<u32>,
    /// The system prompt applied to the session.
    pub system_prompt: Option<String>,
}

impl SessionMetadata {
    /// Reject metadata that could not describe a usable session.
    pub fn validate(&self) -> Result<()> {
        if !self.cwd.is_absolute() {
            bail!("session working directory must be absolute");
        }
        if self.provider.trim().is_empty() || self.model.trim().is_empty() {
            bail!("session provider and model must not be empty");
        }
        Ok(())
    }
}

/// A single line of a session log.
///
/// Metadata changes and message deltas are events, never edits to earlier
/// lines, so a log can be appended to without ever being rewritten.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Record {
    /// The first record of a session, carrying the format version and identity.
    Created {
        version: u32,
        id: String,
        created_at: u64,
        metadata: SessionMetadata,
    },
    /// A replacement for the metadata currently in effect.
    Metadata { metadata: SessionMetadata },
    /// A message added to the conversation.
    Message { message: Message },
    /// Usage reported for a message.
    Usage { usage: MessageUsage },
}

#[cfg(test)]
mod tests {
    use super::*;
    use oi_kit_providers::conversation::message::MessageContentBlock;
    use rmcp::model::Role;

    fn sample_metadata() -> SessionMetadata {
        SessionMetadata {
            cwd: PathBuf::from("/tmp/al-session"),
            provider: "Test".to_string(),
            model: "Qwen3.6-35B-A3B-GGUF".to_string(),
            model_owner: "unsloth".to_string(),
            model_repo: "Qwen3.6-35B-A3B-GGUF".to_string(),
            model_file: "Qwen3.6-35B-A3B-UD-Q4_K_S.gguf".to_string(),
            model_path: PathBuf::from("/tmp/models/Qwen3.6-35B-A3B-UD-Q4_K_S.gguf"),
            context_size: Some(2048),
            system_prompt: Some("You are Al, my personal AI assistant.".to_string()),
        }
    }

    fn round_trip(record: &Record) -> Record {
        let mut encoded = Vec::new();
        serde_json::to_writer(&mut encoded, record).expect("record should serialize");
        serde_json::from_slice(&encoded).expect("record should deserialize")
    }

    #[test]
    fn created_record_round_trips() {
        let record = Record::Created {
            version: FORMAT_VERSION,
            id: "00000000-0000-0000-0000-000000000001".to_string(),
            created_at: 1_700_000_000,
            metadata: sample_metadata(),
        };
        assert_eq!(round_trip(&record), record);
    }

    #[test]
    fn metadata_record_round_trips() {
        let record = Record::Metadata {
            metadata: sample_metadata(),
        };
        assert_eq!(round_trip(&record), record);
    }

    #[test]
    fn message_record_round_trips() {
        let record = Record::Message {
            message: Message::new(
                Role::User,
                1_700_000_000,
                vec![MessageContentBlock::text("hello")],
            ),
        };
        assert_eq!(round_trip(&record), record);
    }

    #[test]
    fn usage_record_round_trips() {
        let record = Record::Usage {
            usage: MessageUsage {
                elapsed_ms: Some(1234),
                time_to_first_token_ms: Some(56),
                ..MessageUsage::default()
            },
        };
        assert_eq!(round_trip(&record), record);
    }

    #[test]
    fn records_are_tagged_by_type() {
        // A round trip alone would not catch a misnamed tag, and the tag is
        // what makes an individual log line self-describing.
        let encoded = serde_json::to_value(Record::Metadata {
            metadata: sample_metadata(),
        })
        .expect("record should serialize");
        assert_eq!(encoded["type"], "metadata");
    }

    #[test]
    fn validate_accepts_complete_metadata() {
        assert!(sample_metadata().validate().is_ok());
    }

    #[test]
    fn validate_rejects_relative_cwd() {
        let mut metadata = sample_metadata();
        metadata.cwd = PathBuf::from("relative/path");
        assert!(metadata.validate().is_err());
    }

    #[test]
    fn validate_rejects_empty_provider_or_model() {
        let mut metadata = sample_metadata();
        metadata.provider = "   ".to_string();
        assert!(metadata.validate().is_err());

        let mut metadata = sample_metadata();
        metadata.model = String::new();
        assert!(metadata.validate().is_err());
    }
}
