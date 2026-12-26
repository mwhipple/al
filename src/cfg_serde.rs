//! Provide an alternative configuration parser using serde and YAML.
//!
//! This module provides a YAML-based configuration parser as an alternative
//! to the INI parser in [cfg]. It uses [serde] and [serde_yaml] to parse
//! configuration files into a structured [Config] object.
//!
//! # Example
//!
//! ```
//! use al::cfg_serde::Config;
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
//!   system_prompt: "You are not a helpful assistant."
//! "#;
//!
//! let config = Config::from_reader(Cursor::new(yaml)).unwrap();
//! assert_eq!(config.model_info().owner, "user");
//! assert_eq!(config.model_info().repo, "model-repo");
//! assert_eq!(config.model_info().file, "model.gguf");
//! assert_eq!(config.context_size().unwrap().get(), 4096);
//! assert_eq!(config.system_prompt().unwrap(), "You are not a helpful assistant.");
//! ```

use anyhow::{anyhow, Result};
use serde::Deserialize;
use std::fs::File;
use std::io::Read;
use std::num::NonZero;
use std::path::Path;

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

/// Provide access to the current configuration.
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
    /// use al::cfg_serde::Config;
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
        let raw: RawConfig = serde_yaml::from_reader(reader)
            .map_err(|e| anyhow!("Failed to parse YAML configuration: {}", e))?;
        Ok(Config { raw })
    }

    /// Load configuration from the file at `path`.
    pub fn from_path<T: AsRef<Path>>(path: T) -> Result<Config> {
        let mut file = File::open(path).map_err(|e| anyhow!("Failed to open configuration file: {}", e))?;
        let mut contents = String::new();
        file.read_to_string(&mut contents)
            .map_err(|e| anyhow!("Failed to read configuration file: {}", e))?;
        Self::from_reader(contents.as_bytes())
    }

    /// Identify the model to use for inference.
    ///
    /// To start, this will just return an [hf::HFModel].
    /// This should be swapped to an enum.
    pub fn model_info(&self) -> crate::hf::HFModel {
        crate::hf::HFModel {
            owner: self.raw.model.owner.clone(),
            repo: self.raw.model.repo.clone(),
            file: self.raw.model.file.clone(),
        }
    }

    /// Return the context size to allocate.
    pub fn context_size(&self) -> Option<NonZero<u32>> {
        self.raw.context.size
            .and_then(|size| NonZero::new(size as u32))
    }

    /// Return the system prompt.
    pub fn system_prompt(&self) -> Option<String> {
        self.raw.harness.system_prompt.clone()
    }
}
