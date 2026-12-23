use std::collections::{BTreeMap, VecDeque};
use std::sync::{
    LazyLock, Mutex,
    atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};
use specta::Type;

const RETAINED_EVENTS: usize = 2_048;
const PAGE_SIZE: usize = 100;
const STACK_FRAMES: usize = 24;
static ENABLED: AtomicBool = AtomicBool::new(false);
static LOG: LazyLock<Mutex<DiagnosticLog>> = LazyLock::new(Mutex::default);

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticEntry {
    id: u32,
    time: String,
    level: String,
    target: String,
    location: Option<String>,
    fields: BTreeMap<String, String>,
    stack: Vec<String>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeveloperLogPage {
    enabled: bool,
    version: String,
    os: String,
    arch: String,
    debug: bool,
    process_id: u32,
    omitted: u32,
    next_before: Option<u32>,
    entries: Vec<DiagnosticEntry>,
}

#[derive(Default)]
struct DiagnosticLog {
    entries: VecDeque<DiagnosticEntry>,
    last_id: u32,
    omitted: u32,
}

impl DiagnosticLog {
    fn push(&mut self, mut entry: DiagnosticEntry) {
        self.last_id = self.last_id.saturating_add(1);
        entry.id = self.last_id;
        if self.entries.len() == RETAINED_EVENTS {
            self.entries.pop_front();
            self.omitted = self.omitted.saturating_add(1);
        }
        self.entries.push_back(entry);
    }

    fn page(&self, before: Option<u32>, limit: usize) -> DeveloperLogPage {
        let mut matching = self
            .entries
            .iter()
            .rev()
            .filter(|entry| before.is_none_or(|id| entry.id < id));
        let entries: Vec<_> = matching.by_ref().take(limit).cloned().collect();
        let next_before = matching
            .next()
            .and_then(|_| entries.last().map(|entry| entry.id));
        DeveloperLogPage {
            enabled: enabled(),
            version: env!("CARGO_PKG_VERSION").into(),
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            debug: cfg!(debug_assertions),
            process_id: std::process::id(),
            omitted: self.omitted,
            next_before,
            entries,
        }
    }
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn page(before: Option<u32>) -> DeveloperLogPage {
    LOG.lock()
        .unwrap_or_else(|error| error.into_inner())
        .page(before, PAGE_SIZE)
}

#[cfg(all(windows, feature = "desktop"))]
pub fn export_snapshot() -> DeveloperLogPage {
    LOG.lock()
        .unwrap_or_else(|error| error.into_inner())
        .page(None, RETAINED_EVENTS)
}

fn record(
    level: &str,
    target: &str,
    location: Option<String>,
    fields: BTreeMap<String, String>,
    stack: Vec<String>,
) {
    if enabled() {
        LOG.lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(DiagnosticEntry {
                id: 0,
                time: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                level: level.into(),
                target: target.into(),
                location,
                fields,
                stack,
            });
    }
}

fn source_location(file: &str, line: u32) -> String {
    let file = file.replace('\\', "/");
    let file = file
        .rsplit_once("/src/")
        .map_or(file.as_str(), |(_, path)| path);
    format!(
        "{}:{line}",
        file.strip_prefix("src/")
            .unwrap_or(file)
            .rsplit('/')
            .next()
            .unwrap_or(file)
    )
}

fn native_stack() -> Vec<String> {
    std::backtrace::Backtrace::force_capture()
        .to_string()
        .lines()
        .filter_map(|line| {
            let (index, symbol) = line.trim().split_once(": ")?;
            index.parse::<u16>().ok()?;
            let symbol = symbol
                .strip_prefix("0x")
                .and_then(|value| value.split_once(" - ").map(|(_, name)| name))
                .unwrap_or(symbol);
            Some(symbol.chars().take(240).collect())
        })
        .take(STACK_FRAMES)
        .collect()
}

pub fn application_error(code: &str, request_id: &str, caller: &std::panic::Location<'_>) {
    if !enabled() {
        return;
    }
    let code = if safe_identifier(code) {
        code
    } else {
        "application.error"
    };
    record(
        "ERROR",
        "app::error",
        Some(source_location(caller.file(), caller.line())),
        BTreeMap::from([
            ("code".into(), code.into()),
            ("request_id".into(), request_id.into()),
        ]),
        native_stack(),
    );
}

#[cfg(feature = "desktop")]
pub fn command_dispatched(name: &str) {
    if enabled() && safe_identifier(name) && !name.starts_with("developer_log") {
        record(
            "INFO",
            "app::command",
            None,
            BTreeMap::from([("function".into(), name.into())]),
            Vec::new(),
        );
    }
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FrontendDiagnosticKind {
    Error,
    UnhandledRejection,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FrontendDiagnosticFrame {
    pub line: u32,
    pub column: u32,
}

pub fn frontend_error(kind: FrontendDiagnosticKind, frames: Vec<FrontendDiagnosticFrame>) {
    let kind = match kind {
        FrontendDiagnosticKind::Error => "error",
        FrontendDiagnosticKind::UnhandledRejection => "unhandled_rejection",
    };
    let stack = frames
        .into_iter()
        .take(STACK_FRAMES)
        .map(|frame| format!("line {}, column {}", frame.line, frame.column))
        .collect();
    record(
        "ERROR",
        "app::webview",
        None,
        BTreeMap::from([("kind".into(), kind.into())]),
        stack,
    );
}

fn safe_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b':'))
}

#[cfg(any(feature = "desktop", test))]
#[derive(Default)]
struct DiagnosticFields(BTreeMap<String, String>);

#[cfg(any(feature = "desktop", test))]
impl tracing::field::Visit for DiagnosticFields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        let name = field.name();
        if !matches!(
            name,
            "stage"
                | "phase"
                | "outcome"
                | "action"
                | "code"
                | "error_code"
                | "request_id"
                | "task_id"
        ) {
            return;
        }
        struct Token(String);
        impl std::fmt::Write for Token {
            fn write_str(&mut self, part: &str) -> std::fmt::Result {
                if self.0.len() + part.len() > 96 {
                    return Err(std::fmt::Error);
                }
                self.0.push_str(part);
                Ok(())
            }
        }
        let mut token = Token(String::new());
        if write!(&mut token, "{value:?}").is_ok() {
            self.record_str(field, token.0.trim_matches('"'));
        }
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        let name = field.name();
        if matches!(
            name,
            "stage" | "phase" | "outcome" | "action" | "code" | "error_code"
        ) && safe_identifier(value)
        {
            self.0.insert(name.into(), value.into());
        } else if matches!(name, "request_id" | "task_id") && uuid::Uuid::parse_str(value).is_ok() {
            self.0.insert(name.into(), value.into());
        }
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        let name = field.name();
        if name.ends_with("_ms")
            || name.ends_with("_count")
            || matches!(name, "process_id" | "dropped")
        {
            self.0.insert(name.into(), value.to_string());
        }
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        if matches!(field.name(), "success" | "cancelled" | "timed_out") {
            self.0.insert(field.name().into(), value.to_string());
        }
    }
}

#[cfg(any(feature = "desktop", test))]
pub(super) fn collects(metadata: &tracing::Metadata<'_>) -> bool {
    enabled()
        && (metadata
            .module_path()
            .is_some_and(|module| module.starts_with("tools_desktop_lib::"))
            || super::logging::should_write_to_file(metadata.target()))
}

#[cfg(any(feature = "desktop", test))]
pub(super) struct DiagnosticLayer;

#[cfg(any(feature = "desktop", test))]
impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for DiagnosticLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let metadata = event.metadata();
        if !collects(metadata) {
            return;
        }
        let mut fields = DiagnosticFields::default();
        event.record(&mut fields);
        let location = metadata
            .file()
            .zip(metadata.line())
            .map(|(file, line)| source_location(file, line));
        record(
            metadata.level().as_str(),
            metadata.target(),
            location,
            fields.0,
            Vec::new(),
        );
    }
}

#[cfg(feature = "desktop")]
mod preferences {
    use serde::{Deserialize, Serialize};
    use std::{io::Read, path::Path, sync::atomic::Ordering};

    use crate::error::{AppErrorDto, AppResult};

    const FILE_NAME: &str = "developer-mode.json";
    static SETTINGS_WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[derive(Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        version: u8,
        enabled: bool,
    }

    pub fn restore(profile: &Path) {
        let stored = std::fs::File::open(profile.join(FILE_NAME))
            .ok()
            .and_then(|file| {
                let mut data = Vec::new();
                file.take(256).read_to_end(&mut data).ok()?;
                serde_json::from_slice::<File>(&data).ok()
            });
        super::ENABLED.store(
            stored.is_some_and(|value| value.version == 1 && value.enabled),
            Ordering::Relaxed,
        );
    }

    pub async fn set_enabled(profile: &Path, enabled: bool) -> AppResult<()> {
        let _writer = SETTINGS_WRITE.lock().await;
        let profile = profile.to_owned();
        tokio::task::spawn_blocking(move || -> AppResult<()> {
            let failure =
                |_| AppErrorDto::new("developer.settings_write", "无法保存开发者模式设置");
            let temporary = tempfile::NamedTempFile::new_in(&profile).map_err(failure)?;
            serde_json::to_writer(
                temporary.as_file(),
                &File {
                    version: 1,
                    enabled,
                },
            )
            .map_err(|_| AppErrorDto::new("developer.settings_write", "无法写入开发者模式设置"))?;
            temporary.as_file().sync_all().map_err(failure)?;
            temporary.persist(profile.join(FILE_NAME)).map_err(|_| {
                AppErrorDto::new("developer.settings_write", "无法更新开发者模式设置")
            })?;
            super::ENABLED.store(enabled, Ordering::Relaxed);
            Ok(())
        })
        .await
        .map_err(|_| AppErrorDto::new("developer.settings_write", "开发者模式设置任务失败"))?
    }

    pub fn install_panic_hook() {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            if super::enabled() {
                let location = panic
                    .location()
                    .map(|location| super::source_location(location.file(), location.line()));
                super::record(
                    "ERROR",
                    "app::panic",
                    location,
                    Default::default(),
                    super::native_stack(),
                );
            }
            previous(panic);
        }));
    }
}

#[cfg(feature = "desktop")]
pub use preferences::{install_panic_hook, restore, set_enabled};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_return_all_retained_entries_in_order_after_rollover() {
        let mut log = DiagnosticLog::default();
        for _ in 0..(RETAINED_EVENTS + 3) {
            log.push(DiagnosticEntry {
                id: 0,
                time: String::new(),
                level: "INFO".into(),
                target: "app::test".into(),
                location: None,
                fields: BTreeMap::new(),
                stack: Vec::new(),
            });
        }
        let mut before = None;
        let mut observed = Vec::new();
        loop {
            let page = log.page(before, PAGE_SIZE);
            assert_eq!(page.omitted, 3);
            observed.extend(page.entries.into_iter().map(|entry| entry.id));
            let Some(next) = page.next_before else { break };
            before = Some(next);
        }
        let expected: Vec<_> = (4..=(RETAINED_EVENTS as u32 + 3)).rev().collect();
        assert_eq!(observed, expected);
        assert_eq!(
            log.page(None, RETAINED_EVENTS).entries.len(),
            RETAINED_EVENTS
        );
    }

    #[test]
    fn tracing_projection_excludes_credentials_paths_and_request_contents() {
        struct Capture(std::sync::Arc<Mutex<BTreeMap<String, String>>>);
        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Capture {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _: tracing_subscriber::layer::Context<'_, S>,
            ) {
                let mut fields = DiagnosticFields::default();
                event.record(&mut fields);
                *self.0.lock().expect("captured fields") = fields.0;
            }
        }
        use tracing_subscriber::prelude::*;
        let fields = std::sync::Arc::new(Mutex::new(BTreeMap::new()));
        let subscriber = tracing_subscriber::registry().with(Capture(fields.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(
                stage = "snapshot_written",
                duration_ms = 26u64,
                request_id = %"b1e621d7-a393-4358-a4a7-25f0e1a65df1",
                authorization = "sensitive-authorization",
                path = "/home/private/notes",
                action = "https://example.com/?key=sensitive-key",
                message = "user text",
            );
        });
        assert_eq!(
            *fields.lock().unwrap(),
            BTreeMap::from([
                ("stage".into(), "snapshot_written".into()),
                (
                    "request_id".into(),
                    "b1e621d7-a393-4358-a4a7-25f0e1a65df1".into()
                ),
                ("duration_ms".into(), "26".into()),
            ])
        );
        assert_eq!(
            source_location(r"C:\Users\test\private\src\entry.rs", 13),
            "entry.rs:13"
        );
    }
}
