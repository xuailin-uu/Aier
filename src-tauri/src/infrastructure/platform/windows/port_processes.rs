use crate::error::{AppErrorDto, AppResult};
use crate::modules::port_processes::model::SourceCollection;

#[cfg(windows)]
mod implementation {
    use std::collections::{HashMap, HashSet};
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::net::{Ipv4Addr, Ipv6Addr};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WAIT_TIMEOUT, WPARAM};
    use windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP_STATE_LISTEN, MIB_TCP6ROW_OWNER_PID,
        MIB_TCPROW_OWNER_PID, MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
        UDP_TABLE_OWNER_PID,
    };
    use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        IsProcessCritical, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
        WaitForSingleObject,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, PostMessageW, SW_SHOWNORMAL, WM_CLOSE,
    };
    use windows::core::{BOOL, PCWSTR, PWSTR};

    use super::{AppErrorDto, AppResult, SourceCollection};
    use crate::modules::port_processes::domain::{SystemSourceKind, TransportProtocol};
    use crate::modules::port_processes::model::{ListenerRecord, ProcessRecord};

    const MAX_PROCESSES: usize = 16_384;
    const MAX_LISTENERS: usize = 4_096;
    const MAX_COMMAND_BYTES: usize = 8 * 1024;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    pub fn collect_windows() -> AppResult<SourceCollection> {
        let refresh = ProcessRefreshKind::nothing()
            .with_cmd(UpdateKind::Always)
            .with_cwd(UpdateKind::Always)
            .with_exe(UpdateKind::Always)
            .without_tasks();
        let system = System::new_with_specifics(RefreshKind::nothing().with_processes(refresh));
        let mut processes = Vec::with_capacity(system.processes().len().min(MAX_PROCESSES));
        let mut truncated = false;
        let window_pids = top_level_window_pids();

        for process in system.processes().values() {
            if processes.len() >= MAX_PROCESSES {
                truncated = true;
                break;
            }
            let pid = process.pid().as_u32();
            let command = truncate(
                process
                    .cmd()
                    .iter()
                    .map(|part| part.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            let executable_path = process
                .exe()
                .map(path_string)
                .or_else(|| limited_executable_path(pid));
            let project_path = process.cwd().map(path_string);
            let project_path_source = project_path.as_ref().map(|_| "进程工作目录".to_string());
            let access_limited = command.is_empty() && project_path.is_none() && pid > 4;
            processes.push(ProcessRecord {
                key: format!("windows:{pid}"),
                source_kind: SystemSourceKind::Windows,
                source_label: "Windows".to_string(),
                fingerprint: format!("windows:{pid}:{}", process.start_time()),
                pid: Some(pid),
                parent_pid: process.parent().map(Pid::as_u32),
                container_id: None,
                name: process.name().to_string_lossy().into_owned(),
                command: (!command.is_empty()).then_some(command),
                executable_path,
                project_path,
                project_path_source,
                access_limited,
                has_top_level_window: window_pids.contains(&pid),
            });
        }

        let mut listeners = Vec::new();
        truncated |= collect_tcp_v4(&mut listeners)?;
        truncated |= collect_tcp_v6(&mut listeners)?;
        truncated |= collect_udp_v4(&mut listeners)?;
        truncated |= collect_udp_v6(&mut listeners)?;
        if listeners.len() > MAX_LISTENERS {
            listeners.truncate(MAX_LISTENERS);
            truncated = true;
        }

        Ok(SourceCollection {
            processes,
            listeners,
            truncated,
        })
    }

    pub fn request_close(pid: u32, fingerprint: &str) -> AppResult<()> {
        validate_target(pid, fingerprint)?;
        let mut context = WindowContext {
            pid,
            found: false,
            close: true,
        };
        // SAFETY: context remains alive for the synchronous EnumWindows call.
        unsafe {
            EnumWindows(
                Some(enum_window),
                LPARAM(std::ptr::from_mut(&mut context) as isize),
            )
        }
        .map_err(|error| {
            tracing::warn!(%error, pid, "failed to enumerate process windows");
            AppErrorDto::new("system.graceful_stop_failed", "无法向进程窗口发送关闭请求")
        })?;
        if !context.found {
            return Err(AppErrorDto::new(
                "system.graceful_unsupported",
                "该 Windows 进程没有可安全关闭的顶层窗口",
            ));
        }
        Ok(())
    }

    pub fn descendant_count(pid: u32) -> u32 {
        process_tree(pid)
            .map(|tree| tree.len().saturating_sub(1) as u32)
            .unwrap_or(0)
    }

    pub fn terminate(pid: u32, fingerprint: &str, tree: bool) -> AppResult<()> {
        validate_target(pid, fingerprint)?;
        let mut targets = if tree { process_tree(pid)? } else { vec![pid] };
        targets.reverse();
        for target in targets {
            terminate_one(target)?;
        }
        Ok(())
    }

    pub fn open_url(url: &str) -> AppResult<()> {
        let wide = std::ffi::OsStr::new(url)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let operation = windows::core::w!("open");
        // SAFETY: the URL is NUL terminated and validated against the service cache by the caller.
        let result = unsafe {
            ShellExecuteW(
                None,
                operation,
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if result.0 as isize <= 32 {
            return Err(AppErrorDto::new(
                "system.open_failed",
                "无法使用默认浏览器打开本地服务",
            ));
        }
        Ok(())
    }

    fn collect_tcp_v4(output: &mut Vec<ListenerRecord>) -> AppResult<bool> {
        let buffer = tcp_table(AF_INET.0.into())?;
        let (rows, truncated) = rows::<MIB_TCPROW_OWNER_PID>(&buffer)?;
        for row in rows {
            if row.dwState != MIB_TCP_STATE_LISTEN.0 as u32 {
                continue;
            }
            output.push(listener(
                row.dwOwningPid,
                TransportProtocol::Tcp,
                network_port(row.dwLocalPort),
                Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).to_string(),
            ));
        }
        Ok(truncated)
    }

    fn collect_tcp_v6(output: &mut Vec<ListenerRecord>) -> AppResult<bool> {
        let buffer = tcp_table(AF_INET6.0.into())?;
        let (rows, truncated) = rows::<MIB_TCP6ROW_OWNER_PID>(&buffer)?;
        for row in rows {
            if row.dwState != MIB_TCP_STATE_LISTEN.0 as u32 {
                continue;
            }
            output.push(listener(
                row.dwOwningPid,
                TransportProtocol::Tcp,
                network_port(row.dwLocalPort),
                Ipv6Addr::from(row.ucLocalAddr).to_string(),
            ));
        }
        Ok(truncated)
    }

    fn collect_udp_v4(output: &mut Vec<ListenerRecord>) -> AppResult<bool> {
        let buffer = udp_table(AF_INET.0.into())?;
        let (rows, truncated) = rows::<MIB_UDPROW_OWNER_PID>(&buffer)?;
        for row in rows {
            output.push(listener(
                row.dwOwningPid,
                TransportProtocol::Udp,
                network_port(row.dwLocalPort),
                Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).to_string(),
            ));
        }
        Ok(truncated)
    }

    fn collect_udp_v6(output: &mut Vec<ListenerRecord>) -> AppResult<bool> {
        let buffer = udp_table(AF_INET6.0.into())?;
        let (rows, truncated) = rows::<MIB_UDP6ROW_OWNER_PID>(&buffer)?;
        for row in rows {
            output.push(listener(
                row.dwOwningPid,
                TransportProtocol::Udp,
                network_port(row.dwLocalPort),
                Ipv6Addr::from(row.ucLocalAddr).to_string(),
            ));
        }
        Ok(truncated)
    }

    fn tcp_table(family: u32) -> AppResult<Vec<u8>> {
        table_buffer(|buffer, size| {
            // SAFETY: table_buffer provides a valid optional buffer and size pointer.
            unsafe { GetExtendedTcpTable(buffer, size, true, family, TCP_TABLE_OWNER_PID_ALL, 0) }
        })
    }

    fn udp_table(family: u32) -> AppResult<Vec<u8>> {
        table_buffer(|buffer, size| {
            // SAFETY: table_buffer provides a valid optional buffer and size pointer.
            unsafe { GetExtendedUdpTable(buffer, size, true, family, UDP_TABLE_OWNER_PID, 0) }
        })
    }

    fn table_buffer(call: impl Fn(Option<*mut c_void>, *mut u32) -> u32) -> AppResult<Vec<u8>> {
        let mut size = 0u32;
        let first = call(None, &mut size);
        if first != ERROR_INSUFFICIENT_BUFFER || size < size_of::<u32>() as u32 {
            return Err(AppErrorDto::new(
                "system.port_scan_failed",
                "无法确定 Windows 端口表大小",
            ));
        }
        let mut buffer = vec![0u8; size as usize];
        let result = call(Some(buffer.as_mut_ptr().cast()), &mut size);
        if result != 0 {
            tracing::warn!(windows_error = result, "failed to read Windows port table");
            return Err(AppErrorDto::new(
                "system.port_scan_failed",
                "无法读取 Windows 端口表",
            ));
        }
        buffer.truncate(size as usize);
        Ok(buffer)
    }

    fn rows<T: Copy>(buffer: &[u8]) -> AppResult<(Vec<T>, bool)> {
        if buffer.len() < size_of::<u32>() {
            return Err(AppErrorDto::new(
                "system.port_scan_failed",
                "Windows 端口表数据不完整",
            ));
        }
        let count = u32::from_ne_bytes(buffer[..4].try_into().unwrap_or_default()) as usize;
        let required = size_of::<u32>().saturating_add(count.saturating_mul(size_of::<T>()));
        if required > buffer.len() {
            return Err(AppErrorDto::new(
                "system.port_scan_failed",
                "Windows 端口表数据无效",
            ));
        }
        let retained = count.min(MAX_LISTENERS);
        let mut result = Vec::with_capacity(retained);
        for index in 0..retained {
            let offset = size_of::<u32>() + index * size_of::<T>();
            // SAFETY: bounds were validated above; rows may be unaligned after the count field.
            result
                .push(unsafe { std::ptr::read_unaligned(buffer.as_ptr().add(offset).cast::<T>()) });
        }
        Ok((result, retained < count))
    }

    fn listener(
        pid: u32,
        protocol: TransportProtocol,
        port: u16,
        bind_address: String,
    ) -> ListenerRecord {
        ListenerRecord {
            owner_key: format!("windows:{pid}"),
            protocol,
            port,
            bind_address,
            forwarded: false,
        }
    }

    fn network_port(value: u32) -> u16 {
        u16::from_be(value as u16)
    }

    fn truncate(mut value: String) -> String {
        if value.len() <= MAX_COMMAND_BYTES {
            return value;
        }
        let mut boundary = MAX_COMMAND_BYTES;
        while !value.is_char_boundary(boundary) {
            boundary -= 1;
        }
        value.truncate(boundary);
        value
    }

    fn path_string(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    fn limited_executable_path(pid: u32) -> Option<String> {
        // PROCESS_QUERY_LIMITED_INFORMATION is intentionally used so elevated-but-not-protected
        // processes can still expose their image path to a standard-user application.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let mut buffer = vec![0u16; 32_768];
        let mut length = buffer.len() as u32;
        // SAFETY: handle is valid, buffer is writable for `length` UTF-16 code units, and the
        // function updates length before this allocation is released.
        let result = unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut length,
            )
        };
        // SAFETY: handle is owned by this function and is no longer used.
        let _ = unsafe { CloseHandle(handle) };
        if let Err(error) = result {
            tracing::debug!(%error, pid, "limited process image query was denied");
            return None;
        }
        buffer.truncate(length as usize);
        let value = String::from_utf16_lossy(&buffer);
        (!value.is_empty()).then_some(value)
    }

    pub fn validate_target(pid: u32, fingerprint: &str) -> AppResult<()> {
        if pid <= 4 || pid == std::process::id() {
            return Err(AppErrorDto::new(
                "system.protected_process",
                "禁止结束系统关键进程或本应用",
            ));
        }
        let refresh = ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .without_tasks();
        let mut system = System::new();
        let target = Pid::from_u32(pid);
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&[target]), true, refresh);
        let process = system
            .process(target)
            .ok_or_else(|| AppErrorDto::new("system.target_stale", "目标进程已经结束"))?;
        let current = format!("windows:{pid}:{}", process.start_time());
        if current != fingerprint {
            return Err(AppErrorDto::new(
                "system.target_stale",
                "PID 已被其他进程复用，请刷新后重试",
            ));
        }
        Ok(())
    }

    fn top_level_window_pids() -> HashSet<u32> {
        let mut pids = HashSet::new();
        // SAFETY: pids remains alive for the synchronous EnumWindows call.
        let result = unsafe {
            EnumWindows(
                Some(collect_window_pid),
                LPARAM(std::ptr::from_mut(&mut pids) as isize),
            )
        };
        if let Err(error) = result {
            tracing::debug!(%error, "failed to enumerate top-level windows");
        }
        pids
    }

    fn terminate_one(pid: u32) -> AppResult<()> {
        // SAFETY: access is limited to query, terminate and bounded wait for the selected PID.
        let handle = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
        }
        .map_err(|error| {
            tracing::warn!(%error, pid, "failed to open process for termination");
            AppErrorDto::new("system.access_denied", "没有权限结束该进程")
        })?;
        let mut critical = BOOL::default();
        // SAFETY: handle is valid and critical points to writable memory.
        let critical_result = unsafe { IsProcessCritical(handle, &mut critical) };
        if critical_result.is_err() {
            // SAFETY: handle is owned by this function.
            let _ = unsafe { CloseHandle(handle) };
            return Err(AppErrorDto::new(
                "system.access_denied",
                "无法确认该进程是否为 Windows 关键进程",
            ));
        }
        if critical.as_bool() {
            // SAFETY: handle is owned by this function.
            let _ = unsafe { CloseHandle(handle) };
            return Err(AppErrorDto::new(
                "system.protected_process",
                "禁止结束 Windows 关键进程",
            ));
        }
        // SAFETY: handle was opened with PROCESS_TERMINATE.
        let termination = unsafe { TerminateProcess(handle, 1) };
        if let Err(error) = termination {
            // SAFETY: handle is owned by this function.
            let _ = unsafe { CloseHandle(handle) };
            tracing::warn!(%error, pid, "failed to terminate process");
            return Err(AppErrorDto::new("system.stop_failed", "无法结束进程"));
        }
        // SAFETY: waiting on the owned process handle is bounded to two seconds.
        let wait = unsafe { WaitForSingleObject(handle, 2_000) };
        // SAFETY: handle is owned by this function.
        let _ = unsafe { CloseHandle(handle) };
        if wait == WAIT_TIMEOUT {
            return Err(AppErrorDto::new(
                "system.stop_timeout",
                "进程未在两秒内结束",
            ));
        }
        Ok(())
    }

    fn process_tree(root: u32) -> AppResult<Vec<u32>> {
        // SAFETY: the returned snapshot handle is closed before returning.
        let snapshot =
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(|error| {
                tracing::warn!(%error, "failed to snapshot process tree");
                AppErrorDto::new("system.process_tree_failed", "无法读取进程树")
            })?;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        // SAFETY: snapshot is valid and entry has the required size.
        if unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok() {
            loop {
                children
                    .entry(entry.th32ParentProcessID)
                    .or_default()
                    .push(entry.th32ProcessID);
                // SAFETY: snapshot and entry remain valid for enumeration.
                if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                    break;
                }
            }
        }
        // SAFETY: snapshot is owned by this function.
        let _ = unsafe { CloseHandle(snapshot) };

        let mut result = Vec::new();
        let mut stack = vec![root];
        let mut seen = HashSet::new();
        while let Some(pid) = stack.pop() {
            if !seen.insert(pid) || seen.len() > MAX_PROCESSES {
                continue;
            }
            result.push(pid);
            if let Some(items) = children.get(&pid) {
                stack.extend(items.iter().copied());
            }
        }
        Ok(result)
    }

    struct WindowContext {
        pid: u32,
        found: bool,
        close: bool,
    }

    unsafe extern "system" fn enum_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is created from a live WindowContext in the synchronous caller.
        let context = unsafe { &mut *(lparam.0 as *mut WindowContext) };
        let mut window_pid = 0u32;
        // SAFETY: hwnd originates from EnumWindows and window_pid is writable.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut window_pid)) };
        if window_pid == context.pid {
            context.found = true;
            if context.close {
                // SAFETY: posting WM_CLOSE does not retain pointers from this callback.
                let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
        }
        BOOL(1)
    }

    unsafe extern "system" fn collect_window_pid(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is created from a live HashSet in the synchronous caller.
        let pids = unsafe { &mut *(lparam.0 as *mut HashSet<u32>) };
        let mut pid = 0u32;
        // SAFETY: hwnd originates from EnumWindows and pid is writable.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != 0 {
            pids.insert(pid);
        }
        BOOL(1)
    }
}

#[cfg(windows)]
pub use implementation::*;

#[cfg(not(windows))]
pub fn collect_windows() -> AppResult<SourceCollection> {
    Err(AppErrorDto::new(
        "platform.windows_required",
        "端口与进程功能仅支持 Windows",
    ))
}

#[cfg(not(windows))]
pub fn request_close(_pid: u32, _fingerprint: &str) -> AppResult<()> {
    Err(AppErrorDto::new(
        "platform.windows_required",
        "端口与进程功能仅支持 Windows",
    ))
}

#[cfg(not(windows))]
pub fn descendant_count(_pid: u32) -> u32 {
    0
}

#[cfg(not(windows))]
pub fn terminate(_pid: u32, _fingerprint: &str, _tree: bool) -> AppResult<()> {
    Err(AppErrorDto::new(
        "platform.windows_required",
        "端口与进程功能仅支持 Windows",
    ))
}

#[cfg(not(windows))]
pub fn validate_target(_pid: u32, _fingerprint: &str) -> AppResult<()> {
    Err(AppErrorDto::new(
        "platform.windows_required",
        "端口与进程功能仅支持 Windows",
    ))
}

#[cfg(not(windows))]
pub fn open_url(_url: &str) -> AppResult<()> {
    Err(AppErrorDto::new(
        "platform.windows_required",
        "端口与进程功能仅支持 Windows",
    ))
}
