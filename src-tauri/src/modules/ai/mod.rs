pub mod agent;
pub(crate) mod agent_charts;
pub(crate) mod agent_memory;
pub mod agent_questions;
mod agent_repair;
pub(crate) mod agent_reply_ui;
mod agent_retry;
pub mod agent_settings;
mod agent_trace;
mod attachments;
mod background;
pub mod chat;
mod chat_activity;
mod chat_questions;
mod context_files;
pub mod domain;
pub mod link_preview;
pub mod memory;
mod memory_worker;
pub(crate) mod memory_files;
pub mod message_links;
mod project_git;
mod project_startup;
pub(super) mod projects;
mod sandbox;
pub mod service;
mod skills;
#[cfg(all(test, windows))]
pub(crate) mod t08_faults;
pub(crate) mod task_shell;
pub(crate) mod task_writeback;
mod tool_logs;
pub mod transient_chat;
mod warm_agent;
#[cfg(windows)]
mod windows_command;

pub use chat::schedules::{AiScheduleChange, AiSchedules};
pub use service::{AiInvocationService, AiService};
