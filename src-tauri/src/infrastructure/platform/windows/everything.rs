//! Thin Windows transport for voidtools Everything.
//!
//! This module deliberately speaks the documented SDK2 `WM_COPYDATA Query2`
//! protocol.  It does not inspect disks, maintain a cache, or implement any
//! matching algorithm: Everything owns all indexing and query execution.

use std::path::{Path, PathBuf};

use crate::contracts::{EverythingServiceState, EverythingTransport};

#[derive(Debug, Clone)]
pub struct EverythingClient {
    pub version: String,
    pub database_loaded: bool,
    pub transport: EverythingTransport,
}

#[derive(Debug, Clone)]
pub enum Installation {
    Missing,
    Untrusted,
    Trusted(PathBuf),
}

#[derive(Debug, Clone)]
pub struct Inspection {
    pub client: Option<EverythingClient>,
    pub client_error: Option<String>,
    pub service_state: EverythingServiceState,
    pub installation: Installation,
}

#[derive(Debug, Clone)]
pub struct RawSearchResult {
    pub drive_id: String,
    pub name: String,
    pub display_path: String,
    pub parent_path: String,
    pub is_directory: bool,
    pub is_symlink: bool,
    pub size_bytes: Option<i64>,
    pub modified_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RawSearchResponse {
    pub total_count: u64,
    pub offset: u64,
    pub results: Vec<RawSearchResult>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SearchOptions {
    pub regex: bool,
    pub match_case: bool,
}

#[cfg(not(windows))]
mod implementation {
    use super::*;

    pub fn inspect() -> Inspection {
        Inspection {
            client: None,
            client_error: None,
            service_state: EverythingServiceState::Unknown,
            installation: Installation::Missing,
        }
    }

    pub fn launch(_: &Path) -> Result<(), String> {
        Err("Everything 仅支持 Windows".to_string())
    }

    pub fn open_download_page() -> Result<(), String> {
        Err("Everything 仅支持 Windows".to_string())
    }

    pub fn search(_: &str, _: u32, _: u32, _: SearchOptions) -> Result<RawSearchResponse, String> {
        Err("Everything 仅支持 Windows".to_string())
    }
}

#[cfg(windows)]
mod implementation {
    use std::ffi::{OsStr, OsString, c_void};
    use std::mem::size_of;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::process::Command;
    use std::ptr;

    use chrono::{DateTime, Utc};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Security::Cryptography::{
        CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW,
    };
    use windows::Win32::Security::WinTrust::{
        WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
        WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_SAFER_FLAG,
        WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvCertFromChain,
        WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrustEx,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT,
        SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATUS_PROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{
        ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
        DispatchMessageW, FindWindowW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW,
        GetWindowThreadProcessId, HWND_MESSAGE, MSG, MSGFLT_ALLOW, RegisterClassW,
        SMTO_ABORTIFHUNG, SW_SHOWNORMAL, SendMessageTimeoutW, SetTimer, SetWindowLongPtrW,
        TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA, WM_NCCREATE, WM_TIMER,
        WNDCLASSW,
    };
    use windows::core::{PCWSTR, PWSTR, w};
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    use super::*;

    const EVERYTHING_WM_IPC: u32 = 0x0400;
    const EVERYTHING_IPC_GET_MAJOR_VERSION: usize = 0;
    const EVERYTHING_IPC_GET_MINOR_VERSION: usize = 1;
    const EVERYTHING_IPC_GET_REVISION: usize = 2;
    const EVERYTHING_IPC_GET_BUILD_NUMBER: usize = 3;
    const EVERYTHING_IPC_IS_DB_LOADED: usize = 401;
    const EVERYTHING_IPC_COPYDATA_QUERY2W: usize = 18;
    const EVERYTHING_IPC_MATCH_CASE: u32 = 0x00000001;
    const EVERYTHING_IPC_REGEX: u32 = 0x00000008;
    const EVERYTHING_IPC_SORT_NAME_ASCENDING: u32 = 1;
    const EVERYTHING_IPC_QUERY2_REQUEST_NAME: u32 = 0x00000001;
    const EVERYTHING_IPC_QUERY2_REQUEST_PATH: u32 = 0x00000002;
    const EVERYTHING_IPC_QUERY2_REQUEST_SIZE: u32 = 0x00000010;
    const EVERYTHING_IPC_QUERY2_REQUEST_DATE_MODIFIED: u32 = 0x00000040;
    const EVERYTHING_IPC_QUERY2_REQUEST_ATTRIBUTES: u32 = 0x00000100;
    const EVERYTHING_IPC_FOLDER: u32 = 0x00000001;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x00000400;
    const QUERY_REPLY_ID: usize = 0x5444_4553;
    const QUERY_TIMEOUT_MS: u32 = 5_000;
    const SEND_TIMEOUT_MS: u32 = 2_000;
    const MAX_REPLY_BYTES: usize = 8 * 1024 * 1024;

    #[repr(C)]
    struct CopyDataStruct {
        dw_data: usize,
        cb_data: u32,
        lp_data: *mut c_void,
    }

    #[repr(C, packed)]
    #[derive(Clone, Copy)]
    struct IpcList2Header {
        total_items: u32,
        num_items: u32,
        offset: u32,
        request_flags: u32,
        sort_type: u32,
    }

    #[repr(C, packed)]
    #[derive(Clone, Copy)]
    struct IpcItem2 {
        flags: u32,
        data_offset: u32,
    }

    struct QueryWindowState {
        expected_sender: HWND,
        result: Option<Result<RawSearchResponse, String>>,
    }

    pub fn inspect() -> Inspection {
        let service_state = query_service_state();
        let (client, client_error) = match find_client() {
            Ok(client) => (client, None),
            Err(error) => (None, Some(error)),
        };
        let installation = discover_installation();
        Inspection {
            client,
            client_error,
            service_state,
            installation,
        }
    }

    pub fn launch(path: &Path) -> Result<(), String> {
        if !trusted_everything_binary(path) {
            return Err("Everything 安装程序签名无效或发布者不受信任".to_string());
        }
        Command::new(path)
            .args(["-startup", "-first-instance"])
            .spawn()
            .map(|_| ())
            .map_err(|_| "无法启动 Everything".to_string())
    }

    pub fn open_download_page() -> Result<(), String> {
        const URL: &str = "https://www.voidtools.com/downloads/";
        let url = OsStr::new(URL)
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(url.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        (result.0 as isize > 32)
            .then_some(())
            .ok_or_else(|| "无法打开 Everything 官方下载页".to_string())
    }

    pub fn search(
        query: &str,
        offset: u32,
        limit: u32,
        options: SearchOptions,
    ) -> Result<RawSearchResponse, String> {
        let client = find_client()?
            .ok_or_else(|| "Everything IPC 不可用，请先启动 Everything".to_string())?;
        if !client.database_loaded {
            return Err("Everything 正在载入数据库".to_string());
        }
        query_sdk2(query, offset, limit, options)
    }

    #[cfg(test)]
    thread_local! {
        pub static QUERY_US: std::cell::Cell<u128> = const { std::cell::Cell::new(0) };
    }

    fn client_class() -> PCWSTR {
        #[cfg(test)]
        if std::env::var_os("TOOLBOX_INDEX_BENCH").is_some() {
            return w!("EVERYTHING_TASKBAR_NOTIFICATION_(ToolboxSearchBench)");
        }
        w!("EVERYTHING_TASKBAR_NOTIFICATION")
    }

    fn find_client() -> Result<Option<EverythingClient>, String> {
        let hwnd = match unsafe { FindWindowW(client_class(), PCWSTR::null()) } {
            Ok(hwnd) if !hwnd.0.is_null() => hwnd,
            _ => return Ok(None),
        };
        let mut process_id = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut process_id));
        }
        let process_path = process_image_path(process_id)?;
        if !trusted_everything_binary(&process_path) {
            return Err("Everything IPC 进程签名无效或发布者不受信任".to_string());
        }
        let major = ipc_value(hwnd, EVERYTHING_IPC_GET_MAJOR_VERSION)?;
        let minor = ipc_value(hwnd, EVERYTHING_IPC_GET_MINOR_VERSION)?;
        let revision = ipc_value(hwnd, EVERYTHING_IPC_GET_REVISION)?;
        let build = ipc_value(hwnd, EVERYTHING_IPC_GET_BUILD_NUMBER)?;
        let database_loaded = ipc_value(hwnd, EVERYTHING_IPC_IS_DB_LOADED)? != 0;
        Ok(Some(EverythingClient {
            version: format!("{major}.{minor}.{revision}.{build}"),
            database_loaded,
            // Everything 1.5 keeps SDK2 compatibility.  The service exposes
            // this explicitly rather than claiming an SDK3 query transport it
            // did not use.
            transport: EverythingTransport::Sdk2,
        }))
    }

    fn ipc_value(hwnd: HWND, command: usize) -> Result<usize, String> {
        let mut value = 0usize;
        let sent = unsafe {
            SendMessageTimeoutW(
                hwnd,
                EVERYTHING_WM_IPC,
                WPARAM(command),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                SEND_TIMEOUT_MS,
                Some(&mut value),
            )
        };
        if sent.0 == 0 {
            return Err("Everything IPC 响应超时".to_string());
        }
        Ok(value)
    }

    fn query_sdk2(
        query: &str,
        offset: u32,
        limit: u32,
        options: SearchOptions,
    ) -> Result<RawSearchResponse, String> {
        let hwnd = unsafe { FindWindowW(client_class(), PCWSTR::null()) }
            .map_err(|_| "Everything IPC 不可用".to_string())?;
        if hwnd.0.is_null() {
            return Err("Everything IPC 不可用".to_string());
        }
        let mut process_id = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut process_id));
        }
        if !trusted_everything_binary(&process_image_path(process_id)?) {
            return Err("Everything IPC 进程签名无效或发布者不受信任".to_string());
        }

        let module = unsafe { GetModuleHandleW(None) }
            .map_err(|_| "无法创建 Everything IPC 接收窗口".to_string())?;
        let window_class = WNDCLASSW {
            lpfnWndProc: Some(query_window_proc),
            hInstance: module.into(),
            lpszClassName: w!("ToolsDesktopEverythingQueryReply"),
            ..Default::default()
        };
        // It is expected for a second query on this process to find the class
        // already registered.  The window procedure is process-local.
        let _ = unsafe { RegisterClassW(&window_class) };

        let mut state = QueryWindowState {
            expected_sender: hwnd,
            result: None,
        };
        let reply_window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("ToolsDesktopEverythingQueryReply"),
                w!(""),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(module.into()),
                Some((&mut state as *mut QueryWindowState).cast()),
            )
        }
        .map_err(|_| "无法创建 Everything IPC 接收窗口".to_string())?;
        // The app is elevated while Everything is normally a standard-user
        // process.  Only this one reply message is unblocked and its sender,
        // reply id and buffer are revalidated in `query_window_proc`.
        let _ =
            unsafe { ChangeWindowMessageFilterEx(reply_window, WM_COPYDATA, MSGFLT_ALLOW, None) };
        let _ = unsafe { SetTimer(Some(reply_window), 1, QUERY_TIMEOUT_MS, None) };

        #[cfg(test)]
        let ipc_start = std::time::Instant::now();
        let sent = send_query(reply_window, hwnd, query, offset, limit, options);
        if let Err(error) = sent {
            cleanup_query_window(reply_window);
            return Err(error);
        }

        let mut message = MSG::default();
        loop {
            let received = unsafe { GetMessageW(&mut message, None, 0, 0) }.0;
            if received <= 0 {
                break;
            }
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        #[cfg(test)]
        QUERY_US.set(ipc_start.elapsed().as_micros());
        cleanup_query_window(reply_window);
        state
            .result
            .unwrap_or_else(|| Err("Everything 查询未返回结果".to_string()))
    }

    fn cleanup_query_window(hwnd: HWND) {
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), 1) };
        let _ = unsafe { DestroyWindow(hwnd) };
    }

    fn send_query(
        reply_window: HWND,
        everything_window: HWND,
        query: &str,
        offset: u32,
        limit: u32,
        options: SearchOptions,
    ) -> Result<(), String> {
        let mut search = query.encode_utf16().collect::<Vec<_>>();
        search.push(0);
        let request_flags = EVERYTHING_IPC_QUERY2_REQUEST_NAME
            | EVERYTHING_IPC_QUERY2_REQUEST_PATH
            | EVERYTHING_IPC_QUERY2_REQUEST_SIZE
            | EVERYTHING_IPC_QUERY2_REQUEST_DATE_MODIFIED
            | EVERYTHING_IPC_QUERY2_REQUEST_ATTRIBUTES;
        let mut payload = Vec::with_capacity(28 + search.len() * size_of::<u16>());
        let search_flags = (if options.regex {
            EVERYTHING_IPC_REGEX
        } else {
            0
        }) | (if options.match_case {
            EVERYTHING_IPC_MATCH_CASE
        } else {
            0
        });
        for value in [
            u32::try_from(reply_window.0 as usize).map_err(|_| "IPC 窗口句柄无效".to_string())?,
            u32::try_from(QUERY_REPLY_ID)
                .map_err(|_| "Everything IPC reply id 无效".to_string())?,
            search_flags,
            offset,
            limit,
            request_flags,
            EVERYTHING_IPC_SORT_NAME_ASCENDING,
        ] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        for value in search {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        let mut copy_data = CopyDataStruct {
            dw_data: EVERYTHING_IPC_COPYDATA_QUERY2W,
            cb_data: u32::try_from(payload.len()).map_err(|_| "查询请求过大".to_string())?,
            lp_data: payload.as_mut_ptr().cast(),
        };
        let sent = unsafe {
            SendMessageTimeoutW(
                everything_window,
                WM_COPYDATA,
                WPARAM(reply_window.0 as usize),
                LPARAM((&mut copy_data as *mut CopyDataStruct).cast::<c_void>() as isize),
                SMTO_ABORTIFHUNG,
                SEND_TIMEOUT_MS,
                None,
            )
        };
        (sent.0 != 0)
            .then_some(())
            .ok_or_else(|| "Everything IPC 查询发送失败".to_string())
    }

    unsafe extern "system" fn query_window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_NCCREATE {
            let create = unsafe {
                &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW)
            };
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            }
            return LRESULT(1);
        }
        let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut QueryWindowState;
        if state_ptr.is_null() {
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        let state = unsafe { &mut *state_ptr };
        match message {
            WM_COPYDATA => {
                if HWND(wparam.0 as *mut c_void) != state.expected_sender {
                    return LRESULT(0);
                }
                let copy_data = unsafe { &*(lparam.0 as *const CopyDataStruct) };
                if copy_data.dw_data != QUERY_REPLY_ID
                    || copy_data.cb_data as usize > MAX_REPLY_BYTES
                    || copy_data.lp_data.is_null()
                {
                    return LRESULT(0);
                }
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        copy_data.lp_data.cast::<u8>(),
                        copy_data.cb_data as usize,
                    )
                };
                state.result = Some(parse_reply(bytes));
                unsafe { windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0) };
                LRESULT(1)
            }
            WM_TIMER => {
                state.result = Some(Err("Everything 查询超时".to_string()));
                unsafe { windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    fn parse_reply(bytes: &[u8]) -> Result<RawSearchResponse, String> {
        if bytes.len() < size_of::<IpcList2Header>() {
            return Err("Everything 返回了无效的结果数据".to_string());
        }
        let header = unsafe { ptr::read_unaligned(bytes.as_ptr().cast::<IpcList2Header>()) };
        let total_items = header.total_items;
        let num_items = header.num_items;
        let offset = header.offset;
        let request_flags = header.request_flags;
        if num_items > 256 {
            return Err("Everything 返回的单页结果超过上限".to_string());
        }
        let items_start = size_of::<IpcList2Header>();
        let items_bytes = usize::try_from(num_items)
            .ok()
            .and_then(|value| value.checked_mul(size_of::<IpcItem2>()))
            .ok_or_else(|| "Everything 返回的结果数量无效".to_string())?;
        if bytes.len() < items_start.saturating_add(items_bytes) {
            return Err("Everything 返回的结果数据不完整".to_string());
        }
        let mut results = Vec::with_capacity(num_items as usize);
        for index in 0..num_items as usize {
            let item_offset = items_start + index * size_of::<IpcItem2>();
            let item =
                unsafe { ptr::read_unaligned(bytes[item_offset..].as_ptr().cast::<IpcItem2>()) };
            let mut cursor = usize::try_from(item.data_offset)
                .map_err(|_| "Everything 返回的结果偏移无效".to_string())?;
            if cursor < items_start + items_bytes || cursor >= bytes.len() {
                return Err("Everything 返回的结果偏移无效".to_string());
            }
            let name = read_string_property(
                bytes,
                &mut cursor,
                request_flags,
                EVERYTHING_IPC_QUERY2_REQUEST_NAME,
            )?
            .ok_or_else(|| "Everything 未返回文件名".to_string())?;
            let path = read_string_property(
                bytes,
                &mut cursor,
                request_flags,
                EVERYTHING_IPC_QUERY2_REQUEST_PATH,
            )?
            .ok_or_else(|| "Everything 未返回文件路径".to_string())?;
            let size_bytes = if request_flags & EVERYTHING_IPC_QUERY2_REQUEST_SIZE != 0 {
                let value = read_u64(bytes, &mut cursor)?;
                Some(i64::try_from(value).unwrap_or(i64::MAX))
            } else {
                None
            };
            let modified_at = if request_flags & EVERYTHING_IPC_QUERY2_REQUEST_DATE_MODIFIED != 0 {
                filetime_to_rfc3339(read_u64(bytes, &mut cursor)?)
            } else {
                None
            };
            let attributes = if request_flags & EVERYTHING_IPC_QUERY2_REQUEST_ATTRIBUTES != 0 {
                read_u32(bytes, &mut cursor)?
            } else {
                0
            };
            let display_path = join_everything_path(&path, &name);
            let Some(drive_id) = local_drive_id(&display_path) else {
                continue;
            };
            let parent_path =
                parent_path(&display_path).unwrap_or_else(|| format!("{drive_id}:\\"));
            results.push(RawSearchResult {
                drive_id,
                name,
                display_path,
                parent_path,
                is_directory: item.flags & EVERYTHING_IPC_FOLDER != 0,
                is_symlink: attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0,
                size_bytes,
                modified_at,
            });
        }
        Ok(RawSearchResponse {
            total_count: total_items as u64,
            offset: offset as u64,
            results,
        })
    }

    fn read_string_property(
        bytes: &[u8],
        cursor: &mut usize,
        request_flags: u32,
        flag: u32,
    ) -> Result<Option<String>, String> {
        if request_flags & flag == 0 {
            return Ok(None);
        }
        let length = read_u32(bytes, cursor)? as usize;
        let byte_length = length
            .checked_mul(size_of::<u16>())
            .and_then(|value| value.checked_add(size_of::<u16>()))
            .ok_or_else(|| "Everything 返回的字符串长度无效".to_string())?;
        let end = cursor
            .checked_add(byte_length)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| "Everything 返回的字符串数据不完整".to_string())?;
        let raw = &bytes[*cursor..*cursor + length * size_of::<u16>()];
        let units = raw
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect::<Vec<_>>();
        *cursor = end;
        Ok(Some(String::from_utf16_lossy(&units)))
    }

    fn read_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, String> {
        let end = cursor
            .checked_add(4)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| "Everything 返回的数据不完整".to_string())?;
        let raw: [u8; 4] = bytes[*cursor..end]
            .try_into()
            .map_err(|_| "Everything 返回的数据不完整".to_string())?;
        let value = u32::from_le_bytes(raw);
        *cursor = end;
        Ok(value)
    }

    fn read_u64(bytes: &[u8], cursor: &mut usize) -> Result<u64, String> {
        let end = cursor
            .checked_add(8)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| "Everything 返回的数据不完整".to_string())?;
        let raw: [u8; 8] = bytes[*cursor..end]
            .try_into()
            .map_err(|_| "Everything 返回的数据不完整".to_string())?;
        let value = u64::from_le_bytes(raw);
        *cursor = end;
        Ok(value)
    }

    fn filetime_to_rfc3339(value: u64) -> Option<String> {
        const WINDOWS_TO_UNIX_EPOCH_100NS: u64 = 116_444_736_000_000_000;
        let unix_100ns = value.checked_sub(WINDOWS_TO_UNIX_EPOCH_100NS)?;
        let seconds = i64::try_from(unix_100ns / 10_000_000).ok()?;
        let nanos = u32::try_from((unix_100ns % 10_000_000) * 100).ok()?;
        DateTime::<Utc>::from_timestamp(seconds, nanos).map(|value| value.to_rfc3339())
    }

    fn join_everything_path(path: &str, name: &str) -> String {
        if path.is_empty() || path.ends_with('\\') {
            format!("{path}{name}")
        } else {
            format!("{path}\\{name}")
        }
    }

    fn local_drive_id(path: &str) -> Option<String> {
        let bytes = path.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\'
        {
            Some((bytes[0] as char).to_ascii_uppercase().to_string())
        } else {
            None
        }
    }

    fn parent_path(path: &str) -> Option<String> {
        path.rsplit_once('\\').map(|(parent, _)| {
            if parent.ends_with(':') {
                format!("{parent}\\")
            } else {
                parent.to_string()
            }
        })
    }

    fn query_service_state() -> EverythingServiceState {
        let manager =
            match unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) } {
                Ok(manager) => manager,
                Err(_) => return EverythingServiceState::Unknown,
            };
        let service = match unsafe { OpenServiceW(manager, w!("Everything"), SERVICE_QUERY_STATUS) }
        {
            Ok(service) => service,
            Err(_) => {
                let _ = unsafe { CloseServiceHandle(manager) };
                return EverythingServiceState::NotInstalled;
            }
        };
        let mut status = SERVICE_STATUS_PROCESS::default();
        let mut needed = 0;
        let status_bytes = unsafe {
            std::slice::from_raw_parts_mut(
                (&mut status as *mut SERVICE_STATUS_PROCESS).cast::<u8>(),
                size_of::<SERVICE_STATUS_PROCESS>(),
            )
        };
        let result = unsafe {
            QueryServiceStatusEx(
                service,
                SC_STATUS_PROCESS_INFO,
                Some(status_bytes),
                &mut needed,
            )
        };
        let _ = unsafe { CloseServiceHandle(service) };
        let _ = unsafe { CloseServiceHandle(manager) };
        match result {
            Ok(()) if status.dwCurrentState == SERVICE_RUNNING => EverythingServiceState::Running,
            Ok(()) => EverythingServiceState::Stopped,
            Err(_) => EverythingServiceState::Unknown,
        }
    }

    fn discover_installation() -> Installation {
        let candidates = installation_candidates();
        let mut saw_candidate = false;
        for candidate in candidates {
            if !candidate.is_file() || !is_everything_executable(&candidate) {
                continue;
            }
            saw_candidate = true;
            if trusted_everything_binary(&candidate) {
                return Installation::Trusted(candidate);
            }
        }
        if saw_candidate {
            Installation::Untrusted
        } else {
            Installation::Missing
        }
    }

    fn installation_candidates() -> Vec<PathBuf> {
        let mut candidates = Vec::new();
        for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
            let key = RegKey::predef(hive);
            if let Ok(app_paths) = key
                .open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\Everything.exe")
                && let Ok(path) = app_paths.get_value::<String, _>("")
            {
                candidates.push(PathBuf::from(path));
            }
            if let Ok(everything) = key.open_subkey(r"SOFTWARE\voidtools\Everything") {
                for value in ["Path", "InstallPath"] {
                    if let Ok(path) = everything.get_value::<String, _>(value) {
                        candidates.push(PathBuf::from(path).join("Everything.exe"));
                    }
                }
            }
        }
        for variable in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(root) = std::env::var_os(variable) {
                candidates.push(
                    PathBuf::from(root)
                        .join("Everything")
                        .join("Everything.exe"),
                );
            }
        }
        candidates.sort();
        candidates.dedup();
        candidates
    }

    fn process_image_path(process_id: u32) -> Result<PathBuf, String> {
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) }
            .map_err(|_| "无法验证 Everything IPC 进程".to_string())?;
        let mut buffer = vec![0u16; 32_768];
        let mut length = buffer.len() as u32;
        let result = unsafe {
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut length,
            )
        };
        let _ = unsafe { CloseHandle(process) };
        result.map_err(|_| "无法验证 Everything IPC 进程".to_string())?;
        Ok(PathBuf::from(OsString::from_wide(
            &buffer[..length as usize],
        )))
    }

    fn is_everything_executable(path: &Path) -> bool {
        path.file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.eq_ignore_ascii_case("Everything.exe"))
    }

    fn trusted_everything_binary(path: &Path) -> bool {
        if !is_everything_executable(path) {
            return false;
        }
        let metadata = match std::fs::symlink_metadata(path) {
            Ok(metadata)
                if metadata.file_type().is_file() && !metadata.file_type().is_symlink() =>
            {
                metadata
            }
            _ => return false,
        };
        let _ = metadata;
        authenticode_publisher(path)
            .is_some_and(|publisher| publisher.to_ascii_lowercase().contains("voidtools"))
    }

    /// Verifies the file chain and reads the subject from the verified signer
    /// certificate. Version-resource strings are deliberately not used as a
    /// publisher identity because an unrelated signed executable can forge
    /// those fields.
    fn authenticode_publisher(path: &Path) -> Option<String> {
        let wide = path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let mut file_info = WINTRUST_FILE_INFO {
            cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR(wide.as_ptr()),
            hFile: HANDLE::default(),
            pgKnownSubject: ptr::null_mut(),
        };
        let mut trust_data = WINTRUST_DATA {
            cbStruct: size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 {
                pFile: &mut file_info,
            },
            dwStateAction: WTD_STATEACTION_VERIFY,
            // Stay bounded and fail closed when Windows cannot validate the
            // signer from the local trust cache.
            dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_SAFER_FLAG,
            ..Default::default()
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        // Safety: `file_info`, `wide` and `trust_data` remain alive for the
        // complete WinTrust state lifecycle below.
        let verified =
            unsafe { WinVerifyTrustEx(HWND::default(), &mut action, &mut trust_data) == 0 };
        if !verified {
            return None;
        }
        // Safety: WinTrust owns the provider state referenced by
        // `hWVTStateData` until the mandatory close call below.
        let publisher = unsafe {
            let provider = WTHelperProvDataFromStateData(trust_data.hWVTStateData);
            if provider.is_null() {
                None
            } else {
                let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
                let certificate = (!signer.is_null())
                    .then(|| WTHelperGetProvCertFromChain(signer, 0))
                    .filter(|certificate| !certificate.is_null());
                certificate.and_then(|certificate| {
                    let context = (*certificate).pCert;
                    (!context.is_null())
                        .then(|| certificate_subject(context))
                        .flatten()
                })
            }
        };
        trust_data.dwStateAction = WTD_STATEACTION_CLOSE;
        // Safety: closes the state opened by the successful Verify call.
        let _ = unsafe { WinVerifyTrustEx(HWND::default(), &mut action, &mut trust_data) };
        publisher
    }

    fn certificate_subject(
        certificate: *const windows::Win32::Security::Cryptography::CERT_CONTEXT,
    ) -> Option<String> {
        // Safety: certificate comes from the active WinTrust provider chain.
        let required = unsafe {
            CertGetNameStringW(certificate, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, None)
        };
        let length = usize::try_from(required).ok()?;
        if length <= 1 {
            return None;
        }
        let mut buffer = vec![0u16; length];
        // Safety: buffer has the exact capacity obtained from Crypt32 and the
        // certificate remains valid until `authenticode_publisher` closes it.
        let copied = unsafe {
            CertGetNameStringW(
                certificate,
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0,
                None,
                Some(buffer.as_mut_slice()),
            )
        };
        (copied == required).then(|| String::from_utf16_lossy(&buffer[..length - 1]))
    }
}

pub use implementation::{inspect, launch, open_download_page, search};

#[cfg(all(test, windows))]
pub(crate) use implementation::QUERY_US;
