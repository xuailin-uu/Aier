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

    use super::super::process_metrics::{self, GpuQuery, TcpUsage};
    use base64::Engine as _;
    use sysinfo::{Pid, ProcessRefreshKind, RefreshKind, System, UpdateKind};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_INVALID_PARAMETER, HWND, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, HGDIOBJ, SelectObject,
    };
    use windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_LISTEN,
        MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID,
        TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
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
    use windows::Win32::UI::Shell::{ExtractIconExW, ShellExecuteW};
    use windows::Win32::UI::WindowsAndMessaging::{
        DI_NORMAL, DestroyIcon, DrawIconEx, EnumWindows, GetWindowThreadProcessId, HICON,
        PostMessageW, SW_SHOWNORMAL, WM_CLOSE,
    };
    use windows::core::{BOOL, PCWSTR, PWSTR};

    use super::{AppErrorDto, AppResult, SourceCollection};
    use crate::modules::port_processes::domain::{
        ProcessUsage, SystemSourceKind, TransportProtocol,
    };
    use crate::modules::port_processes::model::{ListenerRecord, ProcessCounters, ProcessRecord};

    const MAX_PROCESSES: usize = 16_384;
    const MAX_LISTENERS: usize = 4_096;
    const MAX_COMMAND_BYTES: usize = 8 * 1024;
    const MAX_APPLICATION_ICONS: usize = 128;
    const APPLICATION_ICON_SIZE: i32 = 32;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    #[derive(Default)]
    pub struct ProcessSampleCache {
        entries: HashMap<String, Option<String>>,
        names: HashMap<String, Option<String>>,
        gpu: Option<GpuQuery>,
        gpu_baseline_pending: bool,
        endpoints: HashMap<String, Vec<String>>,
        sampled_at: Option<std::time::Instant>,
        counters: HashMap<String, ProcessCounters>,
    }

    impl ProcessSampleCache {
        pub fn clear(&mut self) {
            *self = Self::default();
        }

        // A utilization rate has no displayable value on the first sample.
        // Take that baseline once, before the next rate sample, and keep the
        // same query until the cache is drained at shutdown.
        pub fn prime_gpu(&mut self) -> bool {
            if !std::mem::take(&mut self.gpu_baseline_pending) {
                return false;
            }
            self.gpu = GpuQuery::open();
            if let Some(query) = self.gpu.as_mut() {
                let _ = query.sample();
            }
            true
        }

        fn resolve(&mut self, path: &str) -> Option<(String, String)> {
            let key = path.replace('/', "\\").to_lowercase();
            if let Some(data_url) = self.entries.get(&key) {
                return data_url.clone().map(|data_url| (key, data_url));
            }
            if self.entries.len() >= MAX_APPLICATION_ICONS {
                return None;
            }
            let data_url = extract_application_icon(path);
            self.entries.insert(key.clone(), data_url.clone());
            data_url.map(|data_url| (key, data_url))
        }
    }

    pub fn collect_windows(
        icon_cache: &mut ProcessSampleCache,
        defer_gpu_baseline: bool,
    ) -> AppResult<SourceCollection> {
        let refresh = ProcessRefreshKind::nothing()
            .with_cpu()
            .with_memory()
            .with_cmd(UpdateKind::Always)
            .with_cwd(UpdateKind::Always)
            .with_exe(UpdateKind::Always)
            .without_tasks();
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_processes(refresh)
                .with_memory(sysinfo::MemoryRefreshKind::nothing().with_ram()),
        );
        let mut processes = Vec::with_capacity(system.processes().len().min(MAX_PROCESSES));
        let mut truncated = false;
        let window_pids = top_level_window_pids();
        let now = std::time::Instant::now();
        let mut counters = HashMap::with_capacity(processes.capacity());
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let mut connections = HashMap::<u32, TcpUsage>::new();
        let mut tcp_endpoints = HashMap::new();
        if icon_cache.sampled_at.is_none() {
            if defer_gpu_baseline {
                icon_cache.gpu_baseline_pending = true;
            } else {
                icon_cache.gpu = GpuQuery::open();
            }
        } else {
            icon_cache.prime_gpu();
        }
        let gpu = icon_cache.gpu.as_mut().and_then(GpuQuery::sample);
        let mut listeners = Vec::new();
        truncated |= collect_tcp_v4(&mut listeners, &mut connections)?;
        truncated |= collect_tcp_v6(&mut listeners, &mut connections)?;
        let tcp_complete = !truncated;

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
            let (created, io) = process_metrics::sample(pid);
            let fingerprint = format!("windows:{pid}:{}", created.unwrap_or_default());
            let tcp = connections.remove(&pid).unwrap_or_default();
            let same_endpoints = tcp.count as usize == tcp.endpoints.len()
                && icon_cache.endpoints.get(&fingerprint) == Some(&tcp.endpoints);
            let sample = ProcessCounters {
                cpu_ms: process.accumulated_cpu_time(),
                read: io.map(|v| v.ReadTransferCount),
                written: io.map(|v| v.WriteTransferCount),
                io: io.map(|v| {
                    v.ReadTransferCount
                        .saturating_add(v.WriteTransferCount)
                        .saturating_add(v.OtherTransferCount)
                }),
                network: tcp.bytes,
            };
            let mut rates = icon_cache
                .counters
                .get(&fingerprint)
                .zip(icon_cache.sampled_at)
                .map(|(before, at)| sample.rates(*before, now.saturating_duration_since(at), cores))
                .unwrap_or_default();
            if !same_endpoints || !tcp_complete {
                rates.network_bytes_per_second = None;
            }
            if !tcp.endpoints.is_empty() {
                tcp_endpoints.insert(fingerprint.clone(), tcp.endpoints);
            }
            if created.is_some() && pid > 0 {
                counters.insert(fingerprint.clone(), sample);
            }
            processes.push(ProcessRecord {
                application_name: None,
                usage: ProcessUsage {
                    gpu_percent: gpu.as_ref().and_then(|values| values.get(&pid).copied()),
                    memory_bytes: (process.memory() > 0).then(|| process.memory()),
                    established_tcp: tcp_complete.then_some(tcp.count),
                    ..rates
                },
                key: format!("windows:{pid}"),
                source_kind: SystemSourceKind::Windows,
                source_label: "Windows".to_string(),
                fingerprint,
                pid: Some(pid),
                parent_pid: process.parent().map(Pid::as_u32),
                container_id: None,
                name: process.name().to_string_lossy().into_owned(),
                command: (!command.is_empty()).then_some(command),
                executable_path,
                application_icon_key: None,
                project_path,
                project_path_source,
                access_limited,
                has_top_level_window: window_pids.contains(&pid),
            });
        }

        icon_cache.endpoints.clone_from(&tcp_endpoints);
        icon_cache.counters = counters;
        icon_cache.sampled_at = Some(now);
        truncated |= collect_udp_v4(&mut listeners)?;
        truncated |= collect_udp_v6(&mut listeners)?;
        if listeners.len() > MAX_LISTENERS {
            listeners.truncate(MAX_LISTENERS);
            truncated = true;
        }
        let application_icons = populate_application_icons(&mut processes, &listeners, icon_cache);

        Ok(SourceCollection {
            memory_load_percent: (system.total_memory() > 0)
                .then(|| system.used_memory() as f64 * 100.0 / system.total_memory() as f64),
            tcp_endpoints,
            processes,
            listeners,
            application_icons,
            truncated,
        })
    }

    pub fn reveal_executable(pid: u32, fingerprint: &str, expected: &str) -> AppResult<()> {
        use windows::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
        };
        use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
        let unavailable = || {
            AppErrorDto::new(
                "system.location_unavailable",
                "进程已更改或文件位置不可访问",
            )
        };
        let path = limited_executable_path(pid).ok_or_else(unavailable)?;
        if !path.eq_ignore_ascii_case(expected)
            || !matches!(Path::new(&path).components().next(),
            Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
            || !Path::new(&path).is_absolute()
            || !Path::new(&path).is_file()
        {
            return Err(unavailable());
        }
        if pid != std::process::id() {
            validate_target(pid, fingerprint)?;
        }
        let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
        // SAFETY: a live process supplied the absolute local path. The PIDL belongs
        // to this call, and an already initialized COM apartment remains owned by its caller.
        unsafe {
            let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let item = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
            let result = if item.is_null() {
                Err(unavailable())
            } else {
                let result = SHOpenFolderAndSelectItems(item, None, 0).map_err(|_| unavailable());
                ILFree(Some(item));
                result
            };
            if init.is_ok() {
                CoUninitialize();
            }
            result
        }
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
        if pid <= 4 || pid == std::process::id() {
            return Err(AppErrorDto::new(
                "system.protected_process",
                "禁止结束系统关键进程或本应用",
            ));
        }
        if !tree {
            return terminate_one(pid, Some(fingerprint));
        }
        validate_target(pid, fingerprint)?;
        let mut targets = process_tree(pid)?;
        targets.reverse();
        for target in targets {
            terminate_one(target, (target == pid).then_some(fingerprint))?;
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

    fn collect_tcp_v4(
        output: &mut Vec<ListenerRecord>,
        connections: &mut HashMap<u32, TcpUsage>,
    ) -> AppResult<bool> {
        let buffer = tcp_table(AF_INET.0.into())?;
        let (rows, truncated) = rows::<MIB_TCPROW_OWNER_PID>(&buffer)?;
        for row in rows {
            if row.dwState == MIB_TCP_STATE_ESTAB.0 as u32 {
                connections.entry(row.dwOwningPid).or_default().ipv4(row);
            }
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

    fn collect_tcp_v6(
        output: &mut Vec<ListenerRecord>,
        connections: &mut HashMap<u32, TcpUsage>,
    ) -> AppResult<bool> {
        let buffer = tcp_table(AF_INET6.0.into())?;
        let (rows, truncated) = rows::<MIB_TCP6ROW_OWNER_PID>(&buffer)?;
        for row in rows {
            if row.dwState == MIB_TCP_STATE_ESTAB.0 as u32 {
                connections.entry(row.dwOwningPid).or_default().ipv6(row);
            }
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

    /// Resolve the client side of the accepted proxy connection once, without
    /// polling or a process cache. Match both endpoints to avoid port reuse errors.
    pub fn capture_application(
        peer: std::net::SocketAddr,
        proxy: std::net::SocketAddr,
    ) -> Option<String> {
        let pid = match (peer, proxy) {
            (std::net::SocketAddr::V4(peer), std::net::SocketAddr::V4(proxy)) => {
                let buffer = tcp_table(AF_INET.0.into()).ok()?;
                rows::<MIB_TCPROW_OWNER_PID>(&buffer)
                    .ok()?
                    .0
                    .into_iter()
                    .find(|row| {
                        Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()) == *peer.ip()
                            && network_port(row.dwLocalPort) == peer.port()
                            && Ipv4Addr::from(row.dwRemoteAddr.to_ne_bytes()) == *proxy.ip()
                            && network_port(row.dwRemotePort) == proxy.port()
                    })?
                    .dwOwningPid
            }
            (std::net::SocketAddr::V6(peer), std::net::SocketAddr::V6(proxy)) => {
                let buffer = tcp_table(AF_INET6.0.into()).ok()?;
                rows::<MIB_TCP6ROW_OWNER_PID>(&buffer)
                    .ok()?
                    .0
                    .into_iter()
                    .find(|row| {
                        Ipv6Addr::from(row.ucLocalAddr) == *peer.ip()
                            && network_port(row.dwLocalPort) == peer.port()
                            && Ipv6Addr::from(row.ucRemoteAddr) == *proxy.ip()
                            && network_port(row.dwRemotePort) == proxy.port()
                            && row.dwLocalScopeId == peer.scope_id()
                            && row.dwRemoteScopeId == proxy.scope_id()
                    })?
                    .dwOwningPid
            }
            _ => return None,
        };
        let path = limited_executable_path(pid)?;
        Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    }

    #[cfg(test)]
    #[test]
    fn capture_identifies_the_client_of_a_live_local_connection() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = listener.local_addr().unwrap();
        let client = std::net::TcpStream::connect(proxy).unwrap();
        let (_accepted, peer) = listener.accept().unwrap();
        let executable = std::env::current_exe().unwrap();
        let expected = executable.file_name().unwrap().to_string_lossy();
        assert_eq!(
            capture_application(peer, proxy).as_deref(),
            Some(expected.as_ref())
        );
        assert_eq!(
            capture_application(std::net::SocketAddr::new(peer.ip(), 0), proxy),
            None
        );
        drop(client);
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
        if first != ERROR_INSUFFICIENT_BUFFER
            || size < size_of::<u32>() as u32
            || size > 4 * 1024 * 1024
        {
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

    fn populate_application_icons(
        processes: &mut [ProcessRecord],
        listeners: &[ListenerRecord],
        cache: &mut ProcessSampleCache,
    ) -> HashMap<String, String> {
        let listener_owners = listeners
            .iter()
            .map(|listener| listener.owner_key.as_str())
            .collect::<HashSet<_>>();
        let mut icons = HashMap::new();
        processes.sort_by_key(|p| {
            (
                !listener_owners.contains(p.key.as_str()),
                !p.has_top_level_window,
                p.pid,
            )
        });
        for process in processes {
            let Some(path) = process.executable_path.as_deref() else {
                continue;
            };
            if !matches!(Path::new(path).components().next(),
                Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
            {
                continue;
            }
            if let Some(name) = cache.names.get(path) {
                process.application_name.clone_from(name);
            } else if cache.names.len() < MAX_APPLICATION_ICONS * 4 {
                process.application_name = process_metrics::description(path);
                cache
                    .names
                    .insert(path.to_string(), process.application_name.clone());
            }
            let Some((key, data_url)) = cache.resolve(path) else {
                continue;
            };
            process.application_icon_key = Some(key.clone());
            icons.entry(key).or_insert(data_url);
        }
        icons
    }

    fn extract_application_icon(path: &str) -> Option<String> {
        let wide = std::ffi::OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let mut icon = HICON::default();
        // Request the large icon to avoid upscaling a small shell icon into the 32px bitmap.
        // SAFETY: the executable path is NUL terminated and `icon` remains writable for the call.
        let extracted =
            unsafe { ExtractIconExW(PCWSTR(wide.as_ptr()), 0, Some(&mut icon), None, 1) };
        if extracted == 0 || icon.is_invalid() {
            return None;
        }
        let result = encode_icon_as_bmp_data_url(icon);
        // SAFETY: ExtractIconExW returned ownership of this icon handle.
        if let Err(error) = unsafe { DestroyIcon(icon) } {
            tracing::debug!(%error, "failed to release extracted process icon");
        }
        result
    }

    fn encode_icon_as_bmp_data_url(icon: HICON) -> Option<String> {
        let black = render_icon(icon, 0)?;
        let white = render_icon(icon, 255)?;
        let mut pixels = Vec::with_capacity(black.len());
        for (black, white) in black.chunks_exact(4).zip(white.chunks_exact(4)) {
            let background_delta = (0..3)
                .map(|index| white[index].saturating_sub(black[index]))
                .max()
                .unwrap_or(255);
            let alpha = 255u8.saturating_sub(background_delta);
            for channel in black.iter().take(3) {
                let value = if alpha == 0 {
                    0
                } else {
                    ((u16::from(*channel) * 255 + u16::from(alpha) / 2) / u16::from(alpha)).min(255)
                        as u8
                };
                pixels.push(value);
            }
            pixels.push(alpha);
        }

        let dib_header_size = 108u32;
        let pixel_offset = 14u32 + dib_header_size;
        let file_size = pixel_offset.saturating_add(pixels.len() as u32);
        let mut bmp = Vec::with_capacity(file_size as usize);
        bmp.extend_from_slice(b"BM");
        push_u32(&mut bmp, file_size);
        push_u16(&mut bmp, 0);
        push_u16(&mut bmp, 0);
        push_u32(&mut bmp, pixel_offset);
        push_u32(&mut bmp, dib_header_size);
        push_i32(&mut bmp, APPLICATION_ICON_SIZE);
        push_i32(&mut bmp, -APPLICATION_ICON_SIZE);
        push_u16(&mut bmp, 1);
        push_u16(&mut bmp, 32);
        push_u32(&mut bmp, 3); // BI_BITFIELDS
        push_u32(&mut bmp, pixels.len() as u32);
        push_i32(&mut bmp, 0);
        push_i32(&mut bmp, 0);
        push_u32(&mut bmp, 0);
        push_u32(&mut bmp, 0);
        push_u32(&mut bmp, 0x00ff_0000);
        push_u32(&mut bmp, 0x0000_ff00);
        push_u32(&mut bmp, 0x0000_00ff);
        push_u32(&mut bmp, 0xff00_0000);
        push_u32(&mut bmp, 0x7352_4742); // LCS_sRGB
        bmp.resize(pixel_offset as usize, 0);
        bmp.extend_from_slice(&pixels);
        Some(format!(
            "data:image/bmp;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bmp)
        ))
    }

    fn render_icon(icon: HICON, background: u8) -> Option<Vec<u8>> {
        // SAFETY: the created DC and bitmap are released before returning from this function.
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: APPLICATION_ICON_SIZE,
                biHeight: -APPLICATION_ICON_SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: (APPLICATION_ICON_SIZE * APPLICATION_ICON_SIZE * 4) as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut::<c_void>();
        // SAFETY: `info` is initialized and `bits` is a valid output pointer.
        let bitmap = match unsafe {
            CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        } {
            Ok(bitmap) => bitmap,
            Err(error) => {
                tracing::debug!(%error, "failed to allocate process icon bitmap");
                // SAFETY: `dc` is owned by this function.
                let _ = unsafe { DeleteDC(dc) };
                return None;
            }
        };
        // SAFETY: the bitmap is compatible with `dc` and both handles remain live.
        let previous = unsafe { SelectObject(dc, HGDIOBJ::from(bitmap)) };
        let byte_len = (APPLICATION_ICON_SIZE * APPLICATION_ICON_SIZE * 4) as usize;
        if bits.is_null() || previous.is_invalid() {
            // SAFETY: these handles are owned by this function.
            let _ = unsafe { DeleteObject(HGDIOBJ::from(bitmap)) };
            let _ = unsafe { DeleteDC(dc) };
            return None;
        }
        // SAFETY: CreateDIBSection allocated `byte_len` writable bytes for a 32-bit bitmap.
        let buffer = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), byte_len) };
        for pixel in buffer.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[background, background, background, 255]);
        }
        // SAFETY: all handles are live, dimensions match the DIB, and no pointers are retained.
        let drawn = unsafe {
            DrawIconEx(
                dc,
                0,
                0,
                icon,
                APPLICATION_ICON_SIZE,
                APPLICATION_ICON_SIZE,
                0,
                None,
                DI_NORMAL,
            )
        };
        let output = drawn.ok().map(|_| buffer.to_vec());
        // SAFETY: restore the previous object before releasing the selected bitmap and DC.
        let _ = unsafe { SelectObject(dc, previous) };
        let _ = unsafe { DeleteObject(HGDIOBJ::from(bitmap)) };
        let _ = unsafe { DeleteDC(dc) };
        output
    }

    fn push_u16(output: &mut Vec<u8>, value: u16) {
        output.extend_from_slice(&value.to_le_bytes());
    }

    fn push_u32(output: &mut Vec<u8>, value: u32) {
        output.extend_from_slice(&value.to_le_bytes());
    }

    fn push_i32(output: &mut Vec<u8>, value: i32) {
        output.extend_from_slice(&value.to_le_bytes());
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
        let (created, _) = process_metrics::sample(pid);
        validate_identity(pid, fingerprint, created)
    }

    fn validate_identity(pid: u32, fingerprint: &str, created: Option<u64>) -> AppResult<()> {
        if created.is_none_or(|time| time == 0 || format!("windows:{pid}:{time}") != fingerprint) {
            return Err(AppErrorDto::new(
                "system.target_stale",
                "进程身份已变化或无法验证，请刷新后重试",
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

    fn terminate_one(pid: u32, fingerprint: Option<&str>) -> AppResult<()> {
        // SAFETY: access is limited to query, terminate and bounded wait for the selected PID.
        let handle = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
        };
        let handle = match handle {
            Ok(handle) => handle,
            Err(error)
                if error.code()
                    == windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0) =>
            {
                // A previously confirmed PID may disappear when its application shuts down.
                return Ok(());
            }
            Err(error) => {
                tracing::warn!(%error, pid, "failed to open process for termination");
                return Err(AppErrorDto::new(
                    "system.access_denied",
                    "没有权限结束该进程",
                ));
            }
        };
        // Recheck the exact termination handle. PID reuse after preview must never
        // redirect a confirmed operation to a new process.
        if let Some(expected) = fingerprint
            && let Err(error) =
                validate_identity(pid, expected, process_metrics::creation_time(handle))
        {
            // SAFETY: this function exclusively owns the handle.
            let _ = unsafe { CloseHandle(handle) };
            return Err(error);
        }
        // SAFETY: a zero-time wait checks the state of the owned process handle.
        if unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0 {
            let _ = unsafe { CloseHandle(handle) };
            return Ok(());
        }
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
            // TerminateProcess can fail after the same process has exited during the call.
            // SAFETY: both operations use the same valid owned process handle.
            let exited = unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0;
            let _ = unsafe { CloseHandle(handle) };
            if exited {
                return Ok(());
            }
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
        if wait != WAIT_OBJECT_0 {
            return Err(AppErrorDto::new("system.stop_failed", "无法确认进程已结束"));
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
#[derive(Default)]
pub struct ProcessSampleCache;

#[cfg(not(windows))]
impl ProcessSampleCache {
    pub fn clear(&mut self) {}
}

#[cfg(not(windows))]
pub fn collect_windows(
    _icon_cache: &mut ProcessSampleCache,
    _defer_gpu_baseline: bool,
) -> AppResult<SourceCollection> {
    Err(AppErrorDto::new(
        "platform.windows_required",
        "进程与连接功能仅支持 Windows",
    ))
}

#[cfg(not(windows))]
pub fn request_close(_pid: u32, _fingerprint: &str) -> AppResult<()> {
    Err(AppErrorDto::new(
        "platform.windows_required",
        "进程与连接功能仅支持 Windows",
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
        "进程与连接功能仅支持 Windows",
    ))
}

#[cfg(not(windows))]
pub fn validate_target(_pid: u32, _fingerprint: &str) -> AppResult<()> {
    Err(AppErrorDto::new(
        "platform.windows_required",
        "进程与连接功能仅支持 Windows",
    ))
}

#[cfg(not(windows))]
pub fn open_url(_url: &str) -> AppResult<()> {
    Err(AppErrorDto::new(
        "platform.windows_required",
        "进程与连接功能仅支持 Windows",
    ))
}

#[cfg(not(windows))]
pub fn reveal_executable(_pid: u32, _fingerprint: &str, _expected: &str) -> AppResult<()> {
    Err(AppErrorDto::new(
        "platform.windows_required",
        "仅支持 Windows",
    ))
}
