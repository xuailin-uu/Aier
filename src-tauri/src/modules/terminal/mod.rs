mod integration;
pub(crate) mod output_flow;
pub(crate) mod profiles;
mod service;

pub(crate) use integration::{IntegrationParser, ParsedTerminalItem};
pub use service::{TerminalDirectory, TerminalService};

pub(crate) use service::{RemoteCommandCapture, TerminalProgram};
