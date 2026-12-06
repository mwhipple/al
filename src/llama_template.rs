//! Support the use of lllama.cpp templates for message rendering.

use anyhow::Result;
use crate::delegating_provider::{
    GenerationRequest,
    MessageStringifier,
    tools_prompt,
};
use llama_cpp_2::model::{
    LlamaChatMessage,
    LlamaChatTemplate,
    LlamaModel,
};
use log::{info, trace};
use oi_kit_provider_types::conversation::message::MessageContentBlock;
use oi_kit_providers::conversation::message::Message;
use rmcp::model::Role;
use std::sync::Arc;


#[derive(Clone)]
pub struct LlamaCppStringifier {
    model: Arc<LlamaModel>,
    template: LlamaChatTemplate,
}
impl LlamaCppStringifier {
    pub fn init(model: Arc<LlamaModel>) -> Result<Self> {
        Ok(LlamaCppStringifier { model: model.clone(), template: model.chat_template(None)? })
    }
}
impl MessageStringifier for LlamaCppStringifier {
    fn stringify(&self, req: &GenerationRequest<LlamaCppStringifier>) -> Result<String> {
        let system_prompt = format!("{}\n{}", req.system_prompt, tools_prompt(req.tools));
        let mut msgs = vec![LlamaChatMessage::new("system".to_string(), system_prompt)?];
        for m in req.messages {
            msgs.push(llama_message(m)?);
        }
        info!("Request with {} messages", msgs.len());
        trace!("Messages\n {:?}", msgs);
        Ok(self.model.apply_chat_template(&self.template, &msgs, true)?)
    }

}
fn llama_message(msg: &Message) -> Result<LlamaChatMessage> {
    Ok(LlamaChatMessage::new(
        match msg.role {
            Role::User => "user".to_string(),
            Role::Assistant => "assistant".to_string(),
        },
        msg.content.iter().map(llama_content).flatten().collect::<Vec<String>>().join("\n"))?)

}

fn llama_content(block: &MessageContentBlock) -> Option<String> {
    match block {
        MessageContentBlock::Text(_) => block.as_text().map(|s| s.to_string()),
        MessageContentBlock::ToolResponse(_) => block.as_tool_response_text(),
        _ => None,
    }
}
