//! Provide a tool for shell executions.
//!
//! This will be copied fairly directly from ngrc.
//! It should subsequently be updated along various axes,
//! and likely also extracted.

use crate::session::Session;

use rmcp::{
    handler::server::router::tool::{AsyncTool, ToolBase},
    model::ErrorData,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    process::Stdio,
    time::Duration,
};

/// Model the input parameter for the tool.
#[derive(Default, Deserialize, JsonSchema)]
pub struct ShellInput {
    /// A non-interactive /bin/bash command.
    /// Each call starts in the project directory.
    command: String,
}

/// Model the products of a shell invocation.
#[derive(Serialize, JsonSchema)]
pub struct ShellOutput {
    /// Capture the output that was emitted to stdout.
    stdout: String,
    /// Capture the output that was emitted to stderr.
    stderr: String,
    /// Capture the status code that was returned on process exit.
    /// i32 is inherited but high...I think most OSes would only yield an i8.
    exit_code: Option<i32>,
}

/// Represent the shell tool.
pub struct Shell;

/// Wire Shell up as a tool.
///
/// This seemingly relies on type aliases to assign roles.
impl ToolBase for Shell {
    /// Map ShellInput as Parameter type.
    type Parameter = ShellInput;
    /// Map ShellOutput as Output type.
    type Output = ShellOutput;
    /// Use rcmp ErrorData for Errors.
    type Error = ErrorData;

    /// Provide the name for this tool.
    fn name() -> Cow<'static, str> {
        "shell".into()
    }

    /// Describe this tool.
    fn description() -> Option<Cow<'static, str>> {
        Some(r#"Execute a non-interactive Bash command in the project directory.
Use this to inspect, edit, and test code.
Commands time out after 120 seconds;
cwd changes do not persist between calls."#.into())
    }
}

/// Define implementation logic.
///
/// There's currently a bit of unwanted coupling between this tool and the Session.
/// In this particular case at least this is related to some of the implicit state,
/// so my thought is likely to just remove that state and then expect all relevant
/// parameters to be passed as input and the type parameter to not be used (or at least
/// be narrowed to a general trait).
/// The implicit state is the cwd, where it feels clearest to just expect absolute
/// paths...and based on previous work this also seems more tractable in regards to
/// things like working across multiple environments or sandboxes.
impl AsyncTool<Session> for Shell {
    /// The template for interpretation should be parameterized (path, flags, etc.)
    /// as should the timeout duration
    async fn invoke(session: &Session, input: ShellInput) -> Result<ShellOutput, ErrorData> {
        eprintln!("\n$ {}", input.command);
        // Is this a fluent interface that could just be assigned?
        let mut command = tokio::process::Command::new("/bin/bash");
        command
            .arg("-c")
            .arg(input.command)
            .current_dir(&session.cwd)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(120), command.output())
            .await
            .map_err(|_| ErrorData::internal_error("sheell times out after 120 seconds", None))?
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
        Ok(ShellOutput {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            exit_code: output.status.code(),
        })
    }
}
