//! Provide an alternative configuration parser using serde and YAML.
//!
//! This crate provides a YAML-based configuration parser as an alternative
//! to INI-based configuration. It uses [serde] and [serde_yaml] to parse
//! configuration files into a structured [Config] object.
//!
//! Keep this crate free of dependencies on other modules in the system so
//! that its tests, including the doctests below, can run in isolation.
//!
//! # Example
//!
//! ```
//! use al_cfg_serde::Config;
//! use std::io::Cursor;
//!
//! let yaml = r#"
//! model:
//!   owner: "user"
//!   repo: "model-repo"
//!   file: "model.gguf"
//! context:
//!   size: 4096
//! harness:
//!   system_prompt: "You are a helpful assistant."
//! "#;
//!
//! let config = Config::from_reader(Cursor::new(yaml)).unwrap();
//! assert_eq!(config.model_info().owner, "user");
//! assert_eq!(config.model_info().repo, "model-repo");
//! assert_eq!(config.model_info().file, "model.gguf");
//! assert_eq!(config.context_size().unwrap().get(), 4096);
//! assert_eq!(config.system_prompt().unwrap(), "You are a helpful assistant.");
//! ```

use serde::Deserialize;
use std::error::Error as StdError;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::num::NonZero;
use std::path::Path;

/// Represent a failure encountered while loading a configuration.
#[derive(Debug)]
pub enum Error {
    /// Report that the YAML configuration could not be parsed.
    Parse(serde_yaml::Error),
    /// Report that the configuration file could not be opened.
    Open(std::io::Error),
    /// Report that the configuration file could not be read.
    Read(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Parse(e) => write!(f, "Failed to parse YAML configuration: {}", e),
            Error::Open(e) => write!(f, "Failed to open configuration file: {}", e),
            Error::Read(e) => write!(f, "Failed to read configuration file: {}", e),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Error::Parse(e) => Some(e),
            Error::Open(e) => Some(e),
            Error::Read(e) => Some(e),
        }
    }
}

/// Provide the result type used throughout this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Represent the model configuration.
#[derive(Debug, Deserialize)]
struct ModelConfig {
    owner: String,
    repo: String,
    file: String,
}

/// Represent the context configuration.
#[derive(Debug, Deserialize)]
struct ContextConfig {
    size: Option<u64>,
}

/// Represent the harness configuration.
#[derive(Debug, Deserialize)]
struct HarnessConfig {
    system_prompt: Option<String>,
}

/// Represent the main configuration structure.
#[derive(Debug, Deserialize)]
struct RawConfig {
    model: ModelConfig,
    context: ContextConfig,
    harness: HarnessConfig,
}

/// Identify the model to use for inference.
///
/// Define this type here rather than borrowing one from another module so
/// that this crate stays independent of the rest of the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    /// Store the owner of the model repository.
    pub owner: String,
    /// Store the name of the model repository.
    pub repo: String,
    /// Store the file name of the model within the repository.
    pub file: String,
}

/// Provide access to the current configuration.
#[derive(Debug)]
pub struct Config {
    /// Store the parsed configuration data.
    raw: RawConfig,
}

impl Config {
    /// Load configuration from a reader.
    ///
    /// This method takes any type that implements [Read] and parses it as YAML.
    ///
    /// # Examples
    ///
    /// ## Invalid Content
    ///
    /// ```
    /// use al_cfg_serde::Config;
    /// use std::io::Cursor;
    ///
    /// let yaml = r#"
    /// model:
    ///   owner: "user"
    ///   repo: "model-repo"
    ///   file: "model.gguf"
    /// context:
    ///   size: "not a number"
    /// harness:
    ///   system_prompt: "You are a helpful assistant."
    /// "#;
    ///
    /// let result = Config::from_reader(Cursor::new(yaml));
    /// assert!(result.is_err());
    /// ```
    pub fn from_reader<R: Read>(reader: R) -> Result<Config> {
        let raw: RawConfig = serde_yaml::from_reader(reader).map_err(Error::Parse)?;
        Ok(Config { raw })
    }

    /// Load configuration from the file at `path`.
    pub fn from_path<T: AsRef<Path>>(path: T) -> Result<Config> {
        let mut file = File::open(path).map_err(Error::Open)?;
        let mut contents = String::new();
        file.read_to_string(&mut contents).map_err(Error::Read)?;
        Self::from_reader(contents.as_bytes())
    }

    /// Identify the model to use for inference.
    ///
    /// Return a [ModelInfo] describing the configured model.
    /// TODO: Swap this to an enum once other model sources are supported.
    pub fn model_info(&self) -> ModelInfo {
        ModelInfo {
            owner: self.raw.model.owner.clone(),
            repo: self.raw.model.repo.clone(),
            file: self.raw.model.file.clone(),
        }
    }

    /// Return the context size to allocate.
    pub fn context_size(&self) -> Option<NonZero<u32>> {
        self.raw.context.size.and_then(|size| NonZero::new(size as u32))
    }

    /// Return the system prompt.
    pub fn system_prompt(&self) -> Option<String> {
        self.raw.harness.system_prompt.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Provide a YAML document that exercises every configuration section.
    fn sample() -> &'static str {
        r#"
model:
  owner: "user"
  repo: "model-repo"
  file: "model.gguf"
context:
  size: 4096
harness:
  system_prompt: "You are a helpful assistant."
"#
    }

    #[test]
    fn parse_model_section() {
        let config = Config::from_reader(Cursor::new(sample())).unwrap();
        let model = config.model_info();
        assert_eq!(model.owner, "user");
        assert_eq!(model.repo, "model-repo");
        assert_eq!(model.file, "model.gguf");
    }

    #[test]
    fn parse_context_and_harness_sections() {
        let config = Config::from_reader(Cursor::new(sample())).unwrap();
        assert_eq!(config.context_size().unwrap().get(), 4096);
        assert_eq!(config.system_prompt().unwrap(), "You are a helpful assistant.");
    }

    #[test]
    fn reject_non_numeric_context_size() {
        let yaml = r#"
model:
  owner: "user"
  repo: "model-repo"
  file: "model.gguf"
context:
  size: "not a number"
harness:
  system_prompt: "You are a helpful assistant."
"#;
        assert!(Config::from_reader(Cursor::new(yaml)).is_err());
    }

    #[test]
    fn report_missing_file() {
        let result = Config::from_path("definitely-not-a-real-config.yaml");
        assert!(matches!(result, Err(Error::Open(_))));
    }
}
