use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{
    Arc, LazyLock, Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

#[cfg(windows)]
use super::platform::windows::developer_symbols;
#[cfg(windows)]
pub use super::platform::windows::developer_symbols::run_symbol_helper_if_requested;
use crate::error::{AppErrorDto, AppResult};

pub(crate) const RETAINED_EVENTS: usize = 2_048;
const PAGE_SIZE: usize = 100;
pub(crate) const STACK_FRAMES: usize = 24;
pub(crate) const SYMBOL_CHARS: usize = 240;
static ENABLED: AtomicBool = AtomicBool::new(false);
static LOG: LazyLock<Mutex<DiagnosticLog>> = LazyLock::new(Mutex::default);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DiagnosticStackState {
    None,
    Pending,
    Resolving,
    Resolved,
    Failed,
}

// Only the native helper receives these build-relative positions. A missing
// frame stays in place so unresolved DLLs never shift subsequent frame numbers.
#[derive(Clone, Copy, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Frame {
    pub image: [u8; 16],
    pub age: u32,
    pub offset: u32,
}

pub(crate) type Frames = Arc<[Option<Frame>]>;

#[derive(Default)]
enum Resolution {
    #[default]
    Pending,
    Resolving,
    Resolved(Vec<String>),
    Failed(&'static str),
}

struct Trace {
    frames: Frames,
    state: parking_lot::Mutex<Resolution>,
}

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
    stack_state: DiagnosticStackState,
    stack_error: Option<String>,
    #[serde(skip)]
    #[specta(skip)]
    native: Option<Arc<Trace>>,
}

impl DiagnosticEntry {
    pub(crate) fn stack_failed(&self) -> bool {
        self.stack_state == DiagnosticStackState::Failed
    }

    fn project(mut self) -> Self {
        if let Some(trace) = self.native.take() {
            self.stack_state = match &*trace.state.lock() {
                Resolution::Pending => DiagnosticStackState::Pending,
                Resolution::Resolving => DiagnosticStackState::Resolving,
                Resolution::Resolved(frames) => {
                    self.stack.clone_from(frames);
                    DiagnosticStackState::Resolved
                }
                Resolution::Failed(reason) => {
                    self.stack_error = Some((*reason).into());
                    DiagnosticStackState::Failed
                }
            };
        }
        self
    }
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
    // Count retained events, independent of any read or export snapshot.
    traces: HashMap<Frames, (Arc<Trace>, usize)>,
    last_id: u32,
    omitted: u32,
}

impl DiagnosticLog {
    fn push(&mut self, mut entry: DiagnosticEntry) {
        self.last_id = self.last_id.saturating_add(1);
        entry.id = self.last_id;
        if self.entries.len() == RETAINED_EVENTS {
            if let Some(trace) = self.entries.pop_front().and_then(|entry| entry.native)
                && let Some((_, count)) = self.traces.get_mut(&trace.frames)
            {
                *count -= 1;
                if *count == 0 {
                    self.traces.remove(&trace.frames);
                }
            }
            self.omitted = self.omitted.saturating_add(1);
        }
        if let Some(trace) = &mut entry.native {
            let (shared, count) = self
                .traces
                .entry(trace.frames.clone())
                .or_insert_with(|| (trace.clone(), 0));
            *count += 1;
            *trace = shared.clone();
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

// A panic may interrupt a writer on the same thread. Buffer it without
// waiting for the log and drain it on the next normal log access.
static PANICS: LazyLock<parking_lot::Mutex<VecDeque<DiagnosticEntry>>> =
    LazyLock::new(Default::default);
static OMITTED_PANICS: AtomicU32 = AtomicU32::new(0);

fn log() -> MutexGuard<'static, DiagnosticLog> {
    let mut log = LOG.lock().unwrap_or_else(|error| error.into_inner());
    log.omitted = log
        .omitted
        .saturating_add(OMITTED_PANICS.swap(0, Ordering::Relaxed));
    for entry in PANICS.lock().drain(..) {
        log.push(entry);
    }
    log
}

pub fn page(before: Option<u32>) -> DeveloperLogPage {
    let mut page = log().page(before, PAGE_SIZE);
    page.entries = page
        .entries
        .into_iter()
        .map(DiagnosticEntry::project)
        .collect();
    page
}

fn expired() -> AppErrorDto {
    AppErrorDto::diagnostic(
        "developer.entry_expired",
        "这条运行日志已被淘汰，请刷新后查看",
    )
}

fn cancelled() -> AppErrorDto {
    AppErrorDto::diagnostic("developer.cancelled", "错误栈解析已取消")
}

pub async fn resolve_stack(
    id: u32,
    cancellation: &CancellationToken,
    slots: Arc<Semaphore>,
) -> AppResult<DiagnosticEntry> {
    let entry = log()
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .cloned()
        .ok_or_else(expired)?;
    resolve_entries(std::slice::from_ref(&entry), cancellation, slots).await?;
    if !log().entries.iter().any(|retained| retained.id == id) {
        return Err(expired());
    }
    Ok(entry.project())
}

pub async fn resolved_export_snapshot(
    cancellation: &CancellationToken,
    slots: Arc<Semaphore>,
) -> AppResult<DeveloperLogPage> {
    // Freeze the selection once the destination is confirmed. Rollover during
    // resolution must not change which entries the user gets.
    let mut snapshot = log().page(None, RETAINED_EVENTS);
    resolve_entries(&snapshot.entries, cancellation, slots).await?;
    snapshot.entries = snapshot
        .entries
        .into_iter()
        .map(DiagnosticEntry::project)
        .collect();
    Ok(snapshot)
}

struct Batch(Vec<Arc<Trace>>);

impl Batch {
    fn begin(entries: &[DiagnosticEntry]) -> Self {
        let mut batch = Batch(Vec::new());
        for trace in entries.iter().filter_map(|entry| entry.native.as_ref()) {
            let mut state = trace.state.lock();
            if matches!(*state, Resolution::Pending) {
                *state = Resolution::Resolving;
                batch.0.push(trace.clone());
            }
        }
        batch
    }

    fn complete(&self, result: ResolvedStacks) {
        match result {
            Ok(stacks) if stacks.len() == self.0.len() => {
                for (trace, frames) in self.0.iter().zip(stacks) {
                    *trace.state.lock() = match frames {
                        Some(symbols) if !symbols.is_empty() => Resolution::Resolved(symbols),
                        _ => Resolution::Failed("本机缺少匹配的调试符号，无法解析错误栈"),
                    };
                }
            }
            result => {
                let reason = result.err().unwrap_or("错误栈解析结果不完整");
                for trace in &self.0 {
                    *trace.state.lock() = Resolution::Failed(reason);
                }
            }
        }
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        for trace in &self.0 {
            let mut state = trace.state.lock();
            if matches!(*state, Resolution::Resolving) {
                *state = Resolution::Pending;
            }
        }
    }
}

async fn resolve_entries(
    entries: &[DiagnosticEntry],
    cancellation: &CancellationToken,
    slots: Arc<Semaphore>,
) -> AppResult<()> {
    static RESOLVER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    static WAITERS: Semaphore = Semaphore::const_new(RETAINED_EVENTS + 1);
    if cancellation.is_cancelled() {
        return Err(cancelled());
    }
    if !entries.iter().any(|entry| entry.native.is_some()) {
        return Ok(());
    }
    let _waiter = WAITERS.try_acquire().map_err(|_| {
        AppErrorDto::diagnostic("developer.busy", "错误栈解析队列已满，请稍后再试").retryable()
    })?;
    let _owner = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(cancelled()),
        owner = RESOLVER.lock() => owner,
    };
    let batch = Batch::begin(entries);
    if batch.0.is_empty() {
        return Ok(());
    }
    let permit = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(cancelled()),
        permit = slots.acquire_owned() => permit.map_err(|_| cancelled())?,
    };
    let frames = batch.0.iter().map(|trace| trace.frames.clone()).collect();
    let result = resolve_native(frames, cancellation, permit).await;
    if cancellation.is_cancelled() {
        return Err(cancelled());
    }
    batch.complete(result);
    Ok(())
}

pub(crate) type ResolvedStacks = Result<Vec<Option<Vec<String>>>, &'static str>;

#[cfg(windows)]
use developer_symbols::resolve as resolve_native;

#[cfg(not(windows))]
async fn resolve_native(
    _: Vec<Frames>,
    _: &CancellationToken,
    _: tokio::sync::OwnedSemaphorePermit,
) -> ResolvedStacks {
    Err("当前环境不支持 Windows 调试符号")
}

enum RecordedStack {
    Text(Vec<String>),
    #[cfg(any(windows, test))]
    Native(Frames),
}

fn make_entry(
    level: &str,
    target: &str,
    location: Option<String>,
    fields: BTreeMap<String, String>,
    stack: RecordedStack,
) -> DiagnosticEntry {
    let mut entry = DiagnosticEntry {
        id: 0,
        time: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        level: level.into(),
        target: target.into(),
        location,
        fields,
        stack: Vec::new(),
        stack_state: DiagnosticStackState::None,
        stack_error: None,
        native: None,
    };
    match stack {
        RecordedStack::Text(frames) if !frames.is_empty() => {
            entry.stack_state = DiagnosticStackState::Resolved;
            entry.stack = frames;
        }
        RecordedStack::Text(_) => {}
        #[cfg(any(windows, test))]
        RecordedStack::Native(frames) if frames.is_empty() => {
            entry.stack_state = DiagnosticStackState::Failed;
            entry.stack_error = Some("未能捕获原生错误栈".into());
        }
        #[cfg(any(windows, test))]
        RecordedStack::Native(frames) => {
            entry.stack_state = DiagnosticStackState::Pending;
            entry.native = Some(Arc::new(Trace {
                frames,
                state: Default::default(),
            }));
        }
    }
    entry
}

fn record(
    level: &str,
    target: &str,
    location: Option<String>,
    fields: BTreeMap<String, String>,
    stack: RecordedStack,
) {
    if !enabled() {
        return;
    }
    let entry = make_entry(level, target, location, fields, stack);
    if target == "app::panic" {
        if let Ok(mut log) = LOG.try_lock() {
            log.push(entry);
        } else if let Some(mut pending) = PANICS.try_lock() {
            if pending.len() == RETAINED_EVENTS {
                pending.pop_front();
                OMITTED_PANICS.fetch_add(1, Ordering::Relaxed);
            }
            pending.push_back(entry);
        } else {
            OMITTED_PANICS.fetch_add(1, Ordering::Relaxed);
        }
        return;
    }
    log().push(entry);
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

#[cfg(windows)]
#[inline(never)]
fn native_stack() -> RecordedStack {
    RecordedStack::Native(developer_symbols::capture())
}

#[cfg(not(windows))]
fn native_stack() -> RecordedStack {
    RecordedStack::Text(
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
                Some(symbol.chars().take(SYMBOL_CHARS).collect())
            })
            .take(STACK_FRAMES)
            .collect(),
    )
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
            RecordedStack::Text(Vec::new()),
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
        RecordedStack::Text(stack),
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
            RecordedStack::Text(Vec::new()),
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

    fn captured(request: &str, age: u32) -> DiagnosticEntry {
        make_entry(
            "ERROR",
            "app::error",
            Some("fixture.rs:19".into()),
            BTreeMap::from([("request_id".into(), request.into())]),
            RecordedStack::Native(Arc::from([Some(Frame {
                image: [31; 16],
                age,
                offset: 0x123456,
            })])),
        )
    }

    #[test]
    fn same_build_and_frames_are_resolved_once_without_exposing_native_positions() {
        let mut log = DiagnosticLog::default();
        log.push(captured("a", 1));
        log.push(captured("b", 1));
        log.push(captured("c", 2));
        let snapshot = log.page(None, RETAINED_EVENTS);
        let wire = serde_json::to_string(&snapshot).unwrap();
        for forbidden in ["native", "image", "offset", "1193046"] {
            assert!(!wire.contains(forbidden));
        }
        let view = || {
            log.page(None, PAGE_SIZE)
                .entries
                .into_iter()
                .map(DiagnosticEntry::project)
                .collect::<Vec<_>>()
        };
        assert!(
            view()
                .iter()
                .all(|entry| entry.stack_state == DiagnosticStackState::Pending
                    && entry.stack.is_empty())
        );
        let batch = Batch::begin(&snapshot.entries);
        assert!(
            view()
                .iter()
                .all(|entry| entry.stack_state == DiagnosticStackState::Resolving)
        );
        batch.complete(Ok(vec![None, Some(vec!["fixture::caller".into()])]));
        let rows = view();
        assert_eq!(rows[0].stack_state, DiagnosticStackState::Failed);
        assert!(rows[0].stack_error.is_some());
        assert_eq!(rows[0].location.as_deref(), Some("fixture.rs:19"));
        assert_eq!(rows[1].stack, ["fixture::caller"]);
        assert_eq!(rows[2].stack, ["fixture::caller"]);
        assert_eq!(rows[1].fields["request_id"], "b");
        assert_eq!(rows[2].fields["request_id"], "a");
        assert_ne!(rows[1].id, rows[2].id);
    }

    #[test]
    fn rollover_removes_last_cached_trace_without_changing_an_in_flight_export() {
        let mut log = DiagnosticLog::default();
        log.push(captured("old", 1));
        let export = log.page(None, RETAINED_EVENTS);
        let batch = Batch::begin(&export.entries);
        for _ in 0..RETAINED_EVENTS {
            log.push(make_entry(
                "INFO",
                "app::command",
                None,
                BTreeMap::new(),
                RecordedStack::Text(Vec::new()),
            ));
        }
        log.push(captured("new", 1));
        batch.complete(Ok(vec![Some(vec!["old::symbol".into()])]));
        assert_eq!(export.entries[0].clone().project().stack, ["old::symbol"]);
        let current = log.page(None, PAGE_SIZE).entries[0].clone().project();
        assert_eq!(current.stack_state, DiagnosticStackState::Pending);
        assert_eq!(current.fields["request_id"], "new");
        assert!(current.stack.is_empty());
    }

    #[tokio::test]
    async fn cancelled_wait_restores_pending_and_expired_id_is_a_diagnostic_error() {
        let entries = [captured("active", 1)];
        let cancellation = CancellationToken::new();
        let slots = Arc::new(Semaphore::new(0));
        let mut read = std::pin::pin!(resolve_entries(&entries, &cancellation, slots.clone()));
        assert!(futures::poll!(&mut read).is_pending());
        assert_eq!(
            entries[0].clone().project().stack_state,
            DiagnosticStackState::Resolving
        );
        cancellation.cancel();
        assert_eq!(read.await.unwrap_err().code, "developer.cancelled");
        assert_eq!(
            entries[0].clone().project().stack_state,
            DiagnosticStackState::Pending
        );
        let stale = resolve_stack(0, &CancellationToken::new(), slots).await;
        assert_eq!(stale.err().unwrap().code, "developer.entry_expired");
    }

    #[test]
    fn empty_native_capture_is_distinct_from_commands_and_frontend_locations() {
        let entry =
            |stack| make_entry("ERROR", "app::test", None, BTreeMap::new(), stack).project();
        let missing = entry(RecordedStack::Native(Arc::from([])));
        assert!(missing.stack_failed());
        assert!(missing.stack_error.is_some());
        assert_eq!(
            entry(RecordedStack::Text(vec![])).stack_state,
            DiagnosticStackState::None
        );
        let frontend = entry(RecordedStack::Text(vec!["line 13, column 42".into()]));
        assert_eq!(frontend.stack_state, DiagnosticStackState::Resolved);
        assert_eq!(frontend.stack, ["line 13, column 42"]);
    }

    #[test]
    fn pages_return_all_retained_entries_in_order_after_rollover() {
        let mut log = DiagnosticLog::default();
        for _ in 0..(RETAINED_EVENTS + 3) {
            log.push(make_entry(
                "INFO",
                "app::test",
                None,
                BTreeMap::new(),
                RecordedStack::Text(Vec::new()),
            ));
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
