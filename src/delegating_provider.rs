//! Implement a composed Provider which delegates to specialists.
//!
//! The oi-kit [Provider] trait is effectively expected to handle
//! all model management, spanning management and use.
//! It seems valuable to be able to only select relevant
//! functionality, and prospectively reuse some strategies.

use anyhow::Result;
use async_stream::try_stream;
use async_trait::async_trait;
use log::{debug, info, trace};
use oi_kit_providers::{
    base::{MessageStream, Provider},
    conversation::{
        message::Message,
    },
    errors::ProviderError,
    model::ModelConfig,
};
use rmcp::model::Tool;
use oi_kit_provider_types::conversation::token_usage::ProviderUsage;
use std::sync::Arc;
use tokio::sync::mpsc::Sender;

/// Dump out Messages as Strings for passing to a model.
///
/// This can provide some conventions such as OpenAI formatting.
/// see lib.rs in oi-kit local.
pub trait MessageStringifier: Send + Sync + Clone {
    fn stringify(&self, req: &GenerationRequest<Self>) -> Result<String> where Self: Sized;
}

/// Provide a base stringifier that produces text with minimal formatting.
#[derive(Clone)]
struct SimpleStringifier;
impl MessageStringifier for SimpleStringifier {
    fn stringify(&self, req: &GenerationRequest<SimpleStringifier>) -> Result<String> {
        let mut output = vec![format!("SYSTEM: {}\n{}\nEND OF SYSTEM PROMPT", req.system_prompt, tools_prompt(req.tools))];
        output.extend(req.messages.iter().map(Message::as_concat_text));
        Ok(output.join("\n"))
    }
}

/// Produce Messages from assistant responses.
pub trait ResponseMessagifier: Send + Sync {
    /// Produce zero or more messages from the `response_string`.
    fn messagify(&self, response_string: String) -> Result<Vec<Message>>;
}

/// Provide a messagifier which just returns the response as a message.
pub struct SimpleMessagifier;
impl ResponseMessagifier for SimpleMessagifier {
    fn messagify(&self, response_string: String) -> Result<Vec<Message>> {
        Ok(vec![Message::user().with_text(response_string)])
    }
}

/// Define an initial prompt for tool call formatting.
/// This should be pulled out as a parameter
const CHATML_CALLING: &str = r#"
Request tool calls using ChatML conventions with the command invocation represented as JSON.
    <tool_call>{"name":"some_tool","arguments":{"arg1":"arg_value"}}</tool_call>
"#;

/// Produce prompt text for the available tools.
pub fn tools_prompt(tools: &[Tool]) -> String {
    match tools.is_empty() {
        true => "".to_string(),
        false => format!("{}, You have access to the following tools: {}",
                         CHATML_CALLING,
                         tools.iter().map(tool_descriptor).collect::<Vec<String>>().join("\n")),
    }
}

/// Produce a description for a single tool based on its metadata.
fn tool_descriptor(tool: &Tool) -> String {
    match tool.description {
        Some(ref desc) => format!("{}: {}", tool.name, desc),
        None => format!("{}", tool.name),
    }
}

/// Model a request for inference.
/// This tentatively captures not only the data,
/// but some of the configuration details such as serialization.
pub struct GenerationRequest<'a, S: MessageStringifier> {
    /// Provide the context messages.
    pub messages: &'a [Message],
    /// Provide the strategy through which messages will be serialized to text.
    stringifier: &'a S,
    /// Provide the system prompt.
    pub system_prompt: String,
    /// Store tools to advertise for use.
    pub tools: &'a [Tool],
    /// Store the sender through which responses should be emitted.
    pub tx: &'a Sender<Result<(Option<Message>, Option<ProviderUsage>), ProviderError>>,
}
impl<'a, S: MessageStringifier> GenerationRequest<'a, S> {
    /// Produce the string representatino of this request.
    pub fn message_string(&self) -> Result<String> {
        self.stringifier.stringify(self)
    }
}

/// Define the Generator component.
///
/// This component should presume that it has been initialized,
/// and return an appropriate error if not.
///
/// Right now there is a single implementation, so this is strictly unnecessary.
/// The implementation itself will contain a lot of
/// specialized plumbing, so I'm expecting to split it
/// into a different modeule, and this serves to provide
/// desired directionality.
pub trait Generator: Send + Sync {
    fn generate<S: MessageStringifier>(&self, request: GenerationRequest<S>) -> Result<(), ProviderError>;
}

/// Define the DelegatingProvider struct.
///
/// This should evolve to provide general template style behavior,
/// where specifics are delegated to the struct members.
pub struct DelegatingProvider<G: Generator, S: MessageStringifier> {
    /// Name the provider for use in any analysis.
    pub name: String,
    /// Store the generator that will handle the inference requests.
    generator: Arc<G>,
    /// Store the stringifier to serialize messages.
    stringifier: S,
}
impl<G: Generator, S: MessageStringifier> DelegatingProvider<G, S> {
    /// Instantiate a provider with the provided `name` and `generator`.
    pub fn create(name: &str, generator: G, stringifier: S) -> Self {
        DelegatingProvider{name: name.to_string(), generator: Arc::new(generator), stringifier}
    }
}

#[async_trait]
impl<G: Generator + 'static, S: MessageStringifier + 'static> Provider for DelegatingProvider<G, S> {
    /// Return the stored name.
    fn get_name(&self) -> &str {
        &self.name
    }

    /// Stream the responses for the provided `messages` and `system` prompt.
    ///
    /// The system prompt is passed through from the InferenceRequestParameter provided in [crate::runtime]
    /// This provides a lot of the supporting control flow and context propagation.
    /// This can also handle some of the underlying state management and verification.
    async fn stream(
        &self,
        _model_config: &ModelConfig,
        system: &str,
        messages: &[Message],
        tools: &[Tool],
    ) -> Result<MessageStream, ProviderError> {
        info!("Streaming request");
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<(Option<Message>, Option<ProviderUsage>), ProviderError>>(32);
        let generator = self.generator.clone();
        let messages = messages.to_vec();
        debug!("Messages count: {}", messages.len());
        trace!("Messages: {:?}", messages);
        let tools = tools.to_vec();
        let system_prompt = system.to_string();
        let stringifier = self.stringifier.clone();
        tokio::spawn(async move {
            tokio::task::spawn_blocking(move || {
                info!("Producing request");
                trace!("Request with messages: {:?}", messages);
                let request = GenerationRequest{
                    messages: &messages,
                    stringifier: &stringifier,
                    tools: &tools,
                    tx: &tx,
                    system_prompt
                };
                let result = generator.generate(request);
                if let Err(err) = result {
                    let msg = match &err {
                        ProviderError::ExecutionError(s) => s.as_str(),
                        ProviderError::ContextLengthExceeded(s) => s.as_str(),
                        _ => "unknown error",
                    };
                    eprintln!("Error: {msg}");
                    let _ = tx.blocking_send(Err(err));
                }
            });
        });
        Ok(Box::pin(try_stream! {
            while let Some(result) = rx.recv().await {
                yield result?;
            }
        }))
    }
}