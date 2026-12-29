//! One interactive restart of the installed executable. No persisted flag,
//! shell command, working directory or arguments supplied by the WebView.
use crate::error::{AppErrorDto, AppResult};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use uuid::Uuid;
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0},
        System::Threading::{
            CreateEventW, EVENT_MODIFY_STATE, OpenEventW, OpenProcess, PROCESS_SYNCHRONIZE,
            SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
        },
        UI::{
            Shell::{
                IsUserAnAdmin, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
                ShellExecuteExW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HRESULT, HSTRING, PCWSTR},
};

const FLAG: &str = "--aier-admin-restart";
// Only the native handshake is timed. The UAC prompt itself has no app timer.
const HANDSHAKE_MS: u32 = 15_000;

pub(crate) fn is_administrator() -> bool {
    // SAFETY: queries enabled Administrators membership for the calling token.
    unsafe { IsUserAnAdmin().as_bool() }
}

fn name(id: Uuid) -> HSTRING {
    HSTRING::from(format!(r"Local\Aier.Restart.{id}"))
}

fn failed() -> AppErrorDto {
    AppErrorDto::new(
        "app.admin_restart_failed",
        "无法以管理员身份重启 Aier，当前窗口仍然保留。",
    )
    .retryable()
}

pub(crate) struct Restart {
    proceed: OwnedHandle,
    child: OwnedHandle,
}
impl Restart {
    pub(crate) fn commit(self) -> bool {
        // SAFETY: both handles are owned until after the signal.
        unsafe {
            WaitForSingleObject(HANDLE(self.child.as_raw_handle()), 0)
                == windows::Win32::Foundation::WAIT_TIMEOUT
                && SetEvent(HANDLE(self.proceed.as_raw_handle())).is_ok()
        }
    }
}

pub(crate) fn launch() -> AppResult<Restart> {
    if is_administrator() {
        return Err(AppErrorDto::new(
            "app.already_administrator",
            "Aier 已在管理员模式下运行。",
        ));
    }
    let ready_id = Uuid::new_v4();
    let proceed_id = Uuid::new_v4();
    let exe = std::env::current_exe().map_err(|_| failed())?;
    let exe = HSTRING::from(exe.as_os_str());
    let args = HSTRING::from(format!(
        "{FLAG} {} {ready_id} {proceed_id}",
        std::process::id()
    ));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: windows::core::w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: fresh, non-inherited local events, default process ACL. Each
    // returned handle is transferred exactly once. Buffers outlive ShellExecute.
    unsafe {
        let ready = OwnedHandle::from_raw_handle(
            CreateEventW(None, true, false, &name(ready_id))
                .map_err(|_| failed())?
                .0,
        );
        let proceed = OwnedHandle::from_raw_handle(
            CreateEventW(None, true, false, &name(proceed_id))
                .map_err(|_| failed())?
                .0,
        );
        ShellExecuteExW(&mut info).map_err(|e| {
            if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                AppErrorDto::new(
                    "app.admin_cancelled",
                    "已取消管理员授权，Aier 将继续以普通权限运行。",
                )
            } else {
                failed()
            }
        })?;
        if info.hProcess.is_invalid() {
            return Err(failed());
        }
        let child = OwnedHandle::from_raw_handle(info.hProcess.0);
        if WaitForMultipleObjects(
            &[HANDLE(ready.as_raw_handle()), info.hProcess],
            false,
            HANDSHAKE_MS,
        ) != WAIT_OBJECT_0
        {
            return Err(failed());
        }
        Ok(Restart { proceed, child })
    }
}

fn join_parent(pid: u32, ready: Uuid, proceed: Uuid, timeout: u32) -> windows::core::Result<bool> {
    // SAFETY: only synchronization access to the old process. No application
    // storage or WebView may open until that exact process has terminated.
    unsafe {
        let owner = OwnedHandle::from_raw_handle(OpenProcess(PROCESS_SYNCHRONIZE, false, pid)?.0);
        let ready =
            OwnedHandle::from_raw_handle(OpenEventW(EVENT_MODIFY_STATE, false, &name(ready))?.0);
        let proceed = OwnedHandle::from_raw_handle(
            OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, &name(proceed))?.0,
        );
        SetEvent(HANDLE(ready.as_raw_handle()))?;
        let process = HANDLE(owner.as_raw_handle());
        Ok(
            WaitForMultipleObjects(&[HANDLE(proceed.as_raw_handle()), process], false, timeout)
                == WAIT_OBJECT_0
                && WaitForSingleObject(process, timeout) == WAIT_OBJECT_0,
        )
    }
}

pub(crate) fn wait_for_restart() -> Option<bool> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.as_os_str() != FLAG {
        return None;
    }
    let parse = || -> Option<(u32, Uuid, Uuid)> {
        let mut rest = std::env::args_os().skip(2);
        let pid = rest.next()?.to_str()?.parse().ok()?;
        let ready = rest.next()?.to_str()?.parse().ok()?;
        let proceed = rest.next()?.to_str()?.parse().ok()?;
        (rest.next().is_none() && ready != proceed && pid != std::process::id())
            .then_some((pid, ready, proceed))
    };
    Some(
        is_administrator()
            && parse().is_some_and(|(pid, ready, proceed)| {
                join_parent(pid, ready, proceed, HANDSHAKE_MS).unwrap_or(false)
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::windows::process::CommandExt, process::Command};

    #[test]
    fn restart_waits_for_commit_and_process_exit() {
        const CHILD: &str = "AIER_RESTART_TEST_OWNER";
        if std::env::var_os(CHILD).is_some() {
            std::thread::sleep(std::time::Duration::from_millis(150));
            return;
        }
        let mut owner = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, "1")
            .creation_flags(0x08000000)
            .spawn()
            .unwrap();
        let ready = Uuid::new_v4();
        let proceed = Uuid::new_v4();
        // SAFETY: test owns both events until the handshake completes.
        let event = |id| unsafe {
            OwnedHandle::from_raw_handle(CreateEventW(None, true, false, &name(id)).unwrap().0)
        };
        let first = event(ready);
        let second = event(proceed);
        assert!(!join_parent(owner.id(), ready, proceed, 0).unwrap());
        // SAFETY: both handles are still live.
        unsafe {
            assert_eq!(
                WaitForSingleObject(HANDLE(first.as_raw_handle()), 0),
                WAIT_OBJECT_0
            );
            SetEvent(HANDLE(second.as_raw_handle())).unwrap();
        }
        assert!(join_parent(owner.id(), ready, proceed, HANDSHAKE_MS).unwrap());
        assert!(owner.try_wait().unwrap().unwrap().success());
    }

    #[test]
    fn unavailable_restart_owner_is_rejected() {
        assert!(join_parent(0, Uuid::new_v4(), Uuid::new_v4(), 0).is_err());
    }
}
