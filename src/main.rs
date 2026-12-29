//! al is my personal AI assistant.
//!
//! My focus is primarily on building around local inference, where I'm
//! initially expecting to use [llama.cpp] and [oi-kit].
//! This was additionally started by stealing from [llama-cpp-rs] and [ngrc].
//!
//! I have some reservations about some of the constructs currently provided
//! in oi-kit...so I'll be using some and exploring alternatives to others.
//! The impetus for some of the concerns is that support for
//! llama.cpp in oi-kit is lagging, and there are a lot of pieces
//! that surround that support, so patching isn't particularly quick.
//! This extends to a few themes in the some of the current design decisions
//! which complicate the ability to decompose the project.
//!
//! The first is that model management and use seem to be bundled together -
//! while both seem valuable it seems like it would be beneficial to
//! have a distinct boundary between interacting with an ostensibly
//! running model and the various details of launching those models
//! (where the former could also benefit from more abstraction).
//!
//! The second is somewhat around the wider design and is driven
//! by half-baked ideas which could definitely turn out to be bad.
//! From earlier basic efforts and supported by the oi-kit
//! [StateMachine](https://goose-docs.ai/docs/oi-kit/concepts/state-machine)
//! model it seems like a particularly tidy way to approach
//! an agent harness is in terms of a fairly general
//! orchestration framework on top of model interactions.
//! An extension of this is that virtually all of the pieces such as
//! tools can be plugged into those general ports rather than expanding
//! the core conceptual footprint.
//!
//! These ideas are certainly subjective and too early on to trust.
//! oi-kit and goose provide far more functionality than what is here
//! or what is likely to be here unless this gains additional
//! stakeholders, since I'm personally more likely to just focus
//! on the small subset of behaviors that I need.
//!
//! This project will be built unapolagetically with [tokio],
//! but to mirror the theft sources, and also given that it
//! it seems to somewhat be a de facto standard in the Rust world.
//!
//! ## Usage Guidance
//!
//! This project makes use of
//! [env_logger](https://docs.rs/env_logger/latest/env_logger/index.html),
//! so more feedback will be produced by setting `RUST_LOG` to debug (or trace).
//!
//! [llama.cpp]: https://llama-cpp.com/
//! [llama-cpp-rs]: https://github.com/utilityai/llama-cpp-rs
//! [ngrc]: https://github.com/jamadeo/ngrc
//! [oi-kit]: https://goose-docs.ai/docs/oi-kit
//! [tokio]: https://tokio.rs/
use anyhow::{Context, Result};

use oi_kit_provider_types::conversation::message::MessageErrorKind;
use oi_kit_providers::{base::Provider, model::ModelConfig};
use std::env;
use tokio_util::sync::CancellationToken;

use al::{
    cfg, chatml, cli, delegating_provider, llama_cpp_generator, llama_template,
    loop_guard,
    preconditions, recoverability, runtime,
    session,
};

use al_session_store::SessionMetadata;

/// Launch al.
///
/// This should remain focused on the wiring of other components,
/// rather than containing any significant logic.
///
/// This primarily involves instantiating a [runtime] and
/// [UI](cli).

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::init();

    let cfg_path =
        env::var("AL_CONFIG_FILE").context("AL_CONFIG_FILE must be set in the environment")?;
    let cfg = cfg::Config::from_path(cfg_path)?;
    let model_info = cfg.model_info();
    let model_path = cfg.model_path().expect("model.path is required");
    let directory = cfg.session_directory();
    let cwd = env::current_dir()?;

    let cancel = CancellationToken::new();

    let model_config = ModelConfig::new(model_info.to_string());
    let generator = llama_cpp_generator::LlamaCppGenerator::initialize(
        model_path.clone(),
        cfg.context_size(),
        true,
        chatml::ChatMLMessagifier,
    )?;
    let stringifier = llama_template::LlamaCppStringifier::init(generator.model.clone())?;
    let provider = delegating_provider::DelegatingProvider::create("Test", generator, stringifier);
    let provider_name = provider.get_name().to_string();

    let metadata = SessionMetadata::new(
        cwd.clone(),
        provider_name,
        model_config.model_name.clone(),
        model_info.owner,
        model_info.repo,
        model_info.file,
        model_path,
        cfg.context_size().map(|size| size.get()),
        cfg.system_prompt(),
    )?;

    // The execution preconditions are computed here rather than discovered by
    // the session, so they cost no model turn and need no probing.
    let system_prompt = cfg
        .system_prompt()
        .unwrap_or_else(|| "You are a helpful assistant".to_string());
    let system_prompt = format!(
        "{system_prompt}\n\n{}",
        preconditions::render(&preconditions::collect_from_environment())
    );

    let runtime = runtime::Runtime::create(
        cancel.clone(),
        session::ExecutionEnvironment::start_session(
            provider,
            model_config,
            cwd,
            directory,
            metadata,
        )?,
        cli::Rendererer,
        system_prompt,
        cfg.context_size(),
        instance_recoverability(),
    );
    cli::cli_input(runtime, cancel.clone()).await?;
    Ok(())
}

/// The recoverability policy for this instance.
///
/// A context overflow ends the run while every other kind may continue. This
/// is instance configuration rather than a default on the handler itself, so
/// that [recoverability::Recoverability] stays indifferent to specific error
/// kinds and the full policy is present during construction.
///
/// It is supplied to the [runtime::Runtime] as well, because the same policy
/// configures the state-machine operation that stops the run. The runtime is
/// only aware of the predicate and of the error kind it is given, so the
/// classification of any particular kind stays here with the rest of the
/// wiring.
fn instance_recoverability() -> recoverability::Recoverability {
    Box::new(|kind| !matches!(kind, MessageErrorKind::ContextLengthExceeded))
}
