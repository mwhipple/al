//! Support ChatML tool parsing.

use crate::delegating_provider::ResponseMessagifier;

use anyhow::{Context, Result};
use log::{debug, error};
use oi_kit_providers::conversation::message::Message;
use rmcp::model::CallToolRequestParams;
use regex::regex;
use serde::Deserialize;
use serde_json::{
    map::Map,
    value::Value,
};
use uuid::Uuid;

#[derive(Deserialize)]
struct ToolCall {
    name: String,
    arguments: Map<String, Value>,
}

/// This will start with some basic regex parsing.
/// More can likely be shifted to the parser itself,
/// but this can start with presumed non-greedy matches
/// which can be applied repeatedly (to capture multiple
/// calls). This feels like a pretty glaring spot where
/// tests and benchmarks would be valuable....
/// but right now I'm waiting to assign those to Al.
pub struct ChatMLMessagifier;
impl ResponseMessagifier for ChatMLMessagifier {
    fn messagify(&self, response_string: String) -> Result<Vec<Message>> {
        // Set the regex to (?m) multiline where . can match \n (?s)
        let tool_call_re = regex!(r"(?m)(?s)(?<pre>.*)<tool_call>(?<call>.+)</tool_call>(?<post>.*)");
        if response_string.is_empty() {
            return Ok(vec![]);
        };
        let Some(caps) = tool_call_re.captures(&response_string) else {
            debug!("No tool call detected");
            return Ok(vec![Message::assistant().with_text(response_string)]);
        };
        let mut messages = vec![];
        messages.extend(self.messagify(caps["pre"].to_string())?);
        debug!("Parsing tool call");
        let call = &caps["call"];
        let call_id = Uuid::new_v4().to_string();
        let tool_call: ToolCall = serde_json::from_str(call)
            .with_context(|| {
                error!("Failure parsing tool call:\n {}", call);
                "Failure parsing tool call"
            })?;
        messages.push(Message::assistant().with_tool_request(
            call_id,
            Ok(CallToolRequestParams::new(tool_call.name).with_arguments(tool_call.arguments)),
        ));
        messages.extend(self.messagify(caps["post"].to_string())?);
        Ok(messages)
    }
}