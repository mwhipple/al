//! Provide the Runtime and supporting pieces to execute on top of oi-kit.
//!
//! A Runtime provides the top container for interacting with the agent.

/// Pull in session support.
use crate::{
    al_inference_runner::InferenceRunner,
    forwarding_inference::ForwardingInference,
    loop_guard::DuplicateAssistantMessageOperation,
    recoverability::{Recoverability, UnrecoverableErrorOperation},
    session::{ExecutionEnvironment, Session},
    shell::Shell,
    token_estimator::CharacterTokenEstimator,
};
use anyhow::{Result, bail};
use async_trait::async_trait;
use log::{debug, info, trace};
use oi_kit_agent::{
    compaction::{CompactionEffect, CompactionOperation},
    events::AgentEvent,
    inference::{InferenceEffect, InferenceRequestPreparer, PreparedInferenceRequest},
    machine::{EffectHandler, SessionLoader, StateMachine, Step},
    operation::{ConversationEffect, Emitter, InferenceInput, MachineEffect},
    tool::ToolOperation,
    unhandled_tool_calls::UnhandledToolCallsOperation,
};
use oi_kit_context_management::{DEFAULT_COMPACTION_THRESHOLD, ProviderModel};
use oi_kit_providers::{
    base::Provider,
    conversation::{Conversation, message::Message, token_usage::ProviderUsage},
    model::ModelConfig,
};
use std::{num::NonZero, sync::Arc};
use tokio::{sync::mpsc::UnboundedReceiver, task::JoinHandle};
use tokio_util::sync::CancellationToken;

/// Provide some of the context within which a request will be evaluated.
///
/// This can presumably capture some background information and some
/// augmentation for user messages.
#[derive(Debug)]
struct RequestContext {
    /// Provide the system prompt to pass to the model.
    system_prompt: String,
}
/// Project the context into a form that will be consumed by the model.
///
/// In the current incarnation this is just focused on the system_prompt.
#[async_trait]
impl InferenceRequestPreparer<Session> for RequestContext {
    async fn prepare(
        &self,
        _: &Session,
        conversation: &Conversation,
        input: InferenceInput,
    ) -> Result<PreparedInferenceRequest> {
        info!("Preparing request");
        debug!("Convesation length {}", conversation.messages().len());
        trace!("Conversation {:?}", conversation);
        let system_prompt = self.system_prompt.clone();
        Ok(PreparedInferenceRequest {
            system_prompt,
            tools: input.tools,
            additional_messages: vec![], //conversation.messages().clone(),
        })
    }
}

/// Model the effects that will be emitted from the [StateMachine].
///
/// This is also used by the [InferenceRunner]
/// (and satsifies corresponding type constraints).
/// Thisre's some supporting documentation here:
/// <https://goose-docs.ai/docs/oi-kit/concepts/state-machine>
pub enum Effect {
    /// Represent a message within a conversation.
    Message(Message),
    /// Provide usage information.
    Usage(ProviderUsage),
    /// Carry a conversation mutation emitted by an operation.
    ///
    /// Compaction reports the compacted result, along with the visibility and
    /// note changes that go with it, as [ConversationEffect]s.
    Conversation(ConversationEffect),
}

/// [ConversationEffect] does not implement [std::fmt::Debug], so the mutations
/// it carries are named without their payload. The effect handler logs each one
/// as it is applied.
impl std::fmt::Debug for Effect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(message) => f.debug_tuple("Message").field(message).finish(),
            Self::Usage(usage) => f.debug_tuple("Usage").field(usage).finish(),
            Self::Conversation(_) => f.write_str("Conversation"),
        }
    }
}
/// Satisfy [InferenceEffect] dependency.
impl From<Message> for Effect {
    fn from(message: Message) -> Self {
        Self::Message(message)
    }
}
/// Satisfy the [CompactionEffect] dependency.
impl From<ConversationEffect> for Effect {
    fn from(effect: ConversationEffect) -> Self {
        Self::Conversation(effect)
    }
}
/// Satisfy the [CompactionEffect] dependency.
impl CompactionEffect for Effect {}
/// Support use with an [InferenceRunner].
impl InferenceEffect for Effect {
    fn record_usage(usage: ProviderUsage) -> Self {
        Self::Usage(usage)
    }
}
/// Support use with a [StateMachine].
///
/// This is unforuntate ex-post-facto validation -
/// rant available at www.mattwhipple.com
impl MachineEffect for Effect {
    fn ensure_message_ids(&mut self) {
        match self {
            Self::Message(message) => {
                *message = message.clone().with_generated_id_if_missing();
            }
            Self::Conversation(effect) => effect.ensure_message_ids(),
            Self::Usage(_) => {}
        }
    }
}

/// Provide handlers for agent outputs.
///
/// This is a synched sink.
///
/// This trait is defined upfront to avoid a cycle,
/// even though there's only initially one implementation.
///
/// This is currently distributed using generics,
/// and is therefore resolved at compilation (which seems reasonable).
pub trait Sinker: Sync + Send {
    /// Produce a handler for the provided `rx`.
    fn sink(&self, rx: UnboundedReceiver<AgentEvent>) -> JoinHandle<Result<(), std::io::Error>>;
}

/// Contain and coordinate some of the runtime state.
pub struct Runtime<S: Sinker> {
    /// Distribute any cancellation requests.
    cancel: CancellationToken,
    /// Provide access to the session across threads.
    exec: ExecutionEnvironment,
    /// Record the context that will be used for generation.
    request_context: Arc<RequestContext>,
    /// Store a strategy for producing an event sink.
    sinker: S,
    /// Drive compaction through the provider and model used for inference.
    ///
    /// This is constructed from the [ExecutionEnvironment] rather than from a
    /// provider or model configuration of its own, so compaction summarizes
    /// against the same model that answers the conversation.
    ///
    /// Compaction is gated against the allocated context window, so with no
    /// window configured there is nothing to compare against and no operation
    /// is added to the machine.
    compaction: Option<Arc<CompactionOperation>>,
    /// Stop the run when the policy classifies a trailing error as unrecoverable.
    ///
    /// The operation is shared rather than rebuilt per turn because the policy
    /// it is configured with is a boxed predicate, which cannot be cloned.
    unrecoverable: Arc<UnrecoverableErrorOperation>,
}
impl<S: Sinker> Runtime<S> {
    /// Produce a runtime with the provided fields.
    pub fn create(
        cancel: CancellationToken,
        exec: ExecutionEnvironment,
        sinker: S,
        system_prompt: String,
        context_size: Option<NonZero<u32>>,
        recoverability: Recoverability,
    ) -> Self {
        let request_context = Arc::new(RequestContext { system_prompt });
        let compaction_model = Arc::new(ProviderModel::new(exec.provider(), exec.model_config()));
        let compaction = context_size.map(|size| {
            Arc::new(CompactionOperation::new(
                compaction_model,
                Arc::new(CharacterTokenEstimator),
                size.get() as usize,
                DEFAULT_COMPACTION_THRESHOLD,
            ))
        });
        let unrecoverable = Arc::new(UnrecoverableErrorOperation::new(recoverability));
        Runtime {
            cancel,
            exec,
            sinker,
            request_context,
            compaction,
            unrecoverable,
        }
    }

    /// Produce a snapshot of the contained Session.
    fn session_snapshot(&self) -> Session {
        self.exec.session().lock().unwrap().clone()
    }

    /// Accept `prompt` text and process it as a user message.
    /// This launches the machinery and connects the output.
    pub async fn process_from_user(&mut self, prompt: &str) -> Result<Session> {
        debug!("Processing input");
        let msg = Message::user().with_text(prompt);
        self.exec.session().lock().unwrap().append_message(msg);

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let emitter = Emitter::new(tx, self.cancel.clone());
        let sink = self.sinker.sink(rx);
        let id = self.session_snapshot().id;
        let machine = agent(
            self.exec.provider(),
            self.exec.model_config(),
            self.cancel.clone(),
            self.request_context.clone(),
            self.compaction.clone(),
            self.unrecoverable.clone(),
        );
        let result = machine.run(self, &id, &emitter).await;
        drop(emitter);
        let _ = sink.await?;
        Ok(result?)
    }
}

/// Make Usable by the [StateMachine].
///
/// The session parameter provided is ummutable, and therefore
/// can inform initial guards but not subsequent operations.
#[async_trait]
impl<S: Sinker> EffectHandler<Session, Effect> for Runtime<S> {
    /// Record received messages.
    async fn apply_effects(
        &self,
        session: &Session,
        effects: &mut [Effect],
        _: &Emitter,
    ) -> Result<()> {
        info!("StateMachine: Effects Handling");
        if session.id != self.exec.session().lock().unwrap().id {
            bail!("effects belong to a different session");
        }

        let session = self.exec.session();
        for effect in effects {
            apply_effect(&mut session.lock().unwrap(), effect);
        }
        Ok(())
    }
}

/// Apply a single `effect` to `session`.
///
/// This is separated from [EffectHandler::apply_effects] so that the compaction
/// validation can drive the same routing the machine uses rather than a copy of
/// it. A copy would be free to drift from the handler it claims to stand in for,
/// which is the one thing a validation of this path must not do.
pub(crate) fn apply_effect(session: &mut Session, effect: &Effect) {
    match effect {
        Effect::Message(message) => {
            info!("Received message effect");
            session.append_message(message.clone());
        }
        Effect::Conversation(ConversationEffect::AppendMessage(message)) => {
            info!("Received append message effect");
            session.append_message(message.clone());
        }
        Effect::Conversation(ConversationEffect::ReplaceConversation(conversation)) => {
            info!("Received replace conversation effect");
            session.replace_conversation(conversation.clone());
        }
        Effect::Conversation(ConversationEffect::SetMessageVisibility {
            message_id,
            user_visible,
            agent_visible,
        }) => {
            info!("Received set message visibility effect");
            session.set_message_visibility(message_id, *user_visible, *agent_visible);
        }
        Effect::Conversation(ConversationEffect::SetMessageOperationNote {
            message_id,
            operation,
            key,
            value,
        }) => {
            info!("Received set message operation note effect");
            session.set_message_operation_note(message_id, operation, key, value.clone());
        }
        _ => {
            info!("Received effect: {:?}", effect);
        }
    }
}

/// Make Usable by the [StateMachine].
#[async_trait]
impl<S: Sinker> SessionLoader<Session> for Runtime<S> {
    async fn load(&self, id: &str) -> Result<Session> {
        info!("StateMachine: Session Loaded");
        let session = self.session_snapshot();
        match session.id == id {
            true => Ok(session),
            false => bail!("unknown session {id}"),
        }
    }
}

/// How many trailing messages the looping guard inspects for a repeated
/// assistant message.
///
/// This is a constructor parameter of the operation and deliberately has no
/// configuration-file, CLI, TOML or YAML surface, matching the precedent set by
/// [`crate::recoverability`].
const LOOP_GUARD_WINDOW: usize = 4;

/// The text the looping guard emits when it finds a repeated assistant message.
///
/// As with [`LOOP_GUARD_WINDOW`], this is supplied at the point of wiring and
/// has no configuration surface of its own.
const LOOP_GUARD_NUDGE: &str = "You have repeated yourself. Try a different approach.";

/// This is a core part of prepping the runtime,
/// but also should likely be extensible.
///
/// Knowledge of the specific tools should be extracted to main.
/// Each tool should likely provide its own handler or something.
fn agent(
    provider: Arc<dyn Provider>,
    model: ModelConfig,
    cancel: CancellationToken,
    request_context: Arc<RequestContext>,
    compaction: Option<Arc<CompactionOperation>>,
    unrecoverable: Arc<UnrecoverableErrorOperation>,
) -> StateMachine<'static, Session, Effect> {
    let inferrer = InferenceRunner::<Session, Effect>::new(provider, model)
        .with_request_preparer(request_context);
    let poker = ForwardingInference::create(inferrer, |c| {
        let result = !c
            .last()
            .is_some_and(|m| m.as_concat_text().contains("\nOVER AND OUT"));
        debug!("Apply inference? {}", result);
        result
    });
    let mut steps: Vec<Step<'static, Session, Effect>> = Vec::new();
    // Compaction has to run ahead of anything that reacts to an assistant reply,
    // so an in-band summary is harvested before tool execution sees it.
    if let Some(compaction) = compaction {
        steps.push(Step::Operation(compaction));
    }
    steps.push(Step::Operation(Arc::new(
        ToolOperation::<Session>::new().with_async_tool::<Shell>(),
    )));
    steps.push(Step::Operation(
        Arc::new(UnhandledToolCallsOperation::new()),
    ));
    // This has to run ahead of inference, which is what produces the trailing
    // error in the first place: once an unrecoverable error is trailing there
    // is nothing left to infer, and issuing another request would only loop.
    steps.push(Step::Operation(unrecoverable));
    // The guard reacts to an assistant reply, so it runs after the operations
    // that produce those replies and ahead of the next inference. That is what
    // gives the agent a chance to break out of a repetition before it is asked
    // to continue. It is composed last so that the nudge it emits cannot mask
    // a trailing unrecoverable error from the operation above, which depends
    // on that error being the trailing entry.
    steps.push(Step::Operation(Arc::new(DuplicateAssistantMessageOperation::new(
        LOOP_GUARD_WINDOW,
        LOOP_GUARD_NUDGE,
    ))));
    steps.push(Step::Inference(Arc::new(poker)));
    StateMachine::new(steps, cancel)
}
