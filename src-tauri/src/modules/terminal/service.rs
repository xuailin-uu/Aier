use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex, RwLock};
use portable_pty::{ChildKiller, MasterPty, PtySize, native_pty_system};
use tauri::ipc::Channel;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};

use super::integration::{IntegrationParser, ParsedTerminalItem};
use super::output_flow::{OutputFlowControl, validate_acknowledgement};
use super::profiles;
use crate::contracts::{
    AcknowledgeTerminalOutputRequest, EmptyResponse, ResizeTerminalSessionRequest, ShellKind,
    ShellPhase, ShellProfile, StartTerminalSessionRequest, StartTerminalSessionResponse,
    TerminalRendererTraits, TerminalSessionRequest, TerminalStreamEvent, TerminalStreamPayload,
    WriteTerminalInputRequest,
};
#[cfg(windows)]
use crate::contracts::{WindowsPtyBackend, WindowsPtyRendererTraits};
use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::process_job::ProcessJob;
use crate::tasks::{TaskRegistry, TaskState};

const EVENT_QUEUE_CAPACITY: usize = 64;
const MAX_INPUT_BYTES: usize = 64 * 1024;
const MAX_CAPTURED_COMMAND_BYTES: usize = 32 * 1024;
const MAX_SESSIONS: usize = 8;
const MAX_LIFECYCLE_WORKERS: usize = 2;
const PTY_READ_BUFFER_BYTES: usize = 4 * 1024;
const TERMINAL_CLOSE_GRACE: Duration = Duration::from_millis(250);
const TERMINAL_WORKER_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const TERMINAL_START_SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(500);
const TERMINAL_PANE_REUSE_TIMEOUT: Duration = Duration::from_secs(3);
const WORKER_JOIN_CHECK_INTERVAL: Duration = Duration::from_millis(10);
const EVENT_QUEUE_RETRY_INTERVAL: Duration = Duration::from_millis(1);

#[derive(Clone)]
pub struct TerminalService {
    inner: Arc<TerminalServiceInner>,
}

struct TerminalServiceInner {
    registry: Mutex<TerminalRegistry>,
    registry_changed: Condvar,
    registry_notify: Notify,
    tasks: TaskRegistry,
    dispatcher: Arc<EventDispatcher>,
    lifecycle_slots: Arc<Semaphore>,
    session_slots: Arc<Semaphore>,
    shutting_down: AtomicBool,
}

struct TerminalRegistry {
    accepting: bool,
    starting_panes: HashSet<String>,
    sessions: HashMap<String, Arc<TerminalSession>>,
    pane_sessions: HashMap<String, String>,
}

pub struct TerminalDirectory {
    pub path: PathBuf,
    pub synchronized: bool,
    pub shell_kind: ShellKind,
}

pub(crate) struct TerminalProgram {
    pub resolved: profiles::ResolvedShell,
    pub lease: Box<dyn Send + Sync>,
    pub parent_cancellation: tokio_util::sync::CancellationToken,
}

struct TerminalSession {
    database_connection_id: Option<String>,
    _program_lease: Option<Box<dyn Send + Sync>>,
    parent_cancellation: Option<tokio_util::sync::CancellationToken>,
    id: String,
    pane_id: String,
    task_id: String,
    shell_kind: ShellKind,
    capabilities: crate::contracts::ShellCapabilities,
    cwd: RwLock<Option<PathBuf>>,
    idle: AtomicBool,
    exited: AtomicBool,
    closing: AtomicBool,
    forced: AtomicBool,
    channel_connected: AtomicBool,
    sequence: AtomicU32,
    output_flow: OutputFlowControl,
    input_buffer: Mutex<CapturedInput>,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    job: Arc<ProcessJob>,
    channel: Channel<TerminalStreamEvent>,
    dispatcher: Arc<EventDispatcher>,
    tasks: TaskRegistry,
    workers: Mutex<SessionWorkers>,
    _session_slot: OwnedSemaphorePermit,
}

#[derive(Default)]
struct SessionWorkers {
    reader: Option<JoinHandle<()>>,
    waiter: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct CapturedInput {
    text: String,
    overflowed: bool,
}

enum DispatchMessage {
    Event {
        session: Arc<TerminalSession>,
        payload: TerminalStreamPayload,
    },
    Barrier(SyncSender<()>),
}

struct EventDispatcher {
    sender: Mutex<Option<SyncSender<DispatchMessage>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StartupState {
    Pending,
    Run,
    Abort,
}

struct StartupGate {
    state: Mutex<StartupState>,
    changed: Condvar,
}

struct StartReservation {
    inner: Arc<TerminalServiceInner>,
    pane_id: String,
    active: bool,
}

type ChildWaitResult = Result<Option<i32>, String>;

impl TerminalService {
    pub fn new(tasks: TaskRegistry) -> AppResult<Self> {
        Self::with_session_slots(tasks, Arc::new(Semaphore::new(MAX_SESSIONS)))
    }

    pub fn with_session_slots(
        tasks: TaskRegistry,
        session_slots: Arc<Semaphore>,
    ) -> AppResult<Self> {
        let dispatcher = EventDispatcher::new()?;
        Ok(Self {
            inner: Arc::new(TerminalServiceInner {
                registry: Mutex::new(TerminalRegistry {
                    accepting: true,
                    starting_panes: HashSet::new(),
                    sessions: HashMap::new(),
                    pane_sessions: HashMap::new(),
                }),
                registry_changed: Condvar::new(),
                registry_notify: Notify::new(),
                tasks,
                dispatcher,
                lifecycle_slots: Arc::new(Semaphore::new(MAX_LIFECYCLE_WORKERS)),
                session_slots,
                shutting_down: AtomicBool::new(false),
            }),
        })
    }

    pub fn list_profiles(&self) -> Vec<ShellProfile> {
        profiles::list_profiles()
    }

    pub async fn start(
        &self,
        request: StartTerminalSessionRequest,
        channel: Channel<TerminalStreamEvent>,
    ) -> AppResult<StartTerminalSessionResponse> {
        self.start_with_program(request, channel, None).await
    }

    pub(crate) async fn start_program(
        &self,
        request: StartTerminalSessionRequest,
        channel: Channel<TerminalStreamEvent>,
        program: TerminalProgram,
    ) -> AppResult<StartTerminalSessionResponse> {
        self.start_with_program(request, channel, Some(program))
            .await
    }

    pub(crate) async fn close_database_sessions(
        &self,
        owner: &str,
        connection_id: &str,
    ) -> AppResult<()> {
        if owner != "main" {
            return Ok(());
        }
        let ids: Vec<_> = self
            .inner
            .registry
            .lock()
            .sessions
            .values()
            .filter(|session| session.database_connection_id.as_deref() == Some(connection_id))
            .map(|session| session.id.clone())
            .collect();
        for session_id in ids {
            self.close(TerminalSessionRequest { session_id }).await?;
        }
        Ok(())
    }

    async fn start_with_program(
        &self,
        request: StartTerminalSessionRequest,
        channel: Channel<TerminalStreamEvent>,
        program: Option<TerminalProgram>,
    ) -> AppResult<StartTerminalSessionResponse> {
        validate_start_request(&request)?;
        let reservation = self.wait_for_start_reservation(&request.pane_id).await?;
        let session_slot = Arc::clone(&self.inner.session_slots)
            .try_acquire_owned()
            .map_err(|_| {
                AppErrorDto::new("terminal.session_limit", "同时运行的终端会话已达到上限")
            })?;
        let permit = Arc::clone(&self.inner.lifecycle_slots)
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("terminal.shutting_down", "应用正在退出"))?;
        let service = self.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            service.start_blocking(request, channel, reservation, session_slot, program)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "terminal start worker failed");
            AppErrorDto::new("terminal.start_failed", "无法启动终端会话")
        })?
    }

    async fn wait_for_start_reservation(&self, pane_id: &str) -> AppResult<StartReservation> {
        let deadline = Instant::now() + TERMINAL_PANE_REUSE_TIMEOUT;
        loop {
            let notified = self.inner.registry_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            match self.reserve_start(pane_id) {
                Ok(reservation) => return Ok(reservation),
                Err(error)
                    if matches!(
                        error.code.as_str(),
                        "terminal.pane_closing" | "terminal.pane_busy"
                    ) =>
                {
                    let existing_session = if error.code == "terminal.pane_busy" {
                        let registry = self.inner.registry.lock();
                        registry
                            .pane_sessions
                            .get(pane_id)
                            .and_then(|session_id| registry.sessions.get(session_id))
                            .cloned()
                    } else {
                        None
                    };
                    if let Some(session) = existing_session {
                        // A single no-op event detects a WebView Channel invalidated by a
                        // development reload. Delivery failure owns process-tree teardown.
                        let _ = session.enqueue(TerminalStreamPayload::Output {
                            data: String::new(),
                        });
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero()
                        || tokio::time::timeout(remaining, notified).await.is_err()
                    {
                        return Err(AppErrorDto::new(
                            "terminal.pane_busy",
                            "上一终端会话未在规定时间内完成释放",
                        ));
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn reserve_start(&self, pane_id: &str) -> AppResult<StartReservation> {
        let mut registry = self.inner.registry.lock();
        if !registry.accepting || self.inner.shutting_down.load(Ordering::Acquire) {
            return Err(AppErrorDto::new(
                "terminal.shutting_down",
                "应用正在退出，不能启动新终端",
            ));
        }
        if registry.starting_panes.contains(pane_id) {
            return Err(AppErrorDto::new(
                "terminal.pane_busy",
                "该终端窗格正在启动会话",
            ));
        }
        if let Some(session_id) = registry.pane_sessions.get(pane_id)
            && let Some(session) = registry.sessions.get(session_id)
        {
            if session.closing.load(Ordering::Acquire) {
                return Err(AppErrorDto::new(
                    "terminal.pane_closing",
                    "该终端窗格正在释放上一会话",
                )
                .retryable());
            }
            return Err(AppErrorDto::new(
                "terminal.pane_busy",
                "该终端窗格已有活动会话",
            ));
        }
        if registry.sessions.len() + registry.starting_panes.len() >= MAX_SESSIONS {
            return Err(AppErrorDto::new(
                "terminal.session_limit",
                "同时运行的终端会话已达到上限",
            ));
        }
        registry.starting_panes.insert(pane_id.to_string());
        Ok(StartReservation {
            inner: Arc::clone(&self.inner),
            pane_id: pane_id.to_string(),
            active: true,
        })
    }

    fn start_blocking(
        &self,
        request: StartTerminalSessionRequest,
        channel: Channel<TerminalStreamEvent>,
        reservation: StartReservation,
        session_slot: OwnedSemaphorePermit,
        program: Option<TerminalProgram>,
    ) -> AppResult<StartTerminalSessionResponse> {
        let mut renderer_traits = local_renderer_traits();
        let separate_wsl_prompt =
            program.is_none() && configure_wsl_prompt(&request, &mut renderer_traits);
        let (resolved, program_lease, parent_cancellation) = match program {
            Some(program) => {
                if program.parent_cancellation.is_cancelled() {
                    return Err(AppErrorDto::new(
                        "database.stale_connection",
                        "数据库连接已关闭",
                    ));
                }
                (
                    program.resolved,
                    Some(program.lease),
                    Some(program.parent_cancellation),
                )
            }
            None => (
                profiles::resolve_shell(
                    request.shell_kind,
                    request.starting_directory.as_deref(),
                    separate_wsl_prompt,
                )?,
                None,
                None,
            ),
        };
        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize {
                rows: request.rows,
                cols: request.columns,
                pixel_width: 0,
                pixel_height: 0,
            })
            .app_error("terminal.pty_failed", "无法创建终端 PTY")?;
        let mut child = pair
            .slave
            .spawn_command(resolved.command)
            .app_error("terminal.spawn_failed", "无法启动所选 Shell")?;
        let reader = pair.master.try_clone_reader().map_err(|error| {
            let _ = child.kill();
            tracing::error!(%error, "terminal reader creation failed");
            AppErrorDto::new("terminal.reader_failed", "无法读取终端输出")
        })?;
        let writer = pair.master.take_writer().map_err(|error| {
            let _ = child.kill();
            tracing::error!(%error, "terminal writer creation failed");
            AppErrorDto::new("terminal.writer_failed", "无法写入终端输入")
        })?;
        let killer = child.clone_killer();
        let job = match ProcessJob::attach(child.process_id()) {
            Ok(job) => job,
            Err(error) => {
                let _ = child.kill();
                return Err(error);
            }
        };

        let session_id = uuid::Uuid::new_v4().to_string();
        let task = self
            .inner
            .tasks
            .register(request.pane_id.clone(), "terminal");
        let session = Arc::new(TerminalSession {
            database_connection_id: request.database_connection_id,
            _program_lease: program_lease,
            parent_cancellation,
            id: session_id.clone(),
            pane_id: request.pane_id,
            task_id: task.id.clone(),
            shell_kind: request.shell_kind,
            capabilities: resolved.capabilities.clone(),
            cwd: RwLock::new(resolved.initial_cwd.clone()),
            idle: AtomicBool::new(true),
            exited: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            forced: AtomicBool::new(false),
            channel_connected: AtomicBool::new(true),
            sequence: AtomicU32::new(0),
            output_flow: OutputFlowControl::default(),
            input_buffer: Mutex::new(CapturedInput::default()),
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(Some(writer)),
            killer: Mutex::new(killer),
            job: Arc::new(job),
            channel,
            dispatcher: Arc::clone(&self.inner.dispatcher),
            tasks: self.inner.tasks.clone(),
            workers: Mutex::new(SessionWorkers::default()),
            _session_slot: session_slot,
        });
        let gate = Arc::new(StartupGate::new());
        let (status_sender, status_receiver) = sync_channel(1);

        let waiter_gate = Arc::clone(&gate);
        let waiter_session = Arc::clone(&session);
        let waiter = thread::Builder::new()
            .name(format!("terminal-wait-{session_id}"))
            .spawn(move || {
                if !waiter_gate.wait() {
                    let _ = child.kill();
                }
                let result = child
                    .wait()
                    .map(|status| i32::try_from(status.exit_code()).ok())
                    .map_err(|error| error.to_string());
                waiter_session.exited.store(true, Ordering::Release);
                let _ = status_sender.send(result);
            })
            .map_err(|error| {
                session.force_terminate();
                self.inner.tasks.remove(&task.id);
                tracing::error!(%error, "terminal wait worker creation failed");
                AppErrorDto::new("terminal.worker_failed", "无法启动终端等待线程")
            })?;
        session.workers.lock().waiter = Some(waiter);

        let reader_gate = Arc::clone(&gate);
        let reader_session = Arc::clone(&session);
        let reader_inner = Arc::downgrade(&self.inner);
        let nonce = resolved.nonce;
        let reader_worker = match thread::Builder::new()
            .name(format!("terminal-reader-{session_id}"))
            .spawn(move || {
                if !reader_gate.wait() {
                    return;
                }
                run_terminal_reader(reader, nonce, status_receiver, reader_session, reader_inner);
            }) {
            Ok(worker) => worker,
            Err(error) => {
                gate.abort();
                session.force_terminate();
                session.join_workers(Instant::now() + TERMINAL_WORKER_SHUTDOWN_TIMEOUT);
                self.inner.tasks.remove(&task.id);
                tracing::error!(%error, "terminal reader worker creation failed");
                return Err(AppErrorDto::new(
                    "terminal.worker_failed",
                    "无法启动终端读取线程",
                ));
            }
        };
        session.workers.lock().reader = Some(reader_worker);

        if let Err(error) = reservation.commit(Arc::clone(&session)) {
            gate.abort();
            session.force_terminate();
            session.join_workers(Instant::now() + TERMINAL_WORKER_SHUTDOWN_TIMEOUT);
            self.inner.tasks.remove(&task.id);
            return Err(error);
        }
        self.inner.tasks.set_state(&task.id, TaskState::Running);
        if session
            .enqueue(TerminalStreamPayload::Started {
                cwd: resolved
                    .initial_cwd
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned()),
                renderer_traits,
            })
            .is_err()
        {
            gate.abort();
            session.begin_close();
            session.force_terminate();
            session.join_workers(Instant::now() + TERMINAL_WORKER_SHUTDOWN_TIMEOUT);
            self.inner.remove_session(&session.id, &session.pane_id);
            self.inner.tasks.remove(&task.id);
            return Err(AppErrorDto::new(
                "terminal.channel_closed",
                "终端事件通道已关闭",
            ));
        }
        gate.run();

        Ok(StartTerminalSessionResponse {
            session_id,
            task_id: task.id,
            initial_cwd: resolved
                .initial_cwd
                .map(|path| path.to_string_lossy().into_owned()),
            capabilities: resolved.capabilities,
        })
    }

    pub fn write(&self, request: WriteTerminalInputRequest) -> AppResult<EmptyResponse> {
        if request.data.len() > MAX_INPUT_BYTES {
            return Err(AppErrorDto::new(
                "terminal.input_too_large",
                "单次终端输入超过允许大小",
            ));
        }
        let session = self.session(&request.session_id)?;
        ensure_session_open(&session)?;
        let executes = contains_execution_boundary(&request.data);
        // Input sent to a running program (including password prompts) must
        // never be carried over into the next shell command.
        let command =
            if session.database_connection_id.is_none() && session.idle.load(Ordering::Acquire) {
                capture_input(&session.input_buffer, &request.data, executes)
            } else {
                None
            };
        // An arrow-key recall may submit a command without any captured text.
        // Disarm before accepting further input even in that case.
        if executes && session.idle.swap(false, Ordering::AcqRel) && command.is_some() {
            let _ = session.enqueue(TerminalStreamPayload::ShellState {
                phase: ShellPhase::Running,
                command,
                cwd: None,
                exit_code: None,
            });
        }
        write_to_session(&session, request.data.as_bytes())?;
        Ok(EmptyResponse { ok: true })
    }

    pub fn acknowledge_output(
        &self,
        request: AcknowledgeTerminalOutputRequest,
    ) -> AppResult<EmptyResponse> {
        let char_count = validate_acknowledgement(request.char_count)?;
        if let Some(session) = self.inner.session_if_present(&request.session_id) {
            session.output_flow.acknowledge(char_count);
        }
        Ok(EmptyResponse { ok: true })
    }

    pub fn resize(&self, request: ResizeTerminalSessionRequest) -> AppResult<EmptyResponse> {
        if !(2..=500).contains(&request.columns) || !(2..=300).contains(&request.rows) {
            return Err(AppErrorDto::new("terminal.size_invalid", "终端尺寸无效"));
        }
        let session = self.session(&request.session_id)?;
        ensure_session_open(&session)?;
        let master = session.master.lock();
        master
            .as_ref()
            .ok_or_else(|| AppErrorDto::new("terminal.closed", "终端会话已关闭"))?
            .resize(PtySize {
                rows: request.rows,
                cols: request.columns,
                pixel_width: 0,
                pixel_height: 0,
            })
            .app_error("terminal.resize_failed", "无法调整终端尺寸")?;
        Ok(EmptyResponse { ok: true })
    }

    pub fn interrupt(&self, request: TerminalSessionRequest) -> AppResult<EmptyResponse> {
        let session = self.session(&request.session_id)?;
        ensure_session_open(&session)?;
        *session.input_buffer.lock() = CapturedInput::default();
        write_to_session(&session, &[0x03])?;
        Ok(EmptyResponse { ok: true })
    }

    pub fn owns_process(&self, process_id: u32) -> bool {
        let sessions = self
            .inner
            .registry
            .lock()
            .sessions
            .values()
            .cloned()
            .collect::<Vec<_>>();
        sessions
            .iter()
            .any(|session| session.job.contains(process_id))
    }

    pub fn interrupt_process(&self, process_id: u32) -> AppResult<bool> {
        let sessions = self
            .inner
            .registry
            .lock()
            .sessions
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let Some(session) = sessions
            .into_iter()
            .find(|session| session.job.contains(process_id))
        else {
            return Ok(false);
        };
        ensure_session_open(&session)?;
        *session.input_buffer.lock() = CapturedInput::default();
        write_to_session(&session, &[0x03])?;
        Ok(true)
    }

    pub fn change_directory(&self, session_id: &str, directory: &Path) -> AppResult<EmptyResponse> {
        let session = self.session(session_id)?;
        ensure_session_open(&session)?;
        if !session.capabilities.cwd_tracking {
            return Err(AppErrorDto::new(
                "terminal.cwd_tracking_unavailable",
                "当前 Shell 不支持同步工作目录",
            ));
        }
        if !session.idle.load(Ordering::Acquire) || !session.input_buffer.lock().text.is_empty() {
            return Err(AppErrorDto::new(
                "terminal.not_idle",
                "命令运行时不能切换工作目录",
            ));
        }
        let validated = profiles::validate_terminal_directory(directory)?;
        let value = validated.to_string_lossy();
        let command = match session.shell_kind {
            ShellKind::PowerShell7 | ShellKind::WindowsPowerShell => {
                format!(
                    "Set-Location -LiteralPath '{}'\r",
                    value.replace('\'', "''")
                )
            }
            ShellKind::Cmd => format!("cd /d \"{}\"\r", value.replace('"', "")),
            ShellKind::Bash => format!(
                "cd -- '{}'\r",
                value.replace('\\', "/").replace('\'', "'\\''")
            ),
            ShellKind::WslDefault => {
                let path = profiles::path_for_wsl_argument(&value)?;
                format!("cd -- '{}'\r", path.replace('\'', "'\\''"))
            }
        };
        write_to_session(&session, command.as_bytes())?;
        Ok(EmptyResponse { ok: true })
    }

    pub async fn close(&self, request: TerminalSessionRequest) -> AppResult<EmptyResponse> {
        let Some(session) = self.inner.session_if_present(&request.session_id) else {
            return Ok(EmptyResponse { ok: true });
        };
        session.begin_close();
        self.inner.registry_notify.notify_waiters();
        tokio::time::sleep(TERMINAL_CLOSE_GRACE).await;
        if !session.exited.load(Ordering::Acquire) {
            session.force_terminate();
        }
        session.release_terminal_handles();

        let permit = Arc::clone(&self.inner.lifecycle_slots)
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("terminal.shutting_down", "应用正在退出"))?;
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let deadline = Instant::now() + TERMINAL_WORKER_SHUTDOWN_TIMEOUT;
            let all_stopped = session.join_workers(deadline);
            inner.remove_session(&session.id, &session.pane_id);
            session
                .tasks
                .set_state(&session.task_id, TaskState::Cancelled);
            session.tasks.remove(&session.task_id);
            let flushed = session.dispatcher.flush(deadline);
            if !all_stopped || !flushed {
                return Err(AppErrorDto::new(
                    "terminal.shutdown_timeout",
                    "终端资源未在规定时间内完成释放",
                ));
            }
            Ok(EmptyResponse { ok: true })
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "terminal close worker failed");
            AppErrorDto::new("terminal.worker_failed", "无法完成终端清理")
        })?
    }

    pub fn shutdown(&self) {
        self.drain_for_shutdown();
    }

    pub(crate) fn drain_for_shutdown(&self) -> bool {
        if self.inner.shutting_down.swap(true, Ordering::AcqRel) {
            return false;
        }
        self.inner.lifecycle_slots.close();
        self.inner.session_slots.close();
        let start_deadline = Instant::now() + TERMINAL_START_SHUTDOWN_TIMEOUT;
        let mut drained = true;
        let sessions = {
            let mut registry = self.inner.registry.lock();
            registry.accepting = false;
            self.inner.registry_notify.notify_waiters();
            while !registry.starting_panes.is_empty() {
                let now = Instant::now();
                if now >= start_deadline {
                    tracing::error!(
                        pending_starts = registry.starting_panes.len(),
                        "terminal starts did not stop before application shutdown deadline"
                    );
                    drained = false;
                    break;
                }
                self.inner
                    .registry_changed
                    .wait_for(&mut registry, start_deadline.saturating_duration_since(now));
            }
            registry.sessions.values().cloned().collect::<Vec<_>>()
        };

        for session in &sessions {
            session.begin_close();
        }
        if sessions
            .iter()
            .any(|session| !session.exited.load(Ordering::Acquire))
        {
            thread::sleep(TERMINAL_CLOSE_GRACE);
        }
        for session in &sessions {
            if !session.exited.load(Ordering::Acquire) {
                session.force_terminate();
            }
            session.release_terminal_handles();
        }

        let worker_deadline = Instant::now() + TERMINAL_WORKER_SHUTDOWN_TIMEOUT;
        for session in sessions {
            if !session.join_workers(worker_deadline) {
                tracing::error!(
                    session_id = %session.id,
                    "terminal workers exceeded application shutdown deadline"
                );
                drained = false;
            }
            self.inner.remove_session(&session.id, &session.pane_id);
            session
                .tasks
                .set_state(&session.task_id, TaskState::Cancelled);
            session.tasks.remove(&session.task_id);
        }
        self.inner.tasks.cancel_all();
        if !self.inner.dispatcher.shutdown(worker_deadline) {
            tracing::error!("terminal event dispatcher exceeded application shutdown deadline");
            drained = false;
        }
        drained
    }

    pub fn session_directory(&self, session_id: &str) -> AppResult<TerminalDirectory> {
        let session = self.session(session_id)?;
        ensure_session_open(&session)?;
        let path = match session.cwd.read().clone() {
            Some(path) => path,
            None if session.shell_kind == ShellKind::WslDefault => {
                return Err(AppErrorDto::new(
                    "file.directory_not_ready",
                    "正在等待 WSL 上报当前目录",
                )
                .retryable());
            }
            None => std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .ok_or_else(|| AppErrorDto::new("file.directory_not_found", "终端目录不可用"))?,
        };
        Ok(TerminalDirectory {
            path,
            synchronized: session.capabilities.cwd_tracking,
            shell_kind: session.shell_kind,
        })
    }

    pub fn session_shell_kind(&self, session_id: &str) -> AppResult<ShellKind> {
        let session = self.session(session_id)?;
        ensure_session_open(&session)?;
        Ok(session.shell_kind)
    }

    fn session(&self, session_id: &str) -> AppResult<Arc<TerminalSession>> {
        self.inner
            .session_if_present(session_id)
            .ok_or_else(|| AppErrorDto::new("terminal.not_found", "终端会话不存在"))
    }
}

impl TerminalServiceInner {
    fn session_if_present(&self, session_id: &str) -> Option<Arc<TerminalSession>> {
        self.registry.lock().sessions.get(session_id).cloned()
    }

    fn remove_session(&self, session_id: &str, pane_id: &str) {
        let mut registry = self.registry.lock();
        registry.sessions.remove(session_id);
        if registry
            .pane_sessions
            .get(pane_id)
            .is_some_and(|registered| registered == session_id)
        {
            registry.pane_sessions.remove(pane_id);
        }
        self.registry_changed.notify_all();
        self.registry_notify.notify_waiters();
    }
}

impl StartReservation {
    fn commit(mut self, session: Arc<TerminalSession>) -> AppResult<()> {
        let mut registry = self.inner.registry.lock();
        registry.starting_panes.remove(&self.pane_id);
        self.active = false;
        let parent_closed = session
            .parent_cancellation
            .as_ref()
            .is_some_and(|token| token.is_cancelled());
        if !registry.accepting || self.inner.shutting_down.load(Ordering::Acquire) || parent_closed
        {
            self.inner.registry_changed.notify_all();
            self.inner.registry_notify.notify_waiters();
            return Err(if parent_closed {
                AppErrorDto::new("database.stale_connection", "数据库连接已关闭")
            } else {
                AppErrorDto::new("terminal.shutting_down", "应用正在退出，终端启动已取消")
            });
        }
        registry
            .pane_sessions
            .insert(self.pane_id.clone(), session.id.clone());
        registry.sessions.insert(session.id.clone(), session);
        self.inner.registry_changed.notify_all();
        self.inner.registry_notify.notify_waiters();
        Ok(())
    }
}

impl Drop for StartReservation {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.inner
            .registry
            .lock()
            .starting_panes
            .remove(&self.pane_id);
        self.inner.registry_changed.notify_all();
        self.inner.registry_notify.notify_waiters();
    }
}

impl StartupGate {
    fn new() -> Self {
        Self {
            state: Mutex::new(StartupState::Pending),
            changed: Condvar::new(),
        }
    }

    fn wait(&self) -> bool {
        let mut state = self.state.lock();
        while *state == StartupState::Pending {
            self.changed.wait(&mut state);
        }
        *state == StartupState::Run
    }

    fn run(&self) {
        *self.state.lock() = StartupState::Run;
        self.changed.notify_all();
    }

    fn abort(&self) {
        *self.state.lock() = StartupState::Abort;
        self.changed.notify_all();
    }
}

impl EventDispatcher {
    fn new() -> AppResult<Arc<Self>> {
        let (sender, receiver) = sync_channel(EVENT_QUEUE_CAPACITY);
        let worker = thread::Builder::new()
            .name("terminal-events".to_string())
            .spawn(move || dispatch_events(receiver))
            .app_error("terminal.worker_failed", "无法启动终端事件线程")?;
        Ok(Arc::new(Self {
            sender: Mutex::new(Some(sender)),
            worker: Mutex::new(Some(worker)),
        }))
    }

    fn send_event(
        &self,
        session: Arc<TerminalSession>,
        payload: TerminalStreamPayload,
    ) -> Result<(), ()> {
        let sender = self.sender.lock().clone().ok_or(())?;
        let cancelled = Arc::clone(&session);
        let mut message = DispatchMessage::Event { session, payload };
        loop {
            match sender.try_send(message) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Full(returned)) => {
                    if cancelled.closing.load(Ordering::Acquire) {
                        return Err(());
                    }
                    message = returned;
                    thread::park_timeout(EVENT_QUEUE_RETRY_INTERVAL);
                }
                Err(TrySendError::Disconnected(_)) => return Err(()),
            }
        }
    }

    fn flush(&self, deadline: Instant) -> bool {
        let (sender, receiver) = sync_channel(0);
        let Some(dispatcher) = self.sender.lock().clone() else {
            return false;
        };
        let mut message = DispatchMessage::Barrier(sender);
        loop {
            match dispatcher.try_send(message) {
                Ok(()) => break,
                Err(TrySendError::Full(returned)) => {
                    let now = Instant::now();
                    if now >= deadline {
                        return false;
                    }
                    message = returned;
                    thread::park_timeout(
                        EVENT_QUEUE_RETRY_INTERVAL.min(deadline.saturating_duration_since(now)),
                    );
                }
                Err(TrySendError::Disconnected(_)) => return false,
            }
        }
        receiver
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_ok()
    }

    fn shutdown(&self, deadline: Instant) -> bool {
        self.sender.lock().take();
        let Some(worker) = self.worker.lock().take() else {
            return true;
        };
        join_thread(worker, deadline, "terminal-events")
    }
}

fn dispatch_events(receiver: Receiver<DispatchMessage>) {
    while let Ok(message) = receiver.recv() {
        match message {
            DispatchMessage::Event { session, payload } => {
                if !session.channel_connected.load(Ordering::Acquire) {
                    continue;
                }
                let sequence = session
                    .sequence
                    .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                        Some(current.saturating_add(1))
                    })
                    .map_or(u32::MAX, |previous| previous.saturating_add(1));
                let event = TerminalStreamEvent {
                    task_id: session.task_id.clone(),
                    session_id: session.id.clone(),
                    sequence,
                    payload,
                };
                if session.channel.send(event).is_err()
                    && session.channel_connected.swap(false, Ordering::AcqRel)
                {
                    tracing::warn!(
                        session_id = %session.id,
                        "terminal channel disconnected; stopping its process tree"
                    );
                    session.begin_close();
                    session.force_terminate();
                }
            }
            DispatchMessage::Barrier(done) => {
                let _ = done.send(());
            }
        }
    }
}

impl TerminalSession {
    fn enqueue(self: &Arc<Self>, payload: TerminalStreamPayload) -> Result<(), ()> {
        self.dispatcher.send_event(Arc::clone(self), payload)
    }

    fn begin_close(&self) {
        if self.closing.swap(true, Ordering::AcqRel) {
            return;
        }
        self.output_flow.cancel();
        self.tasks.cancel(&self.task_id);
        *self.input_buffer.lock() = CapturedInput::default();
        let mut writer = self.writer.lock();
        if let Some(writer) = writer.as_mut() {
            let _ = writer.write_all(b"exit\r");
            let _ = writer.flush();
        }
        writer.take();
    }

    fn force_terminate(&self) {
        if self.forced.swap(true, Ordering::AcqRel) {
            return;
        }
        self.output_flow.cancel();
        self.writer.lock().take();
        self.job.terminate();
        if let Err(error) = self.killer.lock().kill() {
            tracing::warn!(%error, session_id = %self.id, "terminal kill failed");
        }
        self.master.lock().take();
    }

    fn release_terminal_handles(&self) {
        self.writer.lock().take();
        self.master.lock().take();
    }

    fn join_workers(&self, deadline: Instant) -> bool {
        let SessionWorkers { reader, waiter } = std::mem::take(&mut *self.workers.lock());
        let waiter_stopped = waiter
            .map(|worker| join_thread(worker, deadline, "terminal-wait"))
            .unwrap_or(true);
        let reader_stopped = reader
            .map(|worker| join_thread(worker, deadline, "terminal-reader"))
            .unwrap_or(true);
        waiter_stopped && reader_stopped
    }
}

fn run_terminal_reader(
    mut reader: Box<dyn Read + Send>,
    nonce: String,
    status_receiver: Receiver<ChildWaitResult>,
    session: Arc<TerminalSession>,
    service: std::sync::Weak<TerminalServiceInner>,
) {
    let read_result = read_terminal(&mut reader, nonce, &session);
    if let Err(error) = read_result {
        tracing::error!(%error, session_id = %session.id, "terminal read failed");
        if !session.closing.load(Ordering::Acquire) {
            let _ = session.enqueue(TerminalStreamPayload::Failed {
                error: AppErrorDto::new("terminal.read_failed", "终端输出读取失败"),
            });
        }
        session.begin_close();
        session.force_terminate();
    }

    let wait_result = status_receiver.recv_timeout(TERMINAL_WORKER_SHUTDOWN_TIMEOUT);
    match wait_result {
        Ok(Ok(exit_code)) => {
            if !session.closing.load(Ordering::Acquire) {
                session
                    .tasks
                    .set_state(&session.task_id, TaskState::Completed);
                let _ = session.enqueue(TerminalStreamPayload::Exited { exit_code });
            }
        }
        Ok(Err(error)) => {
            tracing::error!(%error, session_id = %session.id, "terminal child wait failed");
            if !session.closing.load(Ordering::Acquire) {
                session.tasks.set_state(&session.task_id, TaskState::Failed);
                let _ = session.enqueue(TerminalStreamPayload::Failed {
                    error: AppErrorDto::new("terminal.wait_failed", "终端进程状态读取失败"),
                });
            }
        }
        Err(error) => {
            tracing::error!(%error, session_id = %session.id, "terminal child wait timed out");
            session.force_terminate();
            if !session.closing.load(Ordering::Acquire) {
                session.tasks.set_state(&session.task_id, TaskState::Failed);
                let _ = session.enqueue(TerminalStreamPayload::Failed {
                    error: AppErrorDto::new("terminal.wait_timeout", "终端进程未按时结束"),
                });
            }
        }
    }
    session.release_terminal_handles();
    if session.closing.load(Ordering::Acquire) {
        session
            .tasks
            .set_state(&session.task_id, TaskState::Cancelled);
    }
    session.tasks.remove(&session.task_id);
    if let Some(service) = service.upgrade() {
        service.remove_session(&session.id, &session.pane_id);
    }
}

fn read_terminal(
    reader: &mut Box<dyn Read + Send>,
    nonce: String,
    session: &Arc<TerminalSession>,
) -> std::io::Result<()> {
    let mut parser = IntegrationParser::new(nonce);
    let mut buffer = vec![0_u8; PTY_READ_BUFFER_BYTES];
    loop {
        if !session.output_flow.wait_for_local_read() {
            return Ok(());
        }
        match reader.read(&mut buffer) {
            Ok(0) => {
                forward_items(parser.finish(), session);
                return Ok(());
            }
            Ok(length) => forward_items(parser.push(&buffer[..length]), session),
            Err(error) => return Err(error),
        }
    }
}

fn forward_items(items: Vec<ParsedTerminalItem>, session: &Arc<TerminalSession>) {
    for item in items {
        let payload = match item {
            ParsedTerminalItem::Output(data) => {
                session.output_flow.record_output(&data);
                TerminalStreamPayload::Output { data }
            }
            ParsedTerminalItem::Payload(payload) => {
                if let TerminalStreamPayload::ShellState { phase, cwd, .. } = &payload {
                    if let Some(cwd) = cwd {
                        *session.cwd.write() = Some(PathBuf::from(cwd));
                    }
                    if matches!(
                        phase,
                        ShellPhase::Prompt | ShellPhase::Finished | ShellPhase::CommandInput
                    ) {
                        session.idle.store(true, Ordering::Release);
                    }
                    if matches!(phase, ShellPhase::Finished) {
                        *session.input_buffer.lock() = CapturedInput::default();
                    }
                }
                payload
            }
        };
        if session.enqueue(payload).is_err() {
            session.begin_close();
            session.force_terminate();
            break;
        }
    }
}

fn configure_wsl_prompt(
    request: &StartTerminalSessionRequest,
    traits: &mut TerminalRendererTraits,
) -> bool {
    // Same legacy ConPTY boundary as xterm's Windows wrap heuristic.
    let legacy = traits
        .windows_pty
        .as_ref()
        .and_then(|pty| pty.build_number)
        .is_some_and(|build| build < 21_376);
    if !legacy || request.shell_kind != ShellKind::WslDefault || !request.separate_wsl_prompt {
        return false;
    }
    // Readline redraws the editable line itself after SIGWINCH.
    traits.reflow_cursor_line = false;
    true
}

fn local_renderer_traits() -> TerminalRendererTraits {
    #[cfg(windows)]
    let windows_pty = Some(WindowsPtyRendererTraits {
        backend: WindowsPtyBackend::Conpty,
        build_number: windows_build_number(),
    });
    #[cfg(not(windows))]
    let windows_pty = None;

    TerminalRendererTraits {
        // ConPTY redraws the active cursor after resize. Reflow the complete
        // logical line as well, including output without a trailing newline.
        reflow_cursor_line: windows_pty.is_some(),
        windows_pty,
    }
}

#[cfg(windows)]
fn windows_build_number() -> Option<u32> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;

    let current_version = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion")
        .ok()?;
    current_version
        .get_value::<String, _>("CurrentBuildNumber")
        .ok()
        .or_else(|| current_version.get_value::<String, _>("CurrentBuild").ok())
        .and_then(|value| value.parse().ok())
        .or_else(|| {
            current_version
                .get_value::<u32, _>("CurrentBuildNumber")
                .ok()
        })
        .or_else(|| current_version.get_value::<u32, _>("CurrentBuild").ok())
}

fn ensure_session_open(session: &TerminalSession) -> AppResult<()> {
    if session.closing.load(Ordering::Acquire) || session.exited.load(Ordering::Acquire) {
        return Err(AppErrorDto::new("terminal.closed", "终端会话已关闭"));
    }
    Ok(())
}

fn write_to_session(session: &TerminalSession, bytes: &[u8]) -> AppResult<()> {
    let mut writer = session.writer.lock();
    let writer = writer
        .as_mut()
        .ok_or_else(|| AppErrorDto::new("terminal.closed", "终端会话已关闭"))?;
    writer
        .write_all(bytes)
        .and_then(|_| writer.flush())
        .app_error("terminal.write_failed", "终端输入写入失败")
}

fn join_thread(worker: JoinHandle<()>, deadline: Instant, worker_name: &str) -> bool {
    while !worker.is_finished() {
        let now = Instant::now();
        if now >= deadline {
            tracing::error!(worker_name, "terminal worker did not stop before deadline");
            return false;
        }
        thread::park_timeout(
            WORKER_JOIN_CHECK_INTERVAL.min(deadline.saturating_duration_since(now)),
        );
    }
    if worker.join().is_err() {
        tracing::error!(worker_name, "terminal worker panicked while stopping");
        return false;
    }
    true
}

// Only a nonce-validated prompt can arm capture. A shell without integration
// cannot reliably distinguish a command line from input to a running program.
#[derive(Default)]
pub(crate) struct RemoteCommandCapture(Option<Mutex<CapturedInput>>);

impl RemoteCommandCapture {
    pub(crate) fn prompt(&mut self) {
        self.0 = Some(Mutex::default());
    }

    pub(crate) fn input(&mut self, data: &str) -> Option<String> {
        let buffer = self.0.as_ref()?;
        let executes = contains_execution_boundary(data);
        let command = capture_input(buffer, data, executes);
        if executes {
            self.0 = None;
        }
        command
    }
}

fn contains_execution_boundary(data: &str) -> bool {
    let bracketed = data.starts_with("\u{1b}[200~") && data.ends_with("\u{1b}[201~");
    !bracketed && (data.contains('\r') || data.contains('\n'))
}

fn capture_input(buffer: &Mutex<CapturedInput>, data: &str, executes: bool) -> Option<String> {
    let mut buffer = buffer.lock();
    if data.starts_with("\u{1b}[200~") && data.ends_with("\u{1b}[201~") {
        let content = data
            .trim_start_matches("\u{1b}[200~")
            .trim_end_matches("\u{1b}[201~")
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        append_captured(&mut buffer, &content);
        return None;
    }

    if data.starts_with('\u{1b}') {
        if !executes {
            return None;
        }
        let captured = std::mem::take(&mut *buffer);
        return (!captured.overflowed && !captured.text.is_empty()).then_some(captured.text);
    }
    let normalized = data.replace("\r\n", "\n").replace('\r', "\n");
    for character in normalized.chars() {
        match character {
            // A batched write can include a password for the program we just
            // started. Bracketed paste above is the only multiline edit.
            '\n' => break,
            '\u{8}' | '\u{7f}' => {
                if !buffer.overflowed {
                    buffer.text.pop();
                }
            }
            '\u{3}' | '\u{15}' => *buffer = CapturedInput::default(),
            character if !character.is_control() || character == '\t' => {
                let mut encoded = [0_u8; 4];
                append_captured(&mut buffer, character.encode_utf8(&mut encoded));
            }
            _ => {}
        }
    }
    if !executes {
        return None;
    }
    while buffer.text.ends_with('\n') {
        buffer.text.pop();
    }
    let captured = std::mem::take(&mut *buffer);
    (!captured.overflowed && !captured.text.is_empty()).then_some(captured.text)
}

fn append_captured(buffer: &mut CapturedInput, value: &str) {
    let remaining = MAX_CAPTURED_COMMAND_BYTES.saturating_sub(buffer.text.len());
    if value.len() <= remaining {
        buffer.text.push_str(value);
        return;
    }
    let mut end = remaining.min(value.len());
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    buffer.text.push_str(&value[..end]);
    buffer.overflowed = true;
}

fn validate_start_request(request: &StartTerminalSessionRequest) -> AppResult<()> {
    if request.pane_id.is_empty() || request.pane_id.len() > 80 {
        return Err(AppErrorDto::new(
            "terminal.pane_invalid",
            "终端窗格标识无效",
        ));
    }
    if !(2..=500).contains(&request.columns) || !(2..=300).contains(&request.rows) {
        return Err(AppErrorDto::new("terminal.size_invalid", "终端尺寸无效"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use parking_lot::Mutex;

    use super::{MAX_SESSIONS, TerminalService, capture_input, contains_execution_boundary};
    use crate::contracts::AcknowledgeTerminalOutputRequest;
    use crate::tasks::TaskRegistry;

    #[test]
    fn ssh_history_captures_only_one_command_per_confirmed_prompt() {
        let mut capture = super::RemoteCommandCapture::default();
        assert_eq!(capture.input("before integration\r"), None);
        capture.prompt();
        assert_eq!(capture.input("su"), None);
        assert_eq!(capture.input("do whoami\r").as_deref(), Some("sudo whoami"));
        assert_eq!(capture.input("private input\r"), None);
        capture.prompt();
        assert_eq!(capture.input("\x1b[A\r"), None);
        assert_eq!(capture.input("private input\r"), None);
        capture.prompt();
        assert_eq!(capture.input("pwd\r").as_deref(), Some("pwd"));
    }

    #[test]
    fn only_opted_in_legacy_wsl_uses_readline_cursor_repaint() {
        use crate::contracts::{
            ShellKind, StartTerminalSessionRequest, TerminalRendererTraits, WindowsPtyBackend,
            WindowsPtyRendererTraits,
        };

        let mut request: StartTerminalSessionRequest = serde_json::from_value(serde_json::json!({
            "paneId": "fixture", "shellKind": "wslDefault", "columns": 64, "rows": 18,
        }))
        .expect("previous clients omit the prompt option");
        assert!(!request.separate_wsl_prompt);
        for (build_number, shell, enabled, expected) in [
            (Some(19_045), ShellKind::WslDefault, false, false),
            (Some(19_045), ShellKind::Cmd, true, false),
            (Some(19_045), ShellKind::WslDefault, true, true),
            (Some(21_376), ShellKind::WslDefault, true, false),
            (None, ShellKind::WslDefault, true, false),
        ] {
            let mut traits = TerminalRendererTraits {
                windows_pty: Some(WindowsPtyRendererTraits {
                    backend: WindowsPtyBackend::Conpty,
                    build_number,
                }),
                reflow_cursor_line: true,
            };
            request.shell_kind = shell;
            request.separate_wsl_prompt = enabled;
            assert_eq!(super::configure_wsl_prompt(&request, &mut traits), expected);
            assert_eq!(traits.reflow_cursor_line, !expected);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn cancelled_database_cli_start_releases_its_lease_and_pane_without_spawning() {
        let service = TerminalService::new(TaskRegistry::default()).expect("terminal service");
        let lease = std::sync::Arc::new(());
        let cancellation = tokio_util::sync::CancellationToken::new();
        cancellation.cancel();
        let result = service
            .start_program(
                crate::contracts::StartTerminalSessionRequest {
                    database_connection_id: Some("fixture".into()),
                    database_cli_database: None,
                    pane_id: "cancelled-database-pane".into(),
                    shell_kind: crate::contracts::ShellKind::Cmd,
                    starting_directory: None,
                    separate_wsl_prompt: false,
                    terminal_asset_id: None,
                    columns: 80,
                    rows: 24,
                },
                tauri::ipc::Channel::new(|_| Ok(())),
                super::TerminalProgram {
                    resolved: super::profiles::ResolvedShell {
                        command: portable_pty::CommandBuilder::new("must-not-be-spawned.exe"),
                        capabilities: crate::contracts::ShellCapabilities {
                            command_blocks: false,
                            cwd_tracking: false,
                            exit_code: false,
                            bracketed_paste: false,
                        },
                        initial_cwd: None,
                        nonce: "fixture".into(),
                    },
                    lease: Box::new(std::sync::Arc::clone(&lease)),
                    parent_cancellation: cancellation,
                },
            )
            .await;
        assert_eq!(
            result.expect_err("cancelled parent").code,
            "database.stale_connection"
        );
        assert_eq!(std::sync::Arc::strong_count(&lease), 1);
        assert_eq!(
            service.inner.session_slots.available_permits(),
            MAX_SESSIONS
        );
        drop(
            service
                .reserve_start("cancelled-database-pane")
                .expect("pane released"),
        );
        service.shutdown();
    }

    #[test]
    fn history_stops_at_the_first_execution_in_a_batched_write() {
        let buffer = Mutex::new(super::CapturedInput::default());
        assert_eq!(
            capture_input(&buffer, "sudo whoami\rprivate input\r", true).as_deref(),
            Some("sudo whoami")
        );
        assert_eq!(
            capture_input(&buffer, "pwd\r", true).as_deref(),
            Some("pwd")
        );
    }

    #[test]
    fn captures_cmd_text_before_execution() {
        let buffer = Mutex::new(super::CapturedInput::default());
        assert_eq!(capture_input(&buffer, "\r", true), None);
        assert_eq!(capture_input(&buffer, "Get-Iten", false), None);
        assert_eq!(
            capture_input(&buffer, "\u{8}m\r", true).as_deref(),
            Some("Get-Item")
        );
    }

    #[test]
    fn interrupted_input_is_not_part_of_the_next_history_entry() {
        let buffer = Mutex::new(super::CapturedInput::default());
        assert_eq!(capture_input(&buffer, "aborted\x03", false), None);
        assert_eq!(
            capture_input(&buffer, "echo next\r", true).as_deref(),
            Some("echo next")
        );
    }

    #[test]
    fn bracketed_multiline_paste_does_not_execute() {
        let buffer = Mutex::new(super::CapturedInput::default());
        let paste = "\u{1b}[200~one\r\ntwo\n\u{1b}[201~";
        assert!(!contains_execution_boundary(paste));
        assert_eq!(capture_input(&buffer, paste, false), None);
        assert_eq!(
            capture_input(&buffer, "\r", true).as_deref(),
            Some("one\ntwo")
        );
    }

    #[test]
    fn captured_command_memory_is_bounded() {
        let buffer = Mutex::new(super::CapturedInput::default());
        let oversized = "终".repeat(super::MAX_CAPTURED_COMMAND_BYTES);
        assert_eq!(capture_input(&buffer, &oversized, false), None);
        assert!(buffer.lock().text.len() <= super::MAX_CAPTURED_COMMAND_BYTES);
        assert_eq!(capture_input(&buffer, "\r", true), None);
        assert!(buffer.lock().text.is_empty());
    }

    #[test]
    fn terminal_session_budget_is_intentionally_bounded() {
        assert_eq!(MAX_SESSIONS, 8);
    }

    #[test]
    fn late_output_acknowledgement_is_idempotent_and_invalid_counts_are_stable() {
        let service = TerminalService::new(TaskRegistry::default()).expect("terminal service");
        let late = service.acknowledge_output(AcknowledgeTerminalOutputRequest {
            session_id: "already-closed".into(),
            char_count: 5_000,
        });
        assert!(late.is_ok());
        let invalid = service
            .acknowledge_output(AcknowledgeTerminalOutputRequest {
                session_id: "already-closed".into(),
                char_count: -5_000,
            })
            .expect_err("invalid acknowledgement must be rejected");
        assert_eq!(invalid.code, "terminal.ack_invalid");
        service.shutdown();
    }

    #[test]
    fn terminal_registry_rejects_duplicate_panes_and_excess_sessions() {
        let service = TerminalService::new(TaskRegistry::default()).expect("terminal service");
        let first = service.reserve_start("pane-1").expect("first reservation");
        let duplicate = match service.reserve_start("pane-1") {
            Ok(_) => panic!("duplicate pane must be rejected"),
            Err(error) => error,
        };
        assert_eq!(duplicate.code, "terminal.pane_busy");
        drop(first);

        let reservations = (0..MAX_SESSIONS)
            .map(|index| {
                service
                    .reserve_start(&format!("pane-{index}"))
                    .expect("reservation within budget")
            })
            .collect::<Vec<_>>();
        let over_budget = match service.reserve_start("pane-over-budget") {
            Ok(_) => panic!("session budget must be enforced"),
            Err(error) => error,
        };
        assert_eq!(over_budget.code, "terminal.session_limit");
        drop(reservations);
        service.shutdown();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn pane_remount_waits_for_the_previous_start_reservation() {
        let service = TerminalService::new(TaskRegistry::default()).expect("terminal service");
        let first = service
            .reserve_start("pane-remount")
            .expect("first reservation");
        let waiting_service = service.clone();
        let replacement = tokio::spawn(async move {
            waiting_service
                .wait_for_start_reservation("pane-remount")
                .await
        });

        tokio::task::yield_now().await;
        assert!(!replacement.is_finished());
        drop(first);

        let replacement = tokio::time::timeout(Duration::from_secs(1), replacement)
            .await
            .expect("replacement wait should be bounded")
            .expect("replacement task should complete")
            .expect("replacement should reserve the released pane");
        drop(replacement);
        service.shutdown();
    }
}
