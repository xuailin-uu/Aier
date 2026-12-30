mod bounded_http;
pub mod domain;
#[cfg(test)]
mod install_matrix;
mod installer;
pub(crate) mod oauth;
mod resolver;
pub(crate) use resolver::is_private_or_reserved;
mod runtime;
mod service;

pub(crate) use runtime::agent::{MAX_TOOL_ARGUMENT_BYTES, MAX_TOOL_RESULT_BYTES};
pub use service::McpPluginService;
pub(crate) use service::agent::{AgentMcpSession, validate_agent_plugin_ids};
pub(crate) use service::management::AgentMcpManager;

// A GUI host has no console for local servers or their installation helpers to
// inherit. Keep their pipes usable without creating a console on Windows.
fn background_command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(program);
    command.kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    command
}
