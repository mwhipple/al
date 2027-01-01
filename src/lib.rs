//! Library target for `al`.
//!
//! The modules here hold the behaviour of the assistant; `main.rs` is only the
//! wiring that launches it. The split exists so that behaviour can be reached
//! from integration tests: a binary-only crate exposes nothing to a `tests/`
//! harness, so nothing in it could be specified from outside the crate.
//!
//! Conceptual background, guides and diagrams are kept in the [al book](../book/index.html),
//! which is published alongside this reference.

pub mod al_inference_runner;
pub mod cfg;
pub mod cfg_serde;
pub mod chatml;
pub mod cli;
pub mod compaction;
pub mod delegating_provider;
pub mod forwarding_inference;
pub mod hf;
pub mod llama_cpp_generator;
pub mod llama_template;
pub mod loop_guard;
pub mod preconditions;
pub mod recoverability;
pub mod runtime;
pub mod session;
pub mod shell;
pub mod token_estimator;
