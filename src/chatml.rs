//! Support ChatML tool parsing.
//!
//! This is likely to be generalized to suppor other ChatML
//! message types.
//!
//! A specification for ChatML should be referenced here
//! (an authoritative source was not readily discoverable,
//! and given the probablistic output may not be particularly
//! useful regardless).
//!
//! Here ChatML will be treated as loose XML where
//! elements can be embedded within messages and this
//! logic will extract known elements using the
//! enclosing tags `<some_element>...</some_element>`.
//!
//! The parsing logic will extract all supported elements
//! and will produce a vector of parsed messages. The
//! produced messages will be in the order of the input
//! text, where any non-empty non-element text will
//! be represented by a text message, and each supported
//! element will be parsed based on its type.
//! (doc with tests to follow).
//!
//! This currently only supports `tool_call` elements
//! where the contents should be JSON encoded [ToolCall]s.
use crate::delegating_provider::ResponseMessagifier;

use anyhow::{Context, Result, bail};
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

/// Model a tool call request from the LLM.
///
/// This construct is not ChatML specific, but is currently
/// small enough and overlaps with the tool request logic
/// that it seems premature to extract for sharing.
///
/// Each tool call will also be given a unique identifier
/// for response correlation.
#[derive(Deserialize)]
struct ToolCall {
    /// The name of the tool to invoke.
    name: String,
    /// Named parameters to pass to the tool.
    /// Keep this object simple:
    /// <https://github.com/mwhipple/al/discussions/36>
    arguments: Map<String, Value>,
}

/// This will start with some basic regex parsing.
/// More can likely be shifted to the parser itself,
/// This presumes non-greedy matches
/// which can be applied repeatedly (to capture multiple
/// calls). This feels like a pretty glaring spot where
/// tests and benchmarks would be valuable....
/// but right now I'm waiting to assign those to Al.
pub struct ChatMLMessagifier;
impl ResponseMessagifier for ChatMLMessagifier {
    /*    fn messagify(&self, response_string: String) -> Result<Vec<Message>> {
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
                error!("Failure parsing tool call:\n {} in message: \n---\n{}\n---\n", call, response_string);
                "Failure parsing tool call"
            })?;
        messages.push(Message::assistant().with_tool_request(
            call_id,
            Ok(CallToolRequestParams::new(tool_call.name).with_arguments(tool_call.arguments)),
        ));
        messages.extend(self.messagify(caps["post"].to_string())?);
        Ok(messages)
       }*/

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
        match parse_tool_call(call) {
            Ok(tool_call) => {
                let params = CallToolRequestParams::new(tool_call.name).with_arguments(tool_call.arguments);
                messages.push(Message::assistant().with_tool_request(call_id, Ok(params)));
            },
            Err(e) => {
                error!("Error {e} parsing: {response_string})");
            },
        };
        messages.extend(self.messagify(caps["post"].to_string())?);
        Ok(messages)
    }
}

// Interim hack to hardcode the current tool
fn parse_tool_call(input: &str) -> Result<ToolCall> {
    let tool_call_re = regex!(r"(?m)(?s)\s*<function=shell>\s*<parameter=command>(?<body>.*)</parameter>\s*</function>\s*");
    let Some(caps) = tool_call_re.captures(&input) else {
        bail!("Unsupported tool call");
    };
    let mut arguments = Map::new();
    arguments.insert("command".to_string(), Value::String((&caps["body"]).to_string()));
    Ok(ToolCall{ name: "shell".to_string(), arguments })
}
