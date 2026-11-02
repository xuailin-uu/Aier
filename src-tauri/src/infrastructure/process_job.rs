use crate::error::{AppErrorDto, AppResult};

#[cfg(windows)]
mod platform {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
        JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_JOB_MEMORY,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation,
        JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
        TerminateJobObject,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };
    use windows::core::PCWSTR;

    use super::{AppErrorDto, AppResult};

    pub struct ProcessJob(HANDLE);

    // HANDLE is an owned kernel handle. Access is limited to thread-safe Win32 functions and Drop.
    unsafe impl Send for ProcessJob {}
    // The handle is immutable after construction; termination may safely race with Drop/process exit.
    unsafe impl Sync for ProcessJob {}

    impl ProcessJob {
        pub fn attach(process_id: Option<u32>) -> AppResult<Self> {
            Self::attach_with_budget(process_id, None)
        }

        /// A private job can optionally prohibit descendants and bound committed memory.
        pub fn attach_with_budget(
            process_id: Option<u32>,
            memory_bytes: Option<usize>,
        ) -> AppResult<Self> {
            Self::attach_with_process_budget(process_id, memory_bytes.map(|bytes| (1, bytes)))
        }

        pub fn attach_with_process_budget(
            process_id: Option<u32>,
            budget: Option<(u32, usize)>,
        ) -> AppResult<Self> {
            let process_id = process_id.ok_or_else(|| {
                AppErrorDto::new("terminal.process_id_unavailable", "无法获取 Shell 进程标识")
            })?;
            // SAFETY: null security/name parameters request a private job with default security.
            let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(|error| {
                tracing::error!(%error, "failed to create terminal job object");
                AppErrorDto::new("terminal.job_failed", "无法创建终端进程作业")
            })?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if let Some((processes, memory_bytes)) = budget {
                limits.BasicLimitInformation.LimitFlags |=
                    JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_JOB_MEMORY;
                limits.BasicLimitInformation.ActiveProcessLimit = processes;
                limits.JobMemoryLimit = memory_bytes;
            }
            let size = u32::try_from(std::mem::size_of_val(&limits))
                .map_err(|_| AppErrorDto::new("terminal.job_failed", "终端进程作业配置无效"))?;
            // SAFETY: job is valid and limits points to a correctly-sized structure for this class.
            if let Err(error) = unsafe {
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    std::ptr::from_ref(&limits).cast(),
                    size,
                )
            } {
                // SAFETY: job was returned by CreateJobObjectW and is owned here.
                let _ = unsafe { CloseHandle(job) };
                tracing::error!(%error, "failed to configure terminal job object");
                return Err(AppErrorDto::new(
                    "terminal.job_failed",
                    "无法配置终端进程作业",
                ));
            }
            // SAFETY: the access mask is limited to assignment/query/termination for the known child PID.
            let process = match unsafe {
                OpenProcess(
                    PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    process_id,
                )
            } {
                Ok(process) => process,
                Err(error) => {
                    // SAFETY: job is owned here.
                    let _ = unsafe { CloseHandle(job) };
                    tracing::error!(%error, process_id, "failed to open terminal process for job");
                    return Err(AppErrorDto::new(
                        "terminal.job_failed",
                        "无法保护终端子进程树",
                    ));
                }
            };
            // SAFETY: both handles are valid; the process handle has PROCESS_SET_QUOTA access.
            let assignment = unsafe { AssignProcessToJobObject(job, process) };
            // SAFETY: process is a temporary owned handle returned by OpenProcess.
            let _ = unsafe { CloseHandle(process) };
            if let Err(error) = assignment {
                // SAFETY: job is owned here.
                let _ = unsafe { CloseHandle(job) };
                tracing::error!(%error, process_id, "failed to assign terminal process to job");
                return Err(AppErrorDto::new(
                    "terminal.job_failed",
                    "无法将 Shell 加入受控进程作业",
                ));
            }
            Ok(Self(job))
        }

        pub fn terminate(&self) {
            // SAFETY: the job handle remains valid for the lifetime of self.
            if let Err(error) = unsafe { TerminateJobObject(self.0, 1) } {
                tracing::warn!(%error, "failed to terminate terminal job object");
            }
        }

        /// Called on a bounded blocking worker; successful cancellation means an empty job.
        pub fn terminate_and_wait(&self, timeout: std::time::Duration) -> AppResult<()> {
            self.terminate();
            let deadline = std::time::Instant::now() + timeout;
            loop {
                let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
                // SAFETY: self owns a live job; accounting matches the requested information class.
                unsafe {
                    QueryInformationJobObject(
                        Some(self.0),
                        JobObjectBasicAccountingInformation,
                        std::ptr::from_mut(&mut accounting).cast(),
                        std::mem::size_of_val(&accounting) as u32,
                        None,
                    )
                }
                .map_err(|_| {
                    AppErrorDto::new("process.cleanup_failed", "无法确认后台进程资源已释放")
                })?;
                if accounting.ActiveProcesses == 0 {
                    return Ok(());
                }
                if std::time::Instant::now() >= deadline {
                    return Err(AppErrorDto::new(
                        "process.cleanup_timeout",
                        "后台进程资源释放超时",
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        pub fn contains(&self, process_id: u32) -> bool {
            // SAFETY: the access mask is query-only and the temporary process handle is closed.
            let Ok(process) =
                (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) })
            else {
                return false;
            };
            let mut result = windows::core::BOOL::default();
            // SAFETY: both handles are valid and result points to writable memory.
            let query = unsafe { IsProcessInJob(process, Some(self.0), &mut result) };
            // SAFETY: process is the temporary handle opened above.
            let _ = unsafe { CloseHandle(process) };
            query.is_ok() && result.as_bool()
        }
    }

    impl Drop for ProcessJob {
        fn drop(&mut self) {
            // SAFETY: self owns this handle and closes it exactly once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::{AppErrorDto, AppResult};

    pub struct ProcessJob;

    impl ProcessJob {
        pub fn attach(_process_id: Option<u32>) -> AppResult<Self> {
            Err(AppErrorDto::new(
                "platform.windows_required",
                "终端进程作业仅支持 Windows",
            ))
        }

        pub fn attach_with_budget(
            _process_id: Option<u32>,
            _memory_bytes: Option<usize>,
        ) -> AppResult<Self> {
            Err(AppErrorDto::new(
                "platform.windows_required",
                "进程作业仅支持 Windows",
            ))
        }

        pub fn attach_with_process_budget(
            _process_id: Option<u32>,
            _budget: Option<(u32, usize)>,
        ) -> AppResult<Self> {
            Err(AppErrorDto::new(
                "platform.windows_required",
                "进程作业仅支持 Windows",
            ))
        }

        pub fn terminate(&self) {}

        pub fn terminate_and_wait(&self, _timeout: std::time::Duration) -> AppResult<()> {
            Ok(())
        }

        pub fn contains(&self, _process_id: u32) -> bool {
            false
        }
    }
}

pub use platform::ProcessJob;

/// Resume the initial thread only after a CREATE_SUSPENDED child has joined
/// its private Job. This avoids an unprotected process-tree creation window.
/// Call on the application's bounded blocking pool; never with an arbitrary PID.
#[cfg(windows)]
pub(crate) fn resume_suspended_child(process_id: u32) -> AppResult<()> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows::Win32::{
        Foundation::HANDLE,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                Thread32Next,
            },
            Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
        },
    };
    let failure = || AppErrorDto::new("process.resume_failed", "无法启动受控子进程");
    // SAFETY: the returned snapshot is exclusively owned and closed once.
    let snapshot =
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.map_err(|_| failure())?;
    let _snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot.0) };
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut found = None;
    // No retry loop: a freshly suspended process has a single initial thread.
    // If instrumentation adds more, fail closed rather than resuming an unknown one.
    let mut valid = unsafe { Thread32First(snapshot, &mut entry) }.is_ok();
    let mut examined = 0;
    while valid {
        examined += 1;
        if examined > 65_536 {
            return Err(failure());
        }
        if entry.th32OwnerProcessID == process_id && found.replace(entry.th32ThreadID).is_some() {
            return Err(failure());
        }
        // SAFETY: snapshot remains live and entry has the documented size.
        valid = unsafe { Thread32Next(snapshot, &mut entry) }.is_ok();
    }
    let thread_id = found.ok_or_else(failure)?;
    // SAFETY: the PID belongs to a held Child; no user code has run. Open only
    // suspension rights and hold the returned thread handle through this call.
    let thread =
        unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, thread_id) }.map_err(|_| failure())?;
    let _thread = unsafe { OwnedHandle::from_raw_handle(thread.0) };
    if unsafe { ResumeThread(HANDLE(thread.0)) } == u32::MAX {
        return Err(failure());
    }
    Ok(())
}
