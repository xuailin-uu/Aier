//! Optional Windows performance data. A missing provider must not hide the process.
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::{
    GetPerTcp6ConnectionEStats, GetPerTcpConnectionEStats, MIB_TCP_STATE_ESTAB, MIB_TCP6ROW,
    MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_LH, MIB_TCPROW_LH_0, MIB_TCPROW_OWNER_PID,
    TCP_ESTATS_DATA_ROD_v0, TCP_ESTATS_DATA_RW_v0, TcpConnectionEstatsData,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW,
};
use windows::Win32::System::Threading::{
    GetProcessIoCounters, GetProcessTimes, IO_COUNTERS, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::{PCWSTR, w};

pub(crate) fn creation_time(handle: HANDLE) -> Option<u64> {
    let (mut created, mut exit, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: the caller keeps its process handle open throughout the query.
    unsafe {
        GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user).ok()?;
    }
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

pub(super) fn sample(pid: u32) -> (Option<u64>, Option<IO_COUNTERS>) {
    let mut counters = IO_COUNTERS::default();
    // SAFETY: a query-only handle is closed on either outcome.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return (None, None);
        };
        let created = creation_time(handle);
        let result = GetProcessIoCounters(handle, &mut counters);
        let _ = CloseHandle(handle);
        (created, result.ok().map(|_| counters))
    }
}

pub(super) fn description(path: &str) -> Option<String> {
    version_string(std::path::Path::new(path), "FileDescription")
}

#[cfg(feature = "desktop")]
pub(crate) fn installer_product_version(path: &std::path::Path) -> Option<String> {
    version_string(path, "ProductVersion")
}

#[cfg(feature = "desktop")]
pub(crate) fn installer_product_name(path: &std::path::Path) -> Option<String> {
    version_string(path, "ProductName")
}

#[cfg(feature = "desktop")]
pub(crate) fn installer_bundle_id(path: &std::path::Path) -> Option<String> {
    version_string(path, "InternalName")
}

fn version_string(path: &std::path::Path, field: &str) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let filename = PCWSTR(path.as_ptr());
    // SAFETY: all returned views borrow the same live, size-checked version block.
    unsafe {
        let size = GetFileVersionInfoSizeW(filename, None);
        if size == 0 || size > 1024 * 1024 {
            return None;
        }
        let mut bytes = vec![0u32; (size as usize).div_ceil(4)];
        let base = bytes.as_mut_ptr().cast::<c_void>();
        GetFileVersionInfoW(filename, None, size, base).ok()?;
        let mut value = std::ptr::null_mut();
        let mut len = 0;
        if !VerQueryValueW(base, w!("\\VarFileInfo\\Translation"), &mut value, &mut len).as_bool()
            || len < 4
            || value.is_null()
        {
            return None;
        }
        let language = value.cast::<u16>().read_unaligned();
        let encoding = value.cast::<u16>().add(1).read_unaligned();
        let name: Vec<_> = format!("\\StringFileInfo\\{language:04x}{encoding:04x}\\{field}")
            .encode_utf16()
            .chain([0])
            .collect();
        if !VerQueryValueW(base, PCWSTR(name.as_ptr()), &mut value, &mut len).as_bool()
            || value.is_null()
            || !(2..=512).contains(&len)
        {
            return None;
        }
        let raw = std::slice::from_raw_parts(value.cast::<u16>(), len as usize - 1);
        let text = String::from_utf16_lossy(raw).trim().to_owned();
        (!text.is_empty()).then_some(text)
    }
}

// PDH owns all counters under one query. Access is serialized by ProcessSampleCache.
pub(super) struct GpuQuery {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
}

// SAFETY: PDH query handles are process-local, not thread-affine. A sample requires
// exclusive mutable access and the owner cannot be dropped during collection.
unsafe impl Send for GpuQuery {}

impl Drop for GpuQuery {
    fn drop(&mut self) {
        // SAFETY: the query is exclusively owned and is closed exactly once.
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

impl GpuQuery {
    pub(super) fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: local query, static counter path, and writable output handles.
        unsafe {
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return None;
            }
            let mut handles = Self {
                query,
                engines: PDH_HCOUNTER::default(),
            };
            if PdhAddEnglishCounterW(
                query,
                w!("\\GPU Engine(*)\\Utilization Percentage"),
                0,
                &mut handles.engines,
            ) != 0
            {
                return None;
            }
            Some(handles)
        }
    }

    pub(super) fn sample(&mut self) -> Option<HashMap<u32, f64>> {
        let (mut bytes, mut count) = (0, 0);
        // SAFETY: PDH's two-call protocol writes aligned items and their names into the
        // supplied storage. Changed sizes, invalid statuses and stale samples are discarded.
        unsafe {
            if PdhCollectQueryData(self.query) != 0
                || PdhGetFormattedCounterArrayW(
                    self.engines,
                    PDH_FMT_DOUBLE,
                    &mut bytes,
                    &mut count,
                    None,
                ) != PDH_MORE_DATA
                || bytes == 0
                || bytes > 4 * 1024 * 1024
            {
                return None;
            }
            let mut storage = vec![0u64; (bytes as usize).div_ceil(8)];
            let ptr = storage.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(
                self.engines,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                Some(ptr),
            ) != 0
                || count as usize > storage.len() * 8 / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()
            {
                return None;
            }
            let mut result = HashMap::<u32, f64>::new();
            for item in std::slice::from_raw_parts(ptr, count as usize) {
                if item.FmtValue.CStatus > 1 || item.szName.is_null() {
                    continue;
                }
                let Ok(name) = item.szName.to_string() else {
                    continue;
                };
                let Some(pid) = name
                    .strip_prefix("pid_")
                    .and_then(|s| s.split('_').next())
                    .and_then(|s| s.parse().ok())
                else {
                    continue;
                };
                let percent = item.FmtValue.Anonymous.doubleValue;
                if percent.is_finite() {
                    let busiest = result.entry(pid).or_default();
                    *busiest = busiest.max(percent.min(100.0));
                }
            }
            Some(result)
        }
    }
}

#[derive(Default)]
pub(super) struct TcpUsage {
    pub count: u32,
    pub bytes: Option<u64>,
    pub endpoints: Vec<String>,
}

impl TcpUsage {
    pub(super) fn ipv4(&mut self, row: MIB_TCPROW_OWNER_PID) {
        let entry = MIB_TCPROW_LH {
            Anonymous: MIB_TCPROW_LH_0 {
                dwState: row.dwState,
            },
            dwLocalAddr: row.dwLocalAddr,
            dwLocalPort: row.dwLocalPort,
            dwRemoteAddr: row.dwRemoteAddr,
            dwRemotePort: row.dwRemotePort,
        };
        self.record(
            format!(
                "{} → {}:{}",
                u16::from_be(row.dwLocalPort as u16),
                std::net::Ipv4Addr::from(row.dwRemoteAddr.to_ne_bytes()),
                u16::from_be(row.dwRemotePort as u16)
            ),
            // SAFETY: the row is copied from the system table. Buffers are version zero.
            |rw, data| unsafe {
                GetPerTcpConnectionEStats(
                    &entry,
                    TcpConnectionEstatsData,
                    Some(rw),
                    0,
                    None,
                    0,
                    Some(data),
                    0,
                )
            },
        );
    }

    pub(super) fn ipv6(&mut self, row: MIB_TCP6ROW_OWNER_PID) {
        let mut entry = MIB_TCP6ROW {
            State: MIB_TCP_STATE_ESTAB,
            dwLocalScopeId: row.dwLocalScopeId,
            dwLocalPort: row.dwLocalPort,
            dwRemoteScopeId: row.dwRemoteScopeId,
            dwRemotePort: row.dwRemotePort,
            ..Default::default()
        };
        entry.LocalAddr.u.Byte = row.ucLocalAddr;
        entry.RemoteAddr.u.Byte = row.ucRemoteAddr;
        self.record(
            format!(
                "{} → [{}]:{}",
                u16::from_be(row.dwLocalPort as u16),
                std::net::Ipv6Addr::from(row.ucRemoteAddr),
                u16::from_be(row.dwRemotePort as u16)
            ),
            // SAFETY: same fixed-size, read-only query as the IPv4 branch.
            |rw, data| unsafe {
                GetPerTcp6ConnectionEStats(
                    &entry,
                    TcpConnectionEstatsData,
                    Some(rw),
                    0,
                    None,
                    0,
                    Some(data),
                    0,
                )
            },
        );
    }

    fn record(&mut self, endpoint: String, read: impl FnOnce(&mut [u8], &mut [u8]) -> u32) {
        self.count += 1;
        if self.endpoints.len() < 32 {
            self.endpoints.push(endpoint);
        }
        // Windows may not be collecting extended statistics. Never enable or reset them.
        if self.count > 1 && self.bytes.is_none() {
            return;
        }
        let mut flags = [0u8; size_of::<TCP_ESTATS_DATA_RW_v0>()];
        let mut values = [0u8; size_of::<TCP_ESTATS_DATA_ROD_v0>()];
        if read(&mut flags, &mut values) != 0 || flags[0] == 0 {
            self.bytes = None;
            return;
        }
        // SAFETY: a successful call initialized the entire fixed-size version-zero record.
        let stats = unsafe {
            values
                .as_ptr()
                .cast::<TCP_ESTATS_DATA_ROD_v0>()
                .read_unaligned()
        };
        self.bytes = Some(
            self.bytes
                .unwrap_or_default()
                .saturating_add(stats.DataBytesIn)
                .saturating_add(stats.DataBytesOut),
        );
    }
}
