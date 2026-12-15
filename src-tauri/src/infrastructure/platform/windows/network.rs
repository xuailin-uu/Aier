use crate::error::{AppErrorDto, AppResult};
use crate::modules::network::domain::{NetworkProxySnapshot, NetworkTrafficSnapshot};

#[cfg(windows)]
use crate::modules::network::domain::{
    NetworkAdapterKind, NetworkAdapterSnapshot, NetworkAdapterStatus,
};

#[derive(Debug, Clone)]
pub struct WifiProfileRecord {
    pub interface_id: String,
    pub adapter_name: String,
    pub profile_name: String,
}

#[cfg(any(windows, test))]
fn validated_shared_key(xml: &str) -> AppResult<&str> {
    // WLAN can succeed but return encrypted key material for a restricted account.
    let key = xml
        .split_once("<sharedKey>")
        .and_then(|(_, rest)| rest.split_once("</sharedKey>"))
        .map_or("", |(key, _)| key);
    if xml.contains("<keyMaterial>") && !key.contains("<protected>false</protected>") {
        return Err(AppErrorDto::new(
            "network.wifi_password_denied",
            "Windows 未授权当前账户读取该 Wi-Fi 密码",
        ));
    }
    Ok(key)
}

#[cfg(test)]
mod wifi_tests {
    use super::validated_shared_key;

    #[test]
    fn encrypted_or_ambiguous_profiles_must_never_reach_the_clipboard() {
        for fixture in [
            "<sharedKey><protected>true</protected><keyMaterial>fixture</keyMaterial></sharedKey>",
            "<sharedKey><keyMaterial>fixture</keyMaterial></sharedKey>",
            "<protected>false</protected><sharedKey><protected>true</protected><keyMaterial>fixture</keyMaterial></sharedKey>",
        ] {
            assert!(validated_shared_key(fixture).is_err());
        }
        assert_eq!(validated_shared_key("<WLANProfile/>").ok(), Some(""));
        let allowed =
            "<sharedKey><protected>false</protected><keyMaterial>fixture</keyMaterial></sharedKey>";
        assert!(validated_shared_key(allowed).is_ok_and(|key| key.contains("fixture")));
    }
}

#[cfg(windows)]
mod implementation {
    use std::collections::{HashMap, HashSet};
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};

    use sysinfo::{InterfaceOperationalState, Networks};
    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS, HANDLE};
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST,
        GetAdaptersAddresses, GetExtendedTcpTable, ICMP_ECHO_REPLY, ICMPV6_ECHO_REPLY_LH,
        IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL,
        IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_DHCP_ENABLED, Icmp6CreateFile, Icmp6SendEcho2,
        IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, MIB_TCP_STATE_ESTAB, MIB_TCP6ROW_OWNER_PID,
        MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
    };
    use windows::Win32::NetworkManagement::WiFi::{
        WLAN_INTERFACE_INFO_LIST, WLAN_PROFILE_GET_PLAINTEXT_KEY, WLAN_PROFILE_INFO_LIST,
        WlanCloseHandle, WlanEnumInterfaces, WlanFreeMemory, WlanGetProfile, WlanGetProfileList,
        WlanOpenHandle,
    };
    use windows::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, IN6_ADDR, IN6_ADDR_0, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6,
        SOCKADDR_IN6_0, SOCKET_ADDRESS,
    };
    use windows::core::{GUID, PCWSTR, PWSTR};
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    use zeroize::{Zeroize, Zeroizing};

    use super::{
        AppErrorDto, AppResult, NetworkAdapterKind, NetworkAdapterSnapshot, NetworkAdapterStatus,
        NetworkProxySnapshot, NetworkTrafficSnapshot, WifiProfileRecord,
    };

    const MAX_ADAPTERS: usize = 128;
    const MAX_TCP_CONNECTIONS: usize = 65_536;
    const MAX_WIFI_INTERFACES: usize = 32;
    const MAX_WIFI_PROFILES: usize = 1_024;
    const MAX_WIFI_PROFILE_XML_CHARS: usize = 64 * 1_024;
    const MAX_ADAPTER_BUFFER_BYTES: usize = 1024 * 1024;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    const ICMP_SUCCESS: u32 = 0;

    struct AdapterConfig {
        description: String,
        kind: Option<NetworkAdapterKind>,
        status: NetworkAdapterStatus,
        addresses: Vec<String>,
        gateways: Vec<String>,
        mac_address: Option<String>,
        mtu: u64,
        receive_link_speed_bps: Option<u64>,
        transmit_link_speed_bps: Option<u64>,
        dhcp_enabled: Option<bool>,
        route_metric: u32,
    }

    pub struct PlatformNetworkSampler {
        networks: Networks,
        previous_sample: Instant,
        config: HashMap<String, AdapterConfig>,
        config_refreshed: Instant,
    }

    impl PlatformNetworkSampler {
        pub fn new() -> Self {
            let networks = Networks::new_with_refreshed_list();
            let now = Instant::now();
            let config = collect_adapter_config().unwrap_or_else(|error| {
                tracing::warn!(%error, "failed to collect initial adapter configuration");
                HashMap::new()
            });
            Self {
                networks,
                previous_sample: now,
                config,
                config_refreshed: now,
            }
        }

        pub fn sample(&mut self) -> AppResult<NetworkTrafficSnapshot> {
            let now = Instant::now();
            let elapsed = now
                .saturating_duration_since(self.previous_sample)
                .as_secs_f64()
                .max(0.001);
            self.networks.refresh(true);
            self.previous_sample = now;
            if now
                .saturating_duration_since(self.config_refreshed)
                .as_secs()
                >= 30
            {
                match collect_adapter_config() {
                    Ok(config) => self.config = config,
                    Err(error) => tracing::warn!(%error, "failed to refresh adapter configuration"),
                }
                self.config_refreshed = now;
            }

            let mut adapters = Vec::with_capacity(self.networks.len().min(MAX_ADAPTERS));
            let mut sampled_names = HashSet::new();
            for (name, network) in self.networks.iter().take(MAX_ADAPTERS) {
                sampled_names.insert(name.clone());
                let config = self.config.get(name);
                let uploaded_delta = network.transmitted();
                let downloaded_delta = network.received();
                let addresses = config
                    .map(|value| value.addresses.clone())
                    .unwrap_or_else(|| {
                        network
                            .ip_networks()
                            .iter()
                            .map(|address| format!("{}/{}", address.addr, address.prefix))
                            .collect()
                    });
                let mac_address = (!network.mac_address().is_unspecified())
                    .then(|| network.mac_address().to_string().to_ascii_uppercase());
                adapters.push(NetworkAdapterSnapshot {
                    id: format!("adapter:{name}"),
                    name: name.clone(),
                    description: config
                        .map(|value| value.description.clone())
                        .filter(|value| !value.is_empty())
                        .unwrap_or_else(|| name.clone()),
                    kind: config
                        .and_then(|value| value.kind)
                        .unwrap_or_else(|| adapter_kind_from_name(name)),
                    status: adapter_status(network.operational_state()),
                    is_primary: false,
                    addresses,
                    gateways: config
                        .map(|value| value.gateways.clone())
                        .unwrap_or_default(),
                    mac_address,
                    mtu: network.mtu(),
                    receive_link_speed_bps: config.and_then(|value| value.receive_link_speed_bps),
                    transmit_link_speed_bps: config.and_then(|value| value.transmit_link_speed_bps),
                    dhcp_enabled: config.and_then(|value| value.dhcp_enabled),
                    upload_bytes_per_second: rate(uploaded_delta, elapsed),
                    download_bytes_per_second: rate(downloaded_delta, elapsed),
                    uploaded_bytes: network.total_transmitted(),
                    downloaded_bytes: network.total_received(),
                });
            }
            for (name, config) in &self.config {
                if adapters.len() >= MAX_ADAPTERS || sampled_names.contains(name) {
                    continue;
                }
                adapters.push(NetworkAdapterSnapshot {
                    id: format!("adapter:{name}"),
                    name: name.clone(),
                    description: config.description.clone(),
                    kind: config.kind.unwrap_or_else(|| adapter_kind_from_name(name)),
                    status: config.status,
                    is_primary: false,
                    addresses: config.addresses.clone(),
                    gateways: config.gateways.clone(),
                    mac_address: config.mac_address.clone(),
                    mtu: config.mtu,
                    receive_link_speed_bps: config.receive_link_speed_bps,
                    transmit_link_speed_bps: config.transmit_link_speed_bps,
                    dhcp_enabled: config.dhcp_enabled,
                    upload_bytes_per_second: 0,
                    download_bytes_per_second: 0,
                    uploaded_bytes: 0,
                    downloaded_bytes: 0,
                });
            }
            adapters.retain(is_user_facing_adapter);
            adapters.sort_by(|left, right| {
                primary_adapter_rank(left, self.config.get(&left.name))
                    .cmp(&primary_adapter_rank(right, self.config.get(&right.name)))
                    .then_with(|| left.name.cmp(&right.name))
            });
            if let Some(primary) = adapters
                .iter_mut()
                .find(|adapter| adapter.status == NetworkAdapterStatus::Up)
            {
                primary.is_primary = true;
            }
            let upload_bytes_per_second = adapters
                .iter()
                .map(|adapter| adapter.upload_bytes_per_second)
                .sum();
            let download_bytes_per_second = adapters
                .iter()
                .map(|adapter| adapter.download_bytes_per_second)
                .sum();
            let uploaded_bytes = adapters.iter().map(|adapter| adapter.uploaded_bytes).sum();
            let downloaded_bytes = adapters
                .iter()
                .map(|adapter| adapter.downloaded_bytes)
                .sum();

            Ok(NetworkTrafficSnapshot {
                sampled_at: chrono::Utc::now().to_rfc3339(),
                upload_bytes_per_second,
                download_bytes_per_second,
                active_connections: active_tcp_connections()?,
                uploaded_bytes,
                downloaded_bytes,
                adapters,
            })
        }
    }

    /// Sends one bounded ICMP Echo request without starting a shell process.
    pub fn ping_ipv4(address: Ipv4Addr, timeout: Duration) -> AppResult<u32> {
        let handle = unsafe {
            // Safety: this process owns the newly created ICMP handle and
            // closes it on every return path below.
            IcmpCreateFile()
        }
        .map_err(|error| {
            tracing::debug!(%error, "failed to create ICMP handle");
            AppErrorDto::new("network.icmp_unavailable", "无法初始化 ICMP Ping")
        })?;
        let request = b"tools-desktop";
        let mut reply_buffer = vec![0_u8; size_of::<ICMP_ECHO_REPLY>() + request.len() + 8];
        let result = (|| {
            let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
            // `IPAddr` is consumed by the Windows API in network-byte order;
            // `from_ne_bytes` preserves the IPv4 octets in the FFI argument.
            let destination = u32::from_ne_bytes(address.octets());
            let replies = unsafe {
                // Safety: the request and reply buffer pointers remain valid
                // for the synchronous call and sizes match their allocations.
                IcmpSendEcho(
                    handle,
                    destination,
                    request.as_ptr().cast(),
                    u16::try_from(request.len()).unwrap_or(u16::MAX),
                    None,
                    reply_buffer.as_mut_ptr().cast(),
                    u32::try_from(reply_buffer.len()).unwrap_or(u32::MAX),
                    timeout_ms,
                )
            };
            if replies == 0 {
                return Err(AppErrorDto::new(
                    "network.icmp_no_reply",
                    "ICMP Ping 未收到响应",
                ));
            }
            // Safety: `IcmpSendEcho` reported at least one reply and the buffer
            // is sized per the API contract. `read_unaligned` avoids assuming
            // alignment for the byte vector.
            let reply = unsafe {
                std::ptr::read_unaligned(reply_buffer.as_ptr().cast::<ICMP_ECHO_REPLY>())
            };
            if reply.Status != ICMP_SUCCESS {
                return Err(AppErrorDto::new(
                    "network.icmp_failed",
                    "ICMP Ping 未成功返回",
                ));
            }
            Ok(reply.RoundTripTime)
        })();
        let close_result = unsafe {
            // Safety: `handle` was returned by `IcmpCreateFile` above and has
            // not been closed yet.
            IcmpCloseHandle(handle)
        };
        match (result, close_result) {
            (Ok(latency), Ok(())) => Ok(latency),
            (Ok(_), Err(error)) => {
                tracing::debug!(%error, "failed to close ICMP handle");
                Err(AppErrorDto::new(
                    "network.icmp_cleanup_failed",
                    "无法关闭 ICMP Ping",
                ))
            }
            (Err(error), _) => Err(error),
        }
    }

    /// Sends one bounded ICMPv6 Echo request without starting a shell process.
    pub fn ping_ipv6(address: Ipv6Addr, timeout: Duration) -> AppResult<u32> {
        let handle = unsafe {
            // Safety: this process owns the newly created ICMP handle and
            // closes it on every return path below.
            Icmp6CreateFile()
        }
        .map_err(|error| {
            tracing::debug!(%error, "failed to create ICMPv6 handle");
            AppErrorDto::new("network.icmp_unavailable", "无法初始化 ICMPv6 Ping")
        })?;
        let request = b"tools-desktop";
        let mut reply_buffer = vec![0_u8; size_of::<ICMPV6_ECHO_REPLY_LH>() + request.len() + 8];
        let destination = SOCKADDR_IN6 {
            sin6_family: AF_INET6,
            sin6_port: 0,
            sin6_flowinfo: 0,
            sin6_addr: IN6_ADDR {
                u: IN6_ADDR_0 {
                    Byte: address.octets(),
                },
            },
            Anonymous: SOCKADDR_IN6_0 { sin6_scope_id: 0 },
        };
        let result = (|| {
            let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
            let replies = unsafe {
                // Safety: the destination, request, and reply buffer pointers
                // remain valid for the synchronous call and sizes match their
                // allocations. A null source selects the system IPv6 route.
                Icmp6SendEcho2(
                    handle,
                    None,
                    None,
                    None,
                    null(),
                    &destination,
                    request.as_ptr().cast(),
                    u16::try_from(request.len()).unwrap_or(u16::MAX),
                    None,
                    reply_buffer.as_mut_ptr().cast(),
                    u32::try_from(reply_buffer.len()).unwrap_or(u32::MAX),
                    timeout_ms,
                )
            };
            if replies == 0 {
                return Err(AppErrorDto::new(
                    "network.icmp_no_reply",
                    "ICMPv6 Ping 未收到响应",
                ));
            }
            // Safety: `Icmp6SendEcho2` reported at least one reply and the
            // buffer is sized per the API contract. `read_unaligned` avoids
            // assuming alignment for the byte vector.
            let reply = unsafe {
                std::ptr::read_unaligned(reply_buffer.as_ptr().cast::<ICMPV6_ECHO_REPLY_LH>())
            };
            if reply.Status != ICMP_SUCCESS {
                return Err(AppErrorDto::new(
                    "network.icmp_failed",
                    "ICMPv6 Ping 未成功返回",
                ));
            }
            Ok(reply.RoundTripTime)
        })();
        let close_result = unsafe {
            // Safety: `handle` was returned by `Icmp6CreateFile` above and
            // has not been closed yet.
            IcmpCloseHandle(handle)
        };
        match (result, close_result) {
            (Ok(latency), Ok(())) => Ok(latency),
            (Ok(_), Err(error)) => {
                tracing::debug!(%error, "failed to close ICMPv6 handle");
                Err(AppErrorDto::new(
                    "network.icmp_cleanup_failed",
                    "无法关闭 ICMPv6 Ping",
                ))
            }
            (Err(error), _) => Err(error),
        }
    }

    pub fn collect_proxy() -> NetworkProxySnapshot {
        for name in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
            if let Some(value) = std::env::var_os(name)
                && let Some(value) = value.to_str()
                && !value.trim().is_empty()
            {
                return NetworkProxySnapshot {
                    enabled: true,
                    source: format!("环境变量 {name}"),
                    server: Some(redact_proxy_credentials(value.trim())),
                    auto_config_url: None,
                    bypass: std::env::var("NO_PROXY")
                        .or_else(|_| std::env::var("no_proxy"))
                        .ok(),
                };
            }
        }

        let settings = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings");
        let Ok(settings) = settings else {
            return NetworkProxySnapshot {
                enabled: false,
                source: "Windows Internet Settings".to_string(),
                server: None,
                auto_config_url: None,
                bypass: None,
            };
        };
        let enabled = settings
            .get_value::<u32, _>("ProxyEnable")
            .unwrap_or_default()
            != 0;
        let server = settings
            .get_value::<String, _>("ProxyServer")
            .ok()
            .filter(|value| !value.trim().is_empty());
        let auto_config_url = settings
            .get_value::<String, _>("AutoConfigURL")
            .ok()
            .filter(|value| !value.trim().is_empty());
        let bypass = settings
            .get_value::<String, _>("ProxyOverride")
            .ok()
            .filter(|value| !value.trim().is_empty());
        NetworkProxySnapshot {
            enabled: enabled || auto_config_url.is_some(),
            source: "Windows Internet Settings".to_string(),
            server,
            auto_config_url,
            bypass,
        }
    }

    pub fn list_wifi_profiles() -> AppResult<Vec<WifiProfileRecord>> {
        let client = WlanClient::open()?;
        let mut interface_list: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
        let result = unsafe { WlanEnumInterfaces(client.handle, None, &mut interface_list) };
        if result != ERROR_SUCCESS.0 || interface_list.is_null() {
            return Err(wifi_error(result, "无法读取 Windows Wi-Fi 网卡"));
        }
        let interface_memory = WlanMemory(interface_list.cast());
        let interface_count = unsafe { (*interface_list).dwNumberOfItems as usize };
        if interface_count > MAX_WIFI_INTERFACES {
            return Err(AppErrorDto::new(
                "network.wifi_limit_exceeded",
                "Wi-Fi 网卡数量超过安全上限",
            ));
        }

        let mut profiles = Vec::new();
        for index in 0..interface_count {
            let interface = unsafe { *(*interface_list).InterfaceInfo.as_ptr().add(index) };
            let adapter_name = wide_array(&interface.strInterfaceDescription);
            let interface_id = guid_string(interface.InterfaceGuid);
            let mut profile_list: *mut WLAN_PROFILE_INFO_LIST = null_mut();
            let result = unsafe {
                WlanGetProfileList(
                    client.handle,
                    &interface.InterfaceGuid,
                    None,
                    &mut profile_list,
                )
            };
            if result != ERROR_SUCCESS.0 || profile_list.is_null() {
                tracing::debug!(windows_error = result, %adapter_name, "failed to list Wi-Fi profiles");
                continue;
            }
            let profile_memory = WlanMemory(profile_list.cast());
            let profile_count = unsafe { (*profile_list).dwNumberOfItems as usize };
            if profile_count > MAX_WIFI_PROFILES.saturating_sub(profiles.len()) {
                return Err(AppErrorDto::new(
                    "network.wifi_limit_exceeded",
                    "已保存 Wi-Fi 数量超过安全上限",
                ));
            }
            for profile_index in 0..profile_count {
                let profile = unsafe { *(*profile_list).ProfileInfo.as_ptr().add(profile_index) };
                let profile_name = wide_array(&profile.strProfileName);
                if !profile_name.is_empty() {
                    profiles.push(WifiProfileRecord {
                        interface_id: interface_id.clone(),
                        adapter_name: adapter_name.clone(),
                        profile_name,
                    });
                }
            }
            drop(profile_memory);
        }
        drop(interface_memory);
        profiles.sort_by(|left, right| {
            left.profile_name
                .cmp(&right.profile_name)
                .then_with(|| left.adapter_name.cmp(&right.adapter_name))
        });
        profiles.dedup_by(|left, right| {
            left.interface_id == right.interface_id && left.profile_name == right.profile_name
        });
        Ok(profiles)
    }

    pub fn copy_wifi_password(target: &WifiProfileRecord, owner: isize) -> AppResult<()> {
        let client = WlanClient::open()?;
        let interfaces = enumerate_interfaces(&client)?;
        let interface = interfaces
            .into_iter()
            .find(|interface| guid_string(interface.InterfaceGuid) == target.interface_id)
            .ok_or_else(|| {
                AppErrorDto::new(
                    "network.wifi_profile_stale",
                    "Wi-Fi 网卡或配置已变化，请刷新后重试",
                )
            })?;

        let current_profiles = profile_names(client.handle, &interface.InterfaceGuid)?;
        if !current_profiles
            .iter()
            .any(|name| name == &target.profile_name)
        {
            return Err(AppErrorDto::new(
                "network.wifi_profile_stale",
                "Wi-Fi 配置已变化，请刷新后重试",
            ));
        }

        let profile_name = Zeroizing::new(wide_nul(&target.profile_name));
        let mut xml_pointer = PWSTR::null();
        let mut flags = WLAN_PROFILE_GET_PLAINTEXT_KEY;
        let result = unsafe {
            WlanGetProfile(
                client.handle,
                &interface.InterfaceGuid,
                PCWSTR(profile_name.as_ptr()),
                None,
                &mut xml_pointer,
                Some(&mut flags),
                None,
            )
        };
        if result != ERROR_SUCCESS.0 || xml_pointer.is_null() {
            return Err(AppErrorDto::new(
                "network.wifi_password_denied",
                "Windows 拒绝读取该 Wi-Fi 密码，请检查位置隐私权限或账户权限",
            ));
        }
        let xml_memory = WlanSecretMemory(xml_pointer);
        let mut xml = Zeroizing::new(unsafe { xml_pointer.to_string() }.map_err(|error| {
            tracing::warn!(%error, "Wi-Fi profile XML is invalid UTF-16");
            AppErrorDto::new("network.wifi_profile_invalid", "Wi-Fi 配置内容无效")
        })?);
        let key = super::validated_shared_key(&xml)?;
        let password = extract_key_material(key).ok_or_else(|| {
            AppErrorDto::new(
                "network.wifi_password_unavailable",
                "该 Wi-Fi 没有可复制的已保存密码",
            )
        })?;
        xml.zeroize();
        drop(xml_memory);

        copy_private_text(owner, &password)
    }

    fn copy_private_text(owner: isize, value: &str) -> AppResult<()> {
        use windows::Win32::Foundation::{GlobalFree, HWND};
        use windows::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
            SetClipboardData,
        };
        use windows::Win32::System::Memory::{
            GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
        };
        use windows::Win32::System::Ole::CF_UNICODETEXT;

        let unavailable = || {
            AppErrorDto::new(
                "network.clipboard_unavailable",
                "无法写入剪贴板，请稍后重试",
            )
        };
        let text = Zeroizing::new(wide_nul(value));
        let publish = |format: u32, data: &[u16]| -> AppResult<()> {
            // SAFETY: the allocation holds exactly the supplied UTF-16 slice. Windows owns
            // the unlocked block only after SetClipboardData succeeds.
            unsafe {
                let block = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of_val(data))
                    .map_err(|_| unavailable())?;
                let ptr = GlobalLock(block).cast::<u16>();
                if ptr.is_null() {
                    let _ = GlobalFree(Some(block));
                    return Err(unavailable());
                }
                ptr.copy_from_nonoverlapping(data.as_ptr(), data.len());
                let _ = GlobalUnlock(block);
                if SetClipboardData(format, Some(HANDLE(block.0))).is_err() {
                    let ptr = GlobalLock(block).cast::<u16>();
                    if !ptr.is_null() {
                        std::slice::from_raw_parts_mut(ptr, data.len()).zeroize();
                        let _ = GlobalUnlock(block);
                    }
                    let _ = GlobalFree(Some(block));
                    return Err(unavailable());
                }
            }
            Ok(())
        };
        // SAFETY: owner comes exclusively from the main Tauri window. The exclusion
        // marker must be accepted before publishing text. Always release the clipboard.
        unsafe {
            let private = RegisterClipboardFormatW(windows::core::w!(
                "ExcludeClipboardContentFromMonitorProcessing"
            ));
            if private == 0 || owner == 0 {
                return Err(unavailable());
            }
            OpenClipboard(Some(HWND(owner as *mut _))).map_err(|_| unavailable())?;
            let result = EmptyClipboard()
                .map_err(|_| unavailable())
                .and_then(|_| publish(private, &[0, 0]))
                .and_then(|_| publish(CF_UNICODETEXT.0.into(), &text));
            let _ = CloseClipboard();
            result
        }
    }

    fn collect_adapter_config() -> AppResult<HashMap<String, AdapterConfig>> {
        let mut size = 15 * 1024u32;
        for _ in 0..3 {
            if size as usize > MAX_ADAPTER_BUFFER_BYTES {
                break;
            }
            let word_count = (size as usize).div_ceil(size_of::<u64>());
            let mut buffer = vec![0u64; word_count];
            let pointer = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
            let result = unsafe {
                GetAdaptersAddresses(AF_UNSPEC.0.into(), flags, None, Some(pointer), &mut size)
            };
            if result == ERROR_BUFFER_OVERFLOW.0 {
                continue;
            }
            if result != ERROR_SUCCESS.0 {
                return Err(AppErrorDto::new(
                    "network.adapter_config_failed",
                    "无法读取 Windows 网络配置",
                ));
            }
            return Ok(unsafe { parse_adapter_config(pointer) });
        }
        Err(AppErrorDto::new(
            "network.adapter_config_failed",
            "Windows 网络配置数量超过安全上限",
        ))
    }

    unsafe fn parse_adapter_config(
        mut pointer: *mut IP_ADAPTER_ADDRESSES_LH,
    ) -> HashMap<String, AdapterConfig> {
        let mut result = HashMap::new();
        let mut count = 0usize;
        while !pointer.is_null() && count < MAX_ADAPTERS {
            let adapter = unsafe { pointer.read_unaligned() };
            let name = unsafe { adapter.FriendlyName.to_string() }.unwrap_or_default();
            if !name.is_empty() {
                let addresses = unsafe { unicast_addresses(adapter.FirstUnicastAddress) };
                let gateways = unsafe { gateway_addresses(adapter.FirstGatewayAddress) };
                let description = unsafe { adapter.Description.to_string() }.unwrap_or_default();
                let dhcp_enabled =
                    unsafe { adapter.Anonymous2.Flags } & IP_ADAPTER_DHCP_ENABLED != 0;
                let mac_length =
                    (adapter.PhysicalAddressLength as usize).min(adapter.PhysicalAddress.len());
                let mac_address = (mac_length > 0).then(|| {
                    adapter.PhysicalAddress[..mac_length]
                        .iter()
                        .map(|byte| format!("{byte:02X}"))
                        .collect::<Vec<_>>()
                        .join(":")
                });
                result.insert(
                    name,
                    AdapterConfig {
                        description,
                        kind: Some(adapter_kind(adapter.IfType)),
                        status: adapter_status_code(adapter.OperStatus.0),
                        addresses,
                        gateways,
                        mac_address,
                        mtu: adapter.Mtu as u64,
                        receive_link_speed_bps: (adapter.ReceiveLinkSpeed > 0)
                            .then_some(adapter.ReceiveLinkSpeed),
                        transmit_link_speed_bps: (adapter.TransmitLinkSpeed > 0)
                            .then_some(adapter.TransmitLinkSpeed),
                        dhcp_enabled: Some(dhcp_enabled),
                        route_metric: route_metric(adapter.Ipv4Metric, adapter.Ipv6Metric),
                    },
                );
            }
            pointer = adapter.Next;
            count += 1;
        }
        result
    }

    unsafe fn unicast_addresses(
        mut pointer: *mut windows::Win32::NetworkManagement::IpHelper::IP_ADAPTER_UNICAST_ADDRESS_LH,
    ) -> Vec<String> {
        let mut values = Vec::new();
        while !pointer.is_null() && values.len() < 32 {
            let row = unsafe { pointer.read_unaligned() };
            if let Some(address) = unsafe { socket_ip(row.Address) }
                && !address.is_loopback()
                && !address.is_unspecified()
            {
                values.push(format!("{address}/{}", row.OnLinkPrefixLength));
            }
            pointer = row.Next;
        }
        values.sort();
        values.dedup();
        values
    }

    unsafe fn gateway_addresses(
        mut pointer: *mut windows::Win32::NetworkManagement::IpHelper::IP_ADAPTER_GATEWAY_ADDRESS_LH,
    ) -> Vec<String> {
        let mut values = Vec::new();
        while !pointer.is_null() && values.len() < 16 {
            let row = unsafe { pointer.read_unaligned() };
            if let Some(address) = unsafe { socket_ip(row.Address) } {
                values.push(address.to_string());
            }
            pointer = row.Next;
        }
        values.sort();
        values.dedup();
        values
    }

    unsafe fn socket_ip(address: SOCKET_ADDRESS) -> Option<IpAddr> {
        if address.lpSockaddr.is_null() || address.iSockaddrLength < size_of::<SOCKADDR>() as i32 {
            return None;
        }
        let family = unsafe { (*address.lpSockaddr).sa_family };
        if family == AF_INET {
            let socket = unsafe { &*address.lpSockaddr.cast::<SOCKADDR_IN>() };
            let raw = unsafe { socket.sin_addr.S_un.S_addr };
            Some(IpAddr::V4(Ipv4Addr::from(raw.to_ne_bytes())))
        } else if family == AF_INET6 {
            let socket = unsafe { &*address.lpSockaddr.cast::<SOCKADDR_IN6>() };
            let raw = unsafe { socket.sin6_addr.u.Byte };
            Some(IpAddr::V6(Ipv6Addr::from(raw)))
        } else {
            None
        }
    }

    fn active_tcp_connections() -> AppResult<u32> {
        let mut total = 0usize;
        let ipv4 = tcp_table(AF_INET.0.into())?;
        total += count_established::<MIB_TCPROW_OWNER_PID>(&ipv4, MAX_TCP_CONNECTIONS, |row| {
            row.dwState
        })?;
        let ipv6 = tcp_table(AF_INET6.0.into())?;
        total += count_established::<MIB_TCP6ROW_OWNER_PID>(
            &ipv6,
            MAX_TCP_CONNECTIONS.saturating_sub(total),
            |row| row.dwState,
        )?;
        Ok(total.min(u32::MAX as usize) as u32)
    }

    fn count_established<T: Copy>(
        buffer: &[u8],
        limit: usize,
        state: impl Fn(&T) -> u32,
    ) -> AppResult<usize> {
        if buffer.len() < size_of::<u32>() {
            return Err(AppErrorDto::new(
                "network.connection_scan_failed",
                "Windows TCP 连接表数据不完整",
            ));
        }
        let count = u32::from_ne_bytes(buffer[..4].try_into().unwrap_or_default()) as usize;
        let required = size_of::<u32>().saturating_add(count.saturating_mul(size_of::<T>()));
        if required > buffer.len() {
            return Err(AppErrorDto::new(
                "network.connection_scan_failed",
                "Windows TCP 连接表数据无效",
            ));
        }
        let mut established = 0usize;
        for index in 0..count.min(limit) {
            let offset = size_of::<u32>() + index * size_of::<T>();
            let row = unsafe { std::ptr::read_unaligned(buffer.as_ptr().add(offset).cast::<T>()) };
            if state(&row) == MIB_TCP_STATE_ESTAB.0 as u32 {
                established += 1;
            }
        }
        Ok(established)
    }

    fn tcp_table(family: u32) -> AppResult<Vec<u8>> {
        let mut size = 0u32;
        let first = unsafe {
            GetExtendedTcpTable(None, &mut size, true, family, TCP_TABLE_OWNER_PID_ALL, 0)
        };
        if first != ERROR_INSUFFICIENT_BUFFER || size < size_of::<u32>() as u32 {
            return Err(AppErrorDto::new(
                "network.connection_scan_failed",
                "无法确定 Windows TCP 连接表大小",
            ));
        }
        let max_size = size_of::<u32>()
            .saturating_add(MAX_TCP_CONNECTIONS.saturating_mul(size_of::<MIB_TCP6ROW_OWNER_PID>()));
        if size as usize > max_size {
            return Err(AppErrorDto::new(
                "network.connection_limit_exceeded",
                "TCP 连接数量超过安全上限",
            ));
        }
        let mut buffer = vec![0u8; size as usize];
        let result = unsafe {
            GetExtendedTcpTable(
                Some(buffer.as_mut_ptr().cast::<c_void>()),
                &mut size,
                true,
                family,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        if result != ERROR_SUCCESS.0 {
            return Err(AppErrorDto::new(
                "network.connection_scan_failed",
                "无法读取 Windows TCP 连接表",
            ));
        }
        buffer.truncate(size as usize);
        Ok(buffer)
    }

    fn enumerate_interfaces(
        client: &WlanClient,
    ) -> AppResult<Vec<windows::Win32::NetworkManagement::WiFi::WLAN_INTERFACE_INFO>> {
        let mut pointer: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
        let result = unsafe { WlanEnumInterfaces(client.handle, None, &mut pointer) };
        if result != ERROR_SUCCESS.0 || pointer.is_null() {
            return Err(wifi_error(result, "无法读取 Windows Wi-Fi 网卡"));
        }
        let memory = WlanMemory(pointer.cast());
        let count = unsafe { (*pointer).dwNumberOfItems as usize };
        if count > MAX_WIFI_INTERFACES {
            return Err(AppErrorDto::new(
                "network.wifi_limit_exceeded",
                "Wi-Fi 网卡数量超过安全上限",
            ));
        }
        let mut interfaces = Vec::with_capacity(count);
        for index in 0..count {
            interfaces.push(unsafe { *(*pointer).InterfaceInfo.as_ptr().add(index) });
        }
        drop(memory);
        Ok(interfaces)
    }

    fn profile_names(handle: HANDLE, guid: &GUID) -> AppResult<Vec<String>> {
        let mut pointer: *mut WLAN_PROFILE_INFO_LIST = null_mut();
        let result = unsafe { WlanGetProfileList(handle, guid, None, &mut pointer) };
        if result != ERROR_SUCCESS.0 || pointer.is_null() {
            return Err(wifi_error(result, "无法读取已保存的 Wi-Fi"));
        }
        let memory = WlanMemory(pointer.cast());
        let count = unsafe { (*pointer).dwNumberOfItems as usize };
        if count > MAX_WIFI_PROFILES {
            return Err(AppErrorDto::new(
                "network.wifi_limit_exceeded",
                "已保存 Wi-Fi 数量超过安全上限",
            ));
        }
        let mut names = Vec::with_capacity(count);
        for index in 0..count {
            let profile = unsafe { *(*pointer).ProfileInfo.as_ptr().add(index) };
            names.push(wide_array(&profile.strProfileName));
        }
        drop(memory);
        Ok(names)
    }

    struct WlanClient {
        handle: HANDLE,
    }

    impl WlanClient {
        fn open() -> AppResult<Self> {
            let mut negotiated = 0u32;
            let mut handle = HANDLE::default();
            let result = unsafe { WlanOpenHandle(2, None, &mut negotiated, &mut handle) };
            if result != ERROR_SUCCESS.0 {
                return Err(wifi_error(result, "无法连接 Windows WLAN 服务"));
            }
            Ok(Self { handle })
        }
    }

    impl Drop for WlanClient {
        fn drop(&mut self) {
            let _ = unsafe { WlanCloseHandle(self.handle, None) };
        }
    }

    struct WlanMemory(*const c_void);

    impl Drop for WlanMemory {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WlanFreeMemory(self.0) };
            }
        }
    }

    struct WlanSecretMemory(PWSTR);

    impl Drop for WlanSecretMemory {
        fn drop(&mut self) {
            if self.0.is_null() {
                return;
            }
            let mut length = 0usize;
            unsafe {
                while length < MAX_WIFI_PROFILE_XML_CHARS && *self.0.0.add(length) != 0 {
                    length += 1;
                }
                std::slice::from_raw_parts_mut(self.0.0, length).zeroize();
                WlanFreeMemory(self.0.0.cast());
            }
        }
    }

    fn extract_key_material(xml: &str) -> Option<Zeroizing<String>> {
        let start = xml.find("<keyMaterial>")? + "<keyMaterial>".len();
        let end = xml[start..].find("</keyMaterial>")? + start;
        let source = &xml[start..end];
        let mut value = Zeroizing::new(String::with_capacity(source.len()));
        let mut index = 0usize;
        while index < source.len() {
            let remainder = &source[index..];
            let entity = [
                ("&amp;", '&'),
                ("&lt;", '<'),
                ("&gt;", '>'),
                ("&quot;", '"'),
                ("&apos;", '\''),
            ]
            .into_iter()
            .find(|(entity, _)| remainder.starts_with(entity));
            if let Some((entity, character)) = entity {
                value.push(character);
                index += entity.len();
            } else {
                let character = remainder.chars().next()?;
                value.push(character);
                index += character.len_utf8();
            }
        }
        (!value.is_empty()).then_some(value)
    }

    fn guid_string(guid: GUID) -> String {
        format!(
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            guid.data1,
            guid.data2,
            guid.data3,
            guid.data4[0],
            guid.data4[1],
            guid.data4[2],
            guid.data4[3],
            guid.data4[4],
            guid.data4[5],
            guid.data4[6],
            guid.data4[7]
        )
    }

    fn wide_array(value: &[u16]) -> String {
        let length = value
            .iter()
            .position(|character| *character == 0)
            .unwrap_or(value.len());
        String::from_utf16_lossy(&value[..length])
    }

    fn wide_nul(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn rate(bytes: u64, seconds: f64) -> u64 {
        (bytes as f64 / seconds).clamp(0.0, u64::MAX as f64) as u64
    }

    fn route_metric(ipv4: u32, ipv6: u32) -> u32 {
        match ((ipv4 > 0).then_some(ipv4), (ipv6 > 0).then_some(ipv6)) {
            (Some(ipv4), Some(ipv6)) => ipv4.min(ipv6),
            (Some(metric), None) | (None, Some(metric)) => metric,
            (None, None) => u32::MAX,
        }
    }

    fn redact_proxy_credentials(value: &str) -> String {
        let Ok(mut url) = reqwest::Url::parse(value) else {
            return value.to_string();
        };
        if !url.username().is_empty() || url.password().is_some() {
            let _ = url.set_username("");
            let _ = url.set_password(None);
        }
        url.to_string()
    }

    fn adapter_kind(if_type: u32) -> NetworkAdapterKind {
        match if_type {
            IF_TYPE_ETHERNET_CSMACD => NetworkAdapterKind::Ethernet,
            IF_TYPE_IEEE80211 => NetworkAdapterKind::Wifi,
            IF_TYPE_TUNNEL => NetworkAdapterKind::Tunnel,
            IF_TYPE_SOFTWARE_LOOPBACK => NetworkAdapterKind::Virtual,
            _ => NetworkAdapterKind::Other,
        }
    }

    fn adapter_kind_from_name(name: &str) -> NetworkAdapterKind {
        let name = name.to_ascii_lowercase();
        if name.contains("wi-fi") || name.contains("wifi") || name.contains("wlan") {
            NetworkAdapterKind::Wifi
        } else if name.contains("ethernet") || name.contains("以太网") {
            NetworkAdapterKind::Ethernet
        } else if name.contains("tunnel") || name.contains("vpn") {
            NetworkAdapterKind::Tunnel
        } else if name.contains("virtual") || name.contains("vethernet") {
            NetworkAdapterKind::Virtual
        } else {
            NetworkAdapterKind::Other
        }
    }

    fn adapter_status(status: InterfaceOperationalState) -> NetworkAdapterStatus {
        match status {
            InterfaceOperationalState::Up => NetworkAdapterStatus::Up,
            InterfaceOperationalState::Down | InterfaceOperationalState::NotPresent => {
                NetworkAdapterStatus::Down
            }
            InterfaceOperationalState::Dormant
            | InterfaceOperationalState::Testing
            | InterfaceOperationalState::LowerLayerDown => NetworkAdapterStatus::Dormant,
            _ => NetworkAdapterStatus::Unknown,
        }
    }

    fn adapter_status_code(status: i32) -> NetworkAdapterStatus {
        match status {
            1 => NetworkAdapterStatus::Up,
            2 | 6 => NetworkAdapterStatus::Down,
            3 | 5 | 7 => NetworkAdapterStatus::Dormant,
            _ => NetworkAdapterStatus::Unknown,
        }
    }

    fn adapter_status_rank(status: NetworkAdapterStatus) -> u8 {
        match status {
            NetworkAdapterStatus::Up => 0,
            NetworkAdapterStatus::Dormant => 1,
            NetworkAdapterStatus::Unknown => 2,
            NetworkAdapterStatus::Down => 3,
        }
    }

    fn is_user_facing_adapter(adapter: &NetworkAdapterSnapshot) -> bool {
        if !matches!(
            adapter.kind,
            NetworkAdapterKind::Ethernet | NetworkAdapterKind::Wifi
        ) {
            return false;
        }
        let identity = format!("{} {}", adapter.name, adapter.description).to_ascii_lowercase();
        const VIRTUAL_MARKERS: &[&str] = &[
            "loopback",
            "pseudo-interface",
            "virtual",
            "vethernet",
            "hyper-v",
            "vmware",
            "virtualbox",
            "wintun",
            "wireguard",
            "tailscale",
            "tap-windows",
            "npcap",
        ];
        !VIRTUAL_MARKERS
            .iter()
            .any(|marker| identity.contains(marker))
    }

    fn primary_adapter_rank(
        adapter: &NetworkAdapterSnapshot,
        config: Option<&AdapterConfig>,
    ) -> (u8, u8, u8, u32, u8) {
        let has_usable_address = adapter.addresses.iter().any(|value| {
            value
                .split('/')
                .next()
                .and_then(|address| address.parse::<IpAddr>().ok())
                .is_some_and(|address| !address.is_loopback() && !address.is_unspecified())
        });
        (
            adapter_status_rank(adapter.status),
            u8::from(adapter.gateways.is_empty()),
            u8::from(!has_usable_address),
            config.map_or(u32::MAX, |value| value.route_metric),
            match adapter.kind {
                NetworkAdapterKind::Ethernet => 0,
                NetworkAdapterKind::Wifi => 1,
                _ => 2,
            },
        )
    }

    fn wifi_error(code: u32, message: &'static str) -> AppErrorDto {
        tracing::warn!(windows_error = code, "WLAN operation failed");
        AppErrorDto::new("network.wifi_unavailable", message)
    }
}

#[cfg(not(windows))]
mod implementation {
    use std::net::{Ipv4Addr, Ipv6Addr};
    use std::time::Duration;

    use super::*;

    pub struct PlatformNetworkSampler;

    impl PlatformNetworkSampler {
        pub fn new() -> Self {
            Self
        }

        pub fn sample(&mut self) -> AppResult<NetworkTrafficSnapshot> {
            Err(AppErrorDto::new(
                "network.windows_required",
                "网络监控当前仅支持 Windows",
            ))
        }
    }

    pub fn collect_proxy() -> NetworkProxySnapshot {
        NetworkProxySnapshot {
            enabled: false,
            source: "当前平台不支持".to_string(),
            server: None,
            auto_config_url: None,
            bypass: None,
        }
    }

    pub fn list_wifi_profiles() -> AppResult<Vec<WifiProfileRecord>> {
        Err(AppErrorDto::new(
            "network.windows_required",
            "Wi-Fi 密码复制当前仅支持 Windows",
        ))
    }

    pub fn copy_wifi_password(_target: &WifiProfileRecord, _owner: isize) -> AppResult<()> {
        Err(AppErrorDto::new(
            "network.windows_required",
            "Wi-Fi 密码复制当前仅支持 Windows",
        ))
    }

    pub fn ping_ipv4(_address: Ipv4Addr, _timeout: Duration) -> AppResult<u32> {
        Err(AppErrorDto::new(
            "network.windows_required",
            "ICMP Ping 当前仅支持 Windows",
        ))
    }

    pub fn ping_ipv6(_address: Ipv6Addr, _timeout: Duration) -> AppResult<u32> {
        Err(AppErrorDto::new(
            "network.windows_required",
            "ICMPv6 Ping 当前仅支持 Windows",
        ))
    }
}

pub use implementation::*;

impl Default for PlatformNetworkSampler {
    fn default() -> Self {
        Self::new()
    }
}
