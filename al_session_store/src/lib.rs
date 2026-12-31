//! Provide append-only session storage.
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
//! This crate is a leaf: it depends on the provider types and serde, but on
//! nothing else. It is a crate rather than a module of `al` so that readers of
//! the log - the assistant itself, and any analysis tool - can depend on the
//! record format without depending on the assistant.
use anyhow::{Context, Result, bail};
use oi_kit_providers::conversation::{Conversation, message::{Message, MessageUsage}};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// Record the version of the record format written by this module.
///
/// A reader could reject a log carrying a version it does not understand
/// rather than attempting to interpret it. Replay does not currently do
/// so.
pub const FORMAT_VERSION: u32 = 1;

/// Capture what was known about a session at the point it was created.
///
/// This is deliberately limited to what the program already holds - the
/// provider and model in use, plus the configuration that shaped the run -
/// rather than being an open-ended expansion.
///
/// The fields are private and every value is produced either by
/// [SessionMetadata::new] or by deserialization, both of which enforce the
/// same invariants, so an instance that could not describe a usable session
/// cannot be created in the first place rather than being rejected afterwards.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionMetadata {
    /// Record the working directory the session ran from.
    cwd: PathBuf,
    /// Record the name of the provider used for inference.
    provider: String,
    /// Record the model requested for inference.
    model: String,
    /// Record the owner of the repository the model was resolved from.
    model_owner: String,
    /// Record the repository the model was resolved from.
    model_repo: String,
    /// Record the model file within that repository.
    model_file: String,
    /// Record the local path to the model file.
    model_path: PathBuf,
    /// Record the context size allocated for the run.
    ///
    /// This is carried here rather than read from `ModelConfig` because that
    /// type marks its own context limit as skipped during serialization.
    context_size: Option<u32>,
    /// Record the system prompt applied to the session.
    system_prompt: Option<String>,
}

/// Represent the on-the-wire shape of [SessionMetadata].
///
/// Deserialization is routed through this type and on into
/// [SessionMetadata::new], so a log carrying metadata that could not describe
/// a usable session is rejected at the boundary instead of yielding an invalid
/// value.
#[derive(Deserialize)]
struct SessionMetadataRepr {
    cwd: PathBuf,
    provider: String,
    model: String,
    model_owner: String,
    model_repo: String,
    model_file: String,
    model_path: PathBuf,
    context_size: Option<u32>,
    system_prompt: Option<String>,
}

impl SessionMetadata {
    /// Build metadata, rejecting anything that could not describe a usable session.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cwd: PathBuf,
        provider: String,
        model: String,
        model_owner: String,
        model_repo: String,
        model_file: String,
        model_path: PathBuf,
        context_size: Option<u32>,
        system_prompt: Option<String>,
    ) -> Result<Self> {
        if !cwd.is_absolute() {
            bail!("session working directory must be absolute");
        }
        if provider.trim().is_empty() || model.trim().is_empty() {
            bail!("session provider and model must not be empty");
        }
        Ok(Self {
            cwd,
            provider,
            model,
            model_owner,
            model_repo,
            model_file,
            model_path,
            context_size,
            system_prompt,
        })
    }
}

impl TryFrom<SessionMetadataRepr> for SessionMetadata {
    type Error = anyhow::Error;

    fn try_from(repr: SessionMetadataRepr) -> Result<Self> {
        Self::new(
            repr.cwd,
            repr.provider,
            repr.model,
            repr.model_owner,
            repr.model_repo,
            repr.model_file,
            repr.model_path,
            repr.context_size,
            repr.system_prompt,
        )
    }
}

impl<'de> Deserialize<'de> for SessionMetadata {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let repr = SessionMetadataRepr::deserialize(deserializer)?;
        match Self::try_from(repr) {
            Ok(metadata) => Ok(metadata),
            Err(error) => Err(serde::de::Error::custom(error)),
        }
    }
}

/// Represent a single line of a session log.
///
/// Metadata changes and message deltas are events, never edits to earlier
/// lines, so a log can be appended to without ever being rewritten.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Record {
    /// Record the first entry of a session, carrying the format version and identity.
    Created {
        version: u32,
        id: String,
        created_at: u64,
        metadata: SessionMetadata,
    },
    /// Replace the metadata currently in effect.
    Metadata { metadata: SessionMetadata },
    /// Add a message to the conversation.
    Message { message: Message },
    /// Report the usage recorded for a message.
    Usage { usage: MessageUsage },
}

/// Hold the in-memory view reconstructed from a session log.
///
/// The log is authoritative; this is a replayed projection of it.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredSession {
    /// Record the session identifier.
    pub id: String,
    /// Record when the session was created, in unix seconds.
    pub created_at: u64,
    /// Record the metadata currently in effect.
    pub metadata: SessionMetadata,
    /// Hold the conversation reconstructed from the message records.
    pub conversation: Conversation,
    /// Record the usage reported across the session.
    pub usage: Vec<MessageUsage>,
}

impl StoredSession {
    /// Apply a record other than the creation record.
    fn apply(&mut self, record: Record) {
        match record {
            Record::Metadata { metadata } => self.metadata = metadata,
            Record::Message { message } => self.conversation.push(message),
            Record::Usage { usage } => self.usage.push(usage),
            Record::Created { .. } => unreachable!("creation is only valid as the first record"),
        }
    }
}

/// Replay a session log into memory.
fn replay(file: &File) -> Result<StoredSession> {
    let mut reader = BufReader::new(file);
    let mut session: Option<StoredSession> = None;
    let mut bytes = Vec::new();
    let mut line = 0;
    loop {
        bytes.clear();
        if reader.read_until(b'\n', &mut bytes)? == 0 {
            break;
        }
        line += 1;
        let record: Record = serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid session record at line {line}"))?;
        match session.as_mut() {
            Some(session) => {
                if let Record::Created { .. } = record {
                    bail!("session creation must be the first record, found at line {line}");
                }
                session.apply(record);
            }
            None => {
                let Record::Created {
                    id, created_at, metadata, ..
                } = record
                else {
                    bail!("first session record must be creation metadata");
                };
                session = Some(StoredSession {
                    id,
                    created_at,
                    metadata,
                    conversation: Conversation::empty(),
                    usage: Vec::new(),
                });
            }
        }
    }
    session.context("empty session log")
}

/// Provide append-only log storage for a session.
///
/// The log is authoritative; any in-memory view is a replayed projection of it.
pub struct SessionStore {
    /// Hold the open log for the lifetime of the store.
    file: File,
    /// Record the path to the session log.
    pub path: PathBuf,
    /// Hold the in-memory view of the session.
    session: StoredSession,
}

impl SessionStore {
    /// Create a new session log within `directory` and write the creation record.
    ///
    /// The file is named for the session identifier and opened exclusively,
    /// so an existing log is never silently overwritten.
    pub fn create(directory: &Path, metadata: SessionMetadata) -> Result<Self> {
        fs::create_dir_all(directory)
            .with_context(|| format!("create session directory {}", directory.display()))?;
        let id = Uuid::new_v4().to_string();
        let path = directory.join(format!("{id}.jsonl"));
        let mut options = OpenOptions::new();
        options.read(true).append(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options
            .open(&path)
            .with_context(|| format!("create session {}", path.display()))?;
        let created_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .context("session clock precedes the unix epoch")?
            .as_secs();
        let mut store = Self {
            file,
            path: path.clone(),
            session: StoredSession {
                id: id.clone(),
                created_at,
                metadata: metadata.clone(),
                conversation: Conversation::empty(),
                usage: Vec::new(),
            },
        };
        store.write_records(&[Record::Created {
            version: FORMAT_VERSION,
            id,
            created_at,
            metadata,
        }])?;
        Ok(store)
    }

    /// Open an existing session log and replay it into memory.
    ///
    /// The log is never created or truncated here, so a bad path is an error.
    pub fn open(path: &Path) -> Result<Self> {
        if path.extension().is_none_or(|extension| extension != "jsonl") {
            bail!("session file must have a .jsonl extension");
        }
        let file = OpenOptions::new()
            .read(true)
            .append(true)
            .open(path)
            .with_context(|| format!("open session {}", path.display()))?;
        let session = replay(&file).with_context(|| format!("read session {}", path.display()))?;
        Ok(Self {
            file,
            path: path.to_path_buf(),
            session,
        })
    }

    /// Append one JSON line per record and flush.
    pub fn write_records(&mut self, records: &[Record]) -> Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        // Encode before touching the file so a failure cannot leave a partial line.
        let mut bytes = Vec::new();
        for record in records {
            serde_json::to_writer(&mut bytes, record)
                .with_context(|| format!("encode session record for {}", self.path.display()))?;
            bytes.push(b'\n');
        }
        self.file
            .write_all(&bytes)
            .and_then(|()| self.file.flush())
            .with_context(|| format!("append session {}", self.path.display()))?;
        Ok(())
    }
}

/// Provide the destination for a session's records.
///
/// A session log is only written where a storage directory is configured.
/// Where none is configured, [NoopStore] stands in so that session logging
/// is inactive rather than absent, keeping the question of whether logging
/// is active out of every append.
pub trait SessionLog {
    /// Record the identifier for the session being recorded.
    ///
    /// The session takes its identifier from its store, so that the
    /// identifier and the log cannot drift apart.
    fn id(&self) -> &str;
    /// Append `records` to the session.
    fn write_records(&mut self, records: &[Record]) -> Result<()>;
}

impl SessionLog for SessionStore {
    fn id(&self) -> &str {
        &self.session.id
    }
    fn write_records(&mut self, records: &[Record]) -> Result<()> {
        self.write_records(records)
    }
}

/// Provide a store that discards every record.
///
/// This stands in for [SessionStore] where no storage directory is
/// configured, so that a session without logging is still a session.
pub struct NoopStore {
    /// Record the identifier for the session being recorded.
    id: String,
}

impl NoopStore {
    /// Create a store that discards records, named for a fresh identifier.
    pub fn new() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
        }
    }
}

impl SessionLog for NoopStore {
    fn id(&self) -> &str {
        &self.id
    }
    fn write_records(&mut self, _records: &[Record]) -> Result<()> {
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use oi_kit_providers::conversation::message::MessageContentBlock;
    use rmcp::model::Role;

    fn metadata_with(cwd: PathBuf, provider: &str, model: &str) -> Result<SessionMetadata> {
        SessionMetadata::new(
            cwd,
            provider.to_string(),
            model.to_string(),
            "unsloth".to_string(),
            "Qwen3.6-35B-A3B-GGUF".to_string(),
            "Qwen3.6-35B-A3B-UD-Q4_K_S.gguf".to_string(),
            PathBuf::from("/tmp/models/Qwen3.6-35B-A3B-UD-Q4_K_S.gguf"),
            Some(2048),
            Some("You are Al, my personal AI assistant.".to_string()),
        )
    }

    fn sample_metadata() -> SessionMetadata {
        metadata_with(
            PathBuf::from("/tmp/al-session"),
            "Test",
            "Qwen3.6-35B-A3B-GGUF",
        )
        .expect("sample metadata should describe a usable session")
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
    fn construction_accepts_complete_metadata() {
        assert!(
            metadata_with(
                PathBuf::from("/tmp/al-session"),
                "Test",
                "Qwen3.6-35B-A3B-GGUF"
            )
            .is_ok()
        );
    }

    #[test]
    fn construction_rejects_relative_cwd() {
        assert!(
            metadata_with(PathBuf::from("relative/path"), "Test", "Qwen3.6-35B-A3B-GGUF").is_err()
        );
    }

    #[test]
    fn construction_rejects_empty_provider_or_model() {
        assert!(
            metadata_with(PathBuf::from("/tmp/al-session"), "   ", "Qwen3.6-35B-A3B-GGUF").is_err()
        );
        assert!(metadata_with(PathBuf::from("/tmp/al-session"), "Test", "").is_err());
        assert!(
            metadata_with(PathBuf::from("/tmp/al-session"), "Test", "   ").is_err(),
            "whitespace is not a model name either"
        );
    }

    /// Deserialization is the other way a value comes into existence, so it has
    /// to enforce the same invariants as construction.
    #[test]
    fn deserialization_rejects_metadata_that_could_not_describe_a_session() {
        let encoded = serde_json::json!({
            "type": "metadata",
            "metadata": {
                "cwd": "relative/path",
                "provider": "Test",
                "model": "Qwen3.6-35B-A3B-GGUF",
                "model_owner": "unsloth",
                "model_repo": "Qwen3.6-35B-A3B-GGUF",
                "model_file": "Qwen3.6-35B-A3B-UD-Q4_K_S.gguf",
                "model_path": "/tmp/models/Qwen3.6-35B-A3B-UD-Q4_K_S.gguf",
                "context_size": 2048,
                "system_prompt": null,
            },
        });
        assert!(serde_json::from_value::<Record>(encoded).is_err());
    }

    /// A log missing a field the metadata cannot do without has to be rejected
    /// rather than replayed as a partial session.
    #[test]
    fn deserialization_rejects_metadata_with_a_missing_required_field() {
        let mut encoded = serde_json::json!({
            "type": "metadata",
            "metadata": {
                "cwd": "/tmp/al-session",
                "provider": "Test",
                "model": "Qwen3.6-35B-A3B-GGUF",
                "model_owner": "unsloth",
                "model_repo": "Qwen3.6-35B-A3B-GGUF",
                "model_file": "Qwen3.6-35B-A3B-UD-Q4_K_S.gguf",
                "model_path": "/tmp/models/Qwen3.6-35B-A3B-UD-Q4_K_S.gguf",
                "context_size": 2048,
                "system_prompt": null,
            },
        });
        encoded["metadata"]
            .as_object_mut()
            .expect("metadata should be an object")
            .remove("provider");
        assert!(serde_json::from_value::<Record>(encoded).is_err());
    }

    /// Optional metadata defaults to absent, so a log that omits one still
    /// replays rather than failing to open.
    #[test]
    fn deserialization_treats_a_missing_optional_field_as_absent() {
        let mut encoded = serde_json::json!({
            "type": "metadata",
            "metadata": {
                "cwd": "/tmp/al-session",
                "provider": "Test",
                "model": "Qwen3.6-35B-A3B-GGUF",
                "model_owner": "unsloth",
                "model_repo": "Qwen3.6-35B-A3B-GGUF",
                "model_file": "Qwen3.6-35B-A3B-UD-Q4_K_S.gguf",
                "model_path": "/tmp/models/Qwen3.6-35B-A3B-UD-Q4_K_S.gguf",
                "context_size": 2048,
                "system_prompt": null,
            },
        });
        encoded["metadata"]
            .as_object_mut()
            .expect("metadata should be an object")
            .remove("context_size");
        let Record::Metadata { metadata } =
            serde_json::from_value::<Record>(encoded).expect("metadata should deserialize")
        else {
            panic!("expected a metadata record");
        };
        assert_eq!(metadata.context_size, None);
    }

    /// The tag is what selects a variant, so an unrecognised one cannot be
    /// interpreted and has to be rejected rather than skipped.
    #[test]
    fn deserialization_rejects_an_unknown_record_type() {
        let encoded = serde_json::json!({ "type": "not_a_record" });
        assert!(serde_json::from_value::<Record>(encoded).is_err());
    }

    #[test]
    fn create_writes_the_creation_record_first() {
        let directory = std::env::temp_dir().join(format!("al-session-{}", Uuid::new_v4()));
        let store =
            SessionStore::create(&directory, sample_metadata()).expect("store should be created");
        let contents = fs::read_to_string(&store.path).expect("session log should be readable");
        let lines: Vec<&str> = contents.lines().collect();
        assert_eq!(
            lines.len(),
            1,
            "a new session should hold exactly one record"
        );
        let Record::Created {
            version,
            id,
            metadata,
            ..
        } = serde_json::from_str(lines[0]).expect("first line should be a record")
        else {
            panic!("first line should be creation metadata");
        };
        assert_eq!(version, FORMAT_VERSION);
        assert_eq!(
            id,
            store
                .path
                .file_stem()
                .expect("session file should have a stem")
                .to_string_lossy()
        );
        assert_eq!(metadata, sample_metadata());
        fs::remove_dir_all(&directory).ok();
    }

    fn fixture_directory(name: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!("al-session-{name}-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).expect("fixture directory should be created");
        directory
    }

    /// `create_dir_all` runs on every create, so an existing directory is the
    /// common case rather than the exceptional one.
    #[test]
    fn create_reuses_an_existing_directory() {
        let directory = fixture_directory("existing");
        let store =
            SessionStore::create(&directory, sample_metadata()).expect("store should be created");
        assert_eq!(
            store.path.parent(),
            Some(directory.as_path()),
            "the log should be written into the directory that was asked for"
        );
        fs::remove_dir_all(&directory).ok();
    }

    /// A session log can carry prompts, configuration and tool output, so the
    /// restrictive mode is the point of setting one.
    #[cfg(unix)]
    #[test]
    fn create_writes_a_log_that_only_its_owner_can_read() {
        use std::os::unix::fs::MetadataExt;

        let directory = fixture_directory("permissions");
        let store =
            SessionStore::create(&directory, sample_metadata()).expect("store should be created");
        let mode = fs::metadata(&store.path)
            .expect("session log should have metadata")
            .mode();
        assert_eq!(
            mode & 0o077,
            0,
            "a session log must not be readable or writable by group or others"
        );
        fs::remove_dir_all(&directory).ok();
    }

    /// An empty batch is a no-op rather than a write of nothing, so it must not
    /// add a line to the log.
    #[test]
    fn write_records_accepts_an_empty_batch_without_touching_the_log() {
        let directory = fixture_directory("empty-batch");
        let mut store =
            SessionStore::create(&directory, sample_metadata()).expect("store should be created");
        store
            .write_records(&[])
            .expect("an empty batch should be accepted");
        let contents = fs::read_to_string(&store.path).expect("session log should be readable");
        assert_eq!(
            contents.lines().count(),
            1,
            "an empty batch should not add a line"
        );
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn open_replays_a_fixture_log() {
        let directory = fixture_directory("replay");
        let path = directory.join("fixture.jsonl");
        let first = Message::new(
            Role::User,
            1_700_000_000,
            vec![MessageContentBlock::text("hello")],
        );
        let second = Message::new(
            Role::Assistant,
            1_700_000_001,
            vec![MessageContentBlock::text("hi there")],
        );
        let log = [
            Record::Created {
                version: FORMAT_VERSION,
                id: "fixture".to_string(),
                created_at: 1_700_000_000,
                metadata: sample_metadata(),
            },
            Record::Message {
                message: first.clone(),
            },
            Record::Metadata {
                metadata: sample_metadata(),
            },
            Record::Message {
                message: second.clone(),
            },
            Record::Usage {
                usage: MessageUsage {
                    elapsed_ms: Some(7),
                    ..MessageUsage::default()
                },
            },
        ]
        .iter()
        .map(|record| serde_json::to_string(record).expect("record should serialize"))
        .collect::<Vec<String>>()
        .join("\n");
        fs::write(&path, format!("{log}\n")).expect("fixture log should be written");

        let store = SessionStore::open(&path).expect("fixture log should open");
        assert_eq!(store.session.id, "fixture");
        assert_eq!(store.session.metadata, sample_metadata());
        assert_eq!(store.session.conversation.messages().len(), 2);
        assert_eq!(store.session.conversation.messages()[0], first);
        assert_eq!(store.session.conversation.messages()[1], second);
        assert_eq!(store.session.usage.len(), 1);
        assert_eq!(store.session.usage[0].elapsed_ms, Some(7));

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn open_rejects_paths_that_are_not_jsonl() {
        let directory = fixture_directory("extension");
        let path = directory.join("fixture.txt");
        fs::write(&path, "").expect("fixture file should be written");
        assert!(SessionStore::open(&path).is_err());
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn open_rejects_a_repeated_creation_record() {
        let directory = fixture_directory("repeat");
        let path = directory.join("fixture.jsonl");
        let created = serde_json::to_string(&Record::Created {
            version: FORMAT_VERSION,
            id: "fixture".to_string(),
            created_at: 1_700_000_000,
            metadata: sample_metadata(),
        })
        .expect("created record should serialize");
        fs::write(&path, format!("{created}\n{created}\n")).expect("fixture log should be written");
        assert!(SessionStore::open(&path).is_err());
        fs::remove_dir_all(&directory).ok();
    }

    /// An empty log holds no creation record, so there is nothing to replay.
    #[test]
    fn open_rejects_an_empty_log() {
        let directory = fixture_directory("empty");
        let path = directory.join("fixture.jsonl");
        fs::write(&path, "").expect("fixture file should be written");
        assert!(SessionStore::open(&path).is_err());
        fs::remove_dir_all(&directory).ok();
    }

    /// The creation record carries the session identity, so a log that opens
    /// with anything else cannot be interpreted.
    #[test]
    fn open_rejects_a_log_whose_first_record_is_not_creation() {
        let directory = fixture_directory("first");
        let path = directory.join("fixture.jsonl");
        let message = serde_json::to_string(&Record::Message {
            message: Message::new(
                Role::User,
                1_700_000_000,
                vec![MessageContentBlock::text("hello")],
            ),
        })
        .expect("message record should serialize");
        fs::write(&path, format!("{message}\n")).expect("fixture log should be written");
        assert!(SessionStore::open(&path).is_err());
        fs::remove_dir_all(&directory).ok();
    }

    /// A truncated or hand-edited log yields a line that is not a record, and
    /// the line number is what makes that diagnosable.
    #[test]
    fn open_rejects_a_malformed_record_line() {
        let directory = fixture_directory("malformed");
        let path = directory.join("fixture.jsonl");
        let created = serde_json::to_string(&Record::Created {
            version: FORMAT_VERSION,
            id: "fixture".to_string(),
            created_at: 1_700_000_000,
            metadata: sample_metadata(),
        })
        .expect("created record should serialize");
        fs::write(&path, format!("{created}\nnot a record\n"))
            .expect("fixture log should be written");
        assert!(SessionStore::open(&path).is_err());
        fs::remove_dir_all(&directory).ok();
    }

    /// The extension check has two branches: a wrong extension and no extension
    /// at all.
    #[test]
    fn open_rejects_a_path_without_an_extension() {
        let directory = fixture_directory("no-extension");
        let path = directory.join("fixture");
        fs::write(&path, "").expect("fixture file should be written");
        assert!(SessionStore::open(&path).is_err());
        fs::remove_dir_all(&directory).ok();
    }

    /// Opening never creates the log, so an absent path is an error rather than
    /// an empty session.
    #[test]
    fn open_rejects_a_missing_session_file() {
        let directory = fixture_directory("missing");
        let path = directory.join("absent.jsonl");
        assert!(SessionStore::open(&path).is_err());
        fs::remove_dir_all(&directory).ok();
    }

    /// Metadata is validated on the way in, so a log carrying metadata that
    /// could not describe a usable session is rejected when it is read back.
    #[test]
    fn open_rejects_a_log_carrying_metadata_that_could_not_describe_a_session() {
        let directory = fixture_directory("bad-metadata");
        let path = directory.join("fixture.jsonl");
        let created = serde_json::json!({
            "type": "created",
            "version": FORMAT_VERSION,
            "id": "fixture",
            "created_at": 1_700_000_000,
            "metadata": {
                "cwd": "relative/path",
                "provider": "Test",
                "model": "Qwen3.6-35B-A3B-GGUF",
                "model_owner": "unsloth",
                "model_repo": "Qwen3.6-35B-A3B-GGUF",
                "model_file": "Qwen3.6-35B-A3B-UD-Q4_K_S.gguf",
                "model_path": "/tmp/models/Qwen3.6-35B-A3B-UD-Q4_K_S.gguf",
                "context_size": 2048,
                "system_prompt": null,
            },
        });
        fs::write(&path, format!("{created}\n")).expect("fixture log should be written");
        assert!(SessionStore::open(&path).is_err());
        fs::remove_dir_all(&directory).ok();
    }

    /// Drive the full write-then-replay path against the bar this ticket sets
    /// for the stored artifact.
    ///
    /// This is deliberately narrow rather than end to end: it exercises the
    /// store directly instead of running `al` against a live model, per the
    /// ticket comment directing that validation not depend on a running agent.
    #[test]
    fn a_written_log_carries_what_an_efficiency_analysis_needs() {
        use oi_kit_providers::conversation::message::MessageMetadata;
        use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};

        let directory = fixture_directory("lifecycle");
        let mut store =
            SessionStore::create(&directory, sample_metadata()).expect("store should be created");
        let path = store.path.clone();

        let prompt = Message::user().with_text("list the files");
        let reply = Message::assistant()
            .with_content(MessageContentBlock::tool_request(
                "call-1",
                Ok(CallToolRequestParams::new("shell").with_arguments(
                    serde_json::json!({ "command": "ls" })
                        .as_object()
                        .expect("tool arguments should be an object")
                        .clone(),
                )),
            ))
            .with_content(MessageContentBlock::tool_response(
                "call-1",
                Ok(CallToolResult::success(vec![ContentBlock::text(
                    "Cargo.toml",
                )])),
            ))
            .with_metadata(MessageMetadata {
                usage: Some(Box::new(MessageUsage {
                    elapsed_ms: Some(1234),
                    time_to_first_token_ms: Some(56),
                    ..MessageUsage::default()
                })),
                ..MessageMetadata::default()
            });

        store
            .write_records(&[
                Record::Message {
                    message: prompt.clone(),
                },
                Record::Message {
                    message: reply.clone(),
                },
            ])
            .expect("records should be appended");
        drop(store);

        // Every line of the artifact is a record, which is what lets a later
        // session parse the file without any reader beyond serde.
        let contents = fs::read_to_string(&path).expect("session log should be readable");
        let lines: Vec<&str> = contents.lines().collect();
        assert_eq!(
            lines.len(),
            3,
            "the log should hold the creation record plus two messages"
        );
        for (index, line) in lines.iter().enumerate() {
            serde_json::from_str::<Record>(line)
                .unwrap_or_else(|e| panic!("line {} should parse as a record: {e}", index + 1));
        }

        // Replaying is how a subsequent session would read the artifact back.
        let reopened = SessionStore::open(&path).expect("session log should reopen");
        assert_eq!(
            reopened.session.id,
            path.file_stem()
                .expect("session file should have a stem")
                .to_string_lossy()
        );
        assert!(
            reopened.session.created_at > 0,
            "the session should be timestamped"
        );
        // Model and configuration arrive as a discrete event rather than being
        // smeared across the message records.
        assert_eq!(reopened.session.metadata, sample_metadata());
        assert_eq!(reopened.session.metadata.context_size, Some(2048));

        let messages = reopened.session.conversation.messages();
        assert_eq!(messages.len(), 2);
        assert!(messages[0].created > 0, "messages should be timestamped");
        let reply = &messages[1];
        assert!(
            reply
                .content
                .iter()
                .any(|block| block.as_tool_request().is_some()),
            "the tool request should survive the round trip"
        );
        assert!(
            reply
                .content
                .iter()
                .any(|block| block.as_tool_response().is_some()),
            "the tool response should survive the round trip"
        );
        let usage = reply
            .metadata
            .usage
            .as_ref()
            .expect("the reply should carry usage");
        assert_eq!(usage.elapsed_ms, Some(1234));
        assert_eq!(usage.time_to_first_token_ms, Some(56));

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn an_inactive_store_discards_records_and_still_names_the_session() {
        // Where no storage directory is configured the session is still a
        // session: it still needs an identifier, and appending must not fail.
        let mut store = NoopStore::new();
        assert!(
            !store.id().is_empty(),
            "the session identifier comes from the store, so it must exist even when logging is inactive"
        );
        assert!(
            store
                .write_records(&[Record::Metadata {
                    metadata: sample_metadata(),
                }])
                .is_ok(),
            "an inactive store should accept records rather than failing"
        );
    }
}
