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
