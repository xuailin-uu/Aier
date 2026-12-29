#[cfg(windows)]
pub(crate) mod administrator;
#[cfg(windows)]
pub(crate) mod ai_project_files;
#[cfg(windows)]
pub mod capture_certificate;
#[cfg(windows)]
pub mod capture_proxy;
#[cfg(all(windows, feature = "desktop"))]
pub(crate) mod collection_file_dialog;
#[cfg(windows)]
pub(crate) mod collection_files;
#[cfg(windows)]
pub(crate) mod collection_io;
pub mod database_clients;
#[cfg(windows)]
pub(crate) mod developer_symbols;
pub mod environment_variables;
pub mod everything;
#[cfg(windows)]
pub(crate) mod file_actions;
#[cfg(windows)]
pub(crate) mod file_manager;
#[cfg(windows)]
pub(crate) mod file_shell;
pub mod network;
pub mod port_processes;
#[cfg(windows)]
mod process_metrics;
#[cfg(all(windows, feature = "desktop"))]
pub(crate) use process_metrics::{creation_time, installer_bundle_id, installer_product_name, installer_product_version};
#[cfg(windows)]
pub(crate) mod recycle_bin;
pub(crate) mod side_browser;

#[cfg(all(windows, feature = "desktop"))]
pub(crate) mod task_notifications;
#[cfg(any(test, all(windows, feature = "desktop")))]
pub(crate) mod tray_popup;
