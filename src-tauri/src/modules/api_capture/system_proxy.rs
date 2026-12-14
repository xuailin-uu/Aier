//! One current-user proxy lease. The encrypted journal survives an unclean exit.
use super::error;
use crate::{
    error::AppResult,
    infrastructure::protection::{DataProtector, UserDataProtector},
};
use serde::{Deserialize, Serialize};
use std::{io::Write, net::SocketAddr, path::Path};
use zeroize::Zeroizing;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub flags: u32,
    pub server: String,
    pub bypass: String,
    pub pac: String,
}
pub trait SystemSettings {
    fn read(&self) -> AppResult<Settings>;
    fn write(&self, settings: &Settings) -> AppResult<()>;
}
pub struct WindowsSettings;
impl SystemSettings for WindowsSettings {
    fn read(&self) -> AppResult<Settings> {
        #[cfg(windows)]
        {
            crate::infrastructure::platform::windows::capture_proxy::read()
        }
        #[cfg(not(windows))]
        {
            Err(error("proxy_unsupported", "系统代理接管仅支持 Windows"))
        }
    }
    fn write(&self, settings: &Settings) -> AppResult<()> {
        #[cfg(windows)]
        {
            crate::infrastructure::platform::windows::capture_proxy::write(settings)
        }
        #[cfg(not(windows))]
        {
            let _ = settings;
            Err(error("proxy_unsupported", "系统代理接管仅支持 Windows"))
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u8,
    original: Settings,
    installed: Settings,
}
fn journal_error() -> crate::error::AppErrorDto {
    error(
        "proxy_backup_failed",
        "无法读取或保存系统代理备份，未启动捕获",
    )
}

pub struct ProxyLease {
    _lock: std::fs::File,
}
impl ProxyLease {
    fn acquire(path: &Path) -> AppResult<Self> {
        let parent = path.parent().ok_or_else(journal_error)?;
        std::fs::create_dir_all(parent).map_err(|_| journal_error())?;
        let lock_path = path.with_extension("lock");
        if let Ok(meta) = std::fs::symlink_metadata(&lock_path)
            && !meta.is_file()
        {
            return Err(journal_error());
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)
            .map_err(|_| journal_error())?;
        file.try_lock().map_err(|_| {
            error(
                "proxy_owned",
                "系统代理正由另一个应用实例接管，请先停止该实例的捕获",
            )
        })?;
        Ok(Self { _lock: file })
    }
    pub fn restore(self, path: &Path) -> AppResult<()> {
        recover_with(path, &WindowsSettings, &UserDataProtector)
    }
}
pub fn recover(path: &Path) -> AppResult<()> {
    if !path.try_exists().map_err(|_| journal_error())? {
        return Ok(());
    }
    ProxyLease::acquire(path)?.restore(path)
}
fn recover_with(
    path: &Path,
    system: &impl SystemSettings,
    protector: &impl DataProtector,
) -> AppResult<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(journal_error()),
    };
    if !meta.is_file() || meta.len() > 128 * 1024 {
        return Err(journal_error());
    }
    let plain =
        Zeroizing::new(protector.unprotect(&std::fs::read(path).map_err(|_| journal_error())?)?);
    let journal: Journal = serde_json::from_slice(&plain).map_err(|_| journal_error())?;
    if journal.version != 1 {
        return Err(journal_error());
    }
    // A user or another proxy application may have changed the settings. Never overwrite it.
    let current = system.read()?;
    // The values may already be restored while the WinINet refresh failed.
    // Reapplying identical original values retries that client notification.
    if current == journal.installed || current == journal.original {
        system
            .write(&journal.original)
            .map_err(|_| error("proxy_restore_failed", "系统代理还原失败，请重试停止捕获"))?;
        if system.read()? != journal.original {
            return Err(error(
                "proxy_restore_failed",
                "系统代理还原未生效，请重试停止捕获",
            ));
        }
    }
    std::fs::remove_file(path).map_err(|_| journal_error())
}

pub struct Plan {
    original: Settings,
    installed: Settings,
    pub upstream: Upstream,
}
impl Plan {
    pub fn prepare(address: SocketAddr) -> AppResult<Self> {
        Self::from_settings(WindowsSettings.read()?, address)
    }
    fn from_settings(original: Settings, address: SocketAddr) -> AppResult<Self> {
        if original.flags & 4 != 0 || (original.flags & 8 != 0 && original.flags & 2 == 0) {
            return Err(error(
                "proxy_auto_config",
                "当前使用自动代理配置，请关闭自动接管并在客户端指定捕获代理",
            ));
        }
        let upstream = Upstream::from_settings(&original, address)?;
        Ok(Self {
            original,
            installed: Settings {
                flags: 3,
                server: address.to_string(),
                bypass: String::new(),
                pac: String::new(),
            },
            upstream,
        })
    }
    pub fn activate(self, path: &Path) -> AppResult<ProxyLease> {
        let lease = ProxyLease::acquire(path)?;
        self.activate_with(path, &WindowsSettings, &UserDataProtector)?;
        Ok(lease)
    }
    fn activate_with(
        self,
        path: &Path,
        system: &impl SystemSettings,
        protector: &impl DataProtector,
    ) -> AppResult<()> {
        if system.read()? != self.original {
            return Err(error(
                "proxy_changed",
                "系统代理已被其他应用修改，请重新启动捕获",
            ));
        }
        let journal = Journal {
            version: 1,
            original: self.original,
            installed: self.installed,
        };
        let plain = Zeroizing::new(serde_json::to_vec(&journal).map_err(|_| journal_error())?);
        let encrypted = protector.protect(&plain)?;
        if encrypted.len() > 128 * 1024 {
            return Err(journal_error());
        }
        let parent = path.parent().ok_or_else(journal_error)?;
        std::fs::create_dir_all(parent).map_err(|_| journal_error())?;
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|_| journal_error())?;
        temp.write_all(&encrypted).map_err(|_| journal_error())?;
        temp.as_file().sync_all().map_err(|_| journal_error())?;
        temp.persist_noclobber(path).map_err(|_| journal_error())?;
        let result = system.write(&journal.installed).and_then(|()| {
            if system.read()? == journal.installed {
                Ok(())
            } else {
                Err(error("proxy_changed", "系统代理接管未生效，捕获未启动"))
            }
        });
        if result.is_err() {
            recover_with(path, system, protector)?;
        }
        result
    }
}

#[derive(Clone, Default)]
pub struct Upstream {
    http: Option<String>,
    https: Option<String>,
    bypass: Vec<String>,
}
impl Upstream {
    pub(super) fn from_settings(settings: &Settings, address: SocketAddr) -> AppResult<Self> {
        if settings.flags & 2 == 0 {
            return Ok(Self::default());
        }
        let mut upstream = Self {
            bypass: settings
                .bypass
                .split(';')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
            ..Self::default()
        };
        for item in settings
            .server
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let (scheme, endpoint) = item.split_once('=').unwrap_or(("", item));
            if !["", "http", "https"].contains(&scheme) {
                continue;
            }
            let endpoint = if endpoint.contains("://") {
                endpoint.to_owned()
            } else {
                format!("http://{endpoint}")
            };
            let url = reqwest::Url::parse(&endpoint)
                .map_err(|_| error("proxy_upstream_invalid", "现有系统代理格式无效"))?;
            if url.scheme() != "http"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.path() != "/"
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err(error(
                    "proxy_upstream_unsupported",
                    "现有代理不支持自动串联，请关闭自动接管并手动指定捕获代理",
                ));
            }
            if url.port_or_known_default() == Some(address.port())
                && (url.host_str() == Some(&address.ip().to_string())
                    || matches!(url.host_str(), Some("localhost" | "127.0.0.1")))
            {
                return Err(error("proxy_loop", "现有代理指向捕获端口，请先还原原代理"));
            }
            if scheme.is_empty() || scheme == "http" {
                upstream.http = Some(endpoint.clone());
            }
            if scheme.is_empty() || scheme == "https" {
                upstream.https = Some(endpoint);
            }
        }
        if upstream.http.is_none() && upstream.https.is_none() {
            return Err(error(
                "proxy_upstream_unsupported",
                "现有代理未提供 HTTP/HTTPS 上游，请关闭自动接管并手动指定捕获代理",
            ));
        }
        Ok(upstream)
    }
    fn bypasses(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        self.bypass.iter().any(|pattern| {
            if pattern == "<local>" {
                return !host.contains('.');
            }
            wildcard(pattern.as_bytes(), host.as_bytes())
        })
    }
    pub(crate) fn endpoint(&self, scheme: &str, host: &str) -> Option<&str> {
        if self.bypasses(host) {
            return None;
        }
        match scheme {
            "https" => self.https.as_deref(),
            "http" => self.http.as_deref(),
            _ => None,
        }
    }
    pub fn configure(&self, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
        let upstream = self.clone();
        builder.proxy(reqwest::Proxy::custom(move |url| {
            upstream
                .endpoint(url.scheme(), url.host_str().unwrap_or(""))
                .map(str::to_owned)
        }))
    }
    pub async fn tunnel(&self, host: &str, port: u16) -> std::io::Result<tokio::net::TcpStream> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let Some(endpoint) = self.endpoint("https", host) else {
            let socket = tokio::net::TcpStream::connect((host, port)).await?;
            socket.set_nodelay(true)?;
            return Ok(socket);
        };
        let url = reqwest::Url::parse(endpoint).map_err(std::io::Error::other)?;
        let mut socket = tokio::net::TcpStream::connect((
            url.host_str().unwrap_or(""),
            url.port_or_known_default().unwrap_or(80),
        ))
        .await?;
        let authority = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        socket.set_nodelay(true)?;
        socket
            .write_all(
                format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes(),
            )
            .await?;
        // Do not over-read bytes belonging to the TLS tunnel. The outer caller imposes a 10s timeout.
        let mut headers = Vec::with_capacity(1024);
        while headers.len() < 16 * 1024 {
            headers.push(socket.read_u8().await?);
            if headers.ends_with(b"\r\n\r\n") {
                let status = headers.split(|b| *b == b' ').nth(1);
                return if status == Some(b"200") {
                    Ok(socket)
                } else {
                    Err(std::io::Error::other("Upstream CONNECT rejected"))
                };
            }
        }
        Err(std::io::Error::other("Upstream CONNECT headers too large"))
    }
}
fn wildcard(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t, mut star, mut retry) = (0, 0, None, 0);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == b'?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            p += 1;
            retry = t;
        } else if let Some(s) = star {
            p = s + 1;
            retry += 1;
            t = retry;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::protection::TestDataProtector;
    use std::cell::{Cell, RefCell};
    struct Fake {
        state: RefCell<Settings>,
        fail_next: Cell<bool>,
        ignore_next_write: Cell<bool>,
        writes: Cell<u32>,
    }
    impl Fake {
        fn new() -> Self {
            Self {
                state: RefCell::new(Settings {
                    flags: 3,
                    server: "127.0.0.1:7897".into(),
                    bypass: "<local>;*.internal;127.*".into(),
                    pac: String::new(),
                }),
                fail_next: Cell::new(false),
                ignore_next_write: Cell::new(false),
                writes: Cell::new(0),
            }
        }
    }
    impl SystemSettings for Fake {
        fn read(&self) -> AppResult<Settings> {
            Ok(self.state.borrow().clone())
        }
        fn write(&self, settings: &Settings) -> AppResult<()> {
            self.writes.set(self.writes.get() + 1);
            if !self.ignore_next_write.replace(false) {
                *self.state.borrow_mut() = settings.clone();
            }
            if self.fail_next.replace(false) {
                Err(error("test", "notification failed after write"))
            } else {
                Ok(())
            }
        }
    }
    fn address() -> SocketAddr {
        "192.168.1.6:9000".parse().unwrap()
    }
    #[test]
    fn exclusive_proxy_lease_blocks_second_instance_and_releases_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proxy.dpapi");
        let lease = ProxyLease::acquire(&path).unwrap();
        assert!(ProxyLease::acquire(&path).is_err());
        drop(lease);
        assert!(ProxyLease::acquire(&path).is_ok());
    }
    #[test]
    fn encrypted_backup_recovers_after_restart_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proxy.dpapi");
        let system = Fake::new();
        let original = system.read().unwrap();
        Plan::from_settings(original.clone(), address())
            .unwrap()
            .activate_with(&path, &system, &TestDataProtector)
            .unwrap();
        assert!(serde_json::from_slice::<Journal>(&std::fs::read(&path).unwrap()).is_err());
        assert_eq!(system.read().unwrap().server, "192.168.1.6:9000");
        recover_with(&path, &system, &TestDataProtector).unwrap();
        assert!(system.read().unwrap() == original);
        assert!(!path.exists());
        recover_with(&path, &system, &TestDataProtector).unwrap();
    }
    #[test]
    fn oversized_backup_is_rejected_before_proxy_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proxy.dpapi");
        let system = Fake::new();
        system.state.borrow_mut().flags = 1;
        system.state.borrow_mut().bypass = "x".repeat(128 * 1024);
        let original = system.read().unwrap();
        assert!(
            Plan::from_settings(original.clone(), address())
                .unwrap()
                .activate_with(&path, &system, &TestDataProtector)
                .is_err()
        );
        assert_eq!(system.writes.get(), 0);
        assert!(!path.exists());
        assert!(system.read().unwrap() == original);
    }
    #[test]
    fn activation_failure_rolls_back_a_partially_applied_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proxy.dpapi");
        let system = Fake::new();
        let original = system.read().unwrap();
        system.fail_next.set(true);
        assert!(
            Plan::from_settings(original.clone(), address())
                .unwrap()
                .activate_with(&path, &system, &TestDataProtector)
                .is_err()
        );
        assert!(system.read().unwrap() == original);
        assert!(!path.exists());
    }
    #[test]
    fn activation_requires_capture_settings_in_readback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proxy.dpapi");
        let system = Fake::new();
        let original = system.read().unwrap();
        system.ignore_next_write.set(true);
        let error = Plan::from_settings(original.clone(), address())
            .unwrap()
            .activate_with(&path, &system, &TestDataProtector)
            .unwrap_err();

        assert_eq!(error.code, "capture.proxy_changed");
        assert!(system.read().unwrap() == original);
        assert!(!path.exists());
    }
    #[test]
    fn restore_failure_retains_backup_for_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proxy.dpapi");
        let system = Fake::new();
        Plan::from_settings(system.read().unwrap(), address())
            .unwrap()
            .activate_with(&path, &system, &TestDataProtector)
            .unwrap();
        system.fail_next.set(true);
        assert!(recover_with(&path, &system, &TestDataProtector).is_err());
        assert!(path.exists());
        recover_with(&path, &system, &TestDataProtector).unwrap();
        assert!(!path.exists());
        assert_eq!(
            system.writes.get(),
            3,
            "retry must refresh clients even when the original values were already restored"
        );
    }
    #[test]
    fn never_overwrites_external_changes_during_start_or_stop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proxy.dpapi");
        let system = Fake::new();
        let plan = Plan::from_settings(system.read().unwrap(), address()).unwrap();
        system.state.borrow_mut().server = "127.0.0.1:8080".into();
        assert!(
            plan.activate_with(&path, &system, &TestDataProtector)
                .is_err()
        );
        assert!(!path.exists());
        Plan::from_settings(system.read().unwrap(), address())
            .unwrap()
            .activate_with(&path, &system, &TestDataProtector)
            .unwrap();
        system.state.borrow_mut().server = "127.0.0.1:8081".into();
        recover_with(&path, &system, &TestDataProtector).unwrap();
        assert_eq!(system.read().unwrap().server, "127.0.0.1:8081");
    }
    #[test]
    fn preserves_protocol_mapping_and_bypass_and_rejects_loops_or_pac() {
        let mut settings = Fake::new().read().unwrap();
        settings.server = "http=127.0.0.1:7897;https=127.0.0.1:7898;socks=127.0.0.1:7899".into();
        let plan = Plan::from_settings(settings.clone(), address()).unwrap();
        assert_eq!(
            plan.upstream.endpoint("http", "example.test"),
            Some("http://127.0.0.1:7897")
        );
        assert_eq!(
            plan.upstream.endpoint("https", "example.test"),
            Some("http://127.0.0.1:7898")
        );
        for host in ["LOCALHOST", "host.internal", "127.0.0.1"] {
            assert!(plan.upstream.endpoint("https", host).is_none());
        }
        settings.server = "127.0.0.1:9000".into();
        assert!(Plan::from_settings(settings.clone(), address()).is_err());
        settings.server = "socks=127.0.0.1:7897".into();
        assert!(Plan::from_settings(settings.clone(), address()).is_err());
        settings.flags = 4;
        assert!(Plan::from_settings(settings, address()).is_err());
    }
    #[test]
    fn corrupted_or_unknown_backup_is_retained_without_mutating_proxy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proxy.dpapi");
        let system = Fake::new();
        let original = system.read().unwrap();
        std::fs::write(&path, b"broken").unwrap();
        assert!(recover_with(&path, &system, &TestDataProtector).is_err());
        assert!(path.exists());
        assert!(system.read().unwrap() == original);
    }
    #[tokio::test]
    async fn http_and_connect_use_original_upstream() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            for connect in [false, true] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await.unwrap());
                }
                let request = String::from_utf8(request).unwrap();
                if connect {
                    assert!(request.starts_with("CONNECT example.test:443 HTTP/1.1"));
                    socket
                        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\npayload")
                        .await
                        .unwrap();
                } else {
                    assert!(request.starts_with("GET http://example.test/items HTTP/1.1"));
                    socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        )
                        .await
                        .unwrap();
                }
            }
        });
        let upstream = Upstream::from_settings(
            &Settings {
                flags: 3,
                server: endpoint.to_string(),
                ..Default::default()
            },
            address(),
        )
        .unwrap();
        let client = upstream
            .configure(reqwest::Client::builder().no_proxy())
            .build()
            .unwrap();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            client.get("http://example.test/items").send(),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result.text().await.unwrap(), "ok");
        let mut tunnel = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            upstream.tunnel("example.test", 443),
        )
        .await
        .unwrap()
        .unwrap();
        let mut body = [0; 7];
        tunnel.read_exact(&mut body).await.unwrap();
        assert_eq!(&body, b"payload");
        task.await.unwrap();
    }
}

/// Read-only snapshot. Sending a collection request never installs a proxy lease.
pub(crate) fn read_upstream(address: Option<SocketAddr>) -> AppResult<Upstream> {
    #[cfg(windows)]
    {
        let settings = WindowsSettings.read()?;
        let address = address.unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], 0)));
        Plan::from_settings(settings, address).map(|plan| plan.upstream)
    }
    #[cfg(not(windows))]
    {
        let _ = address;
        Ok(Upstream::default())
    }
}
