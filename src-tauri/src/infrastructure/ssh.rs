use crate::{
    contracts::{
        DirectoryEntry, DirectoryListing, DirectoryLocation, SaveTextFileResponse, TextFileContent,
        TextFileEncoding,
    },
    error::{AppErrorDto, AppResult},
    modules::terminal_connections::{
        ConnectionTestResult, PreparedAuthentication, PreparedSshAsset,
    },
};
use parking_lot::Mutex;
use russh::{
    ChannelMsg, ChannelStream, client,
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate},
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    future::Future,
    net::{Shutdown, SocketAddr},
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf},
    net::{TcpListener, TcpStream},
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

pub const TEST_TIMEOUT: Duration = Duration::from_secs(15);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);
const SFTP_START_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_SFTP_PACKET_BYTES: usize = 256 * 1024;
const MAX_REMOTE_DIRECTORY_ENTRIES: usize = 4096;
const MAX_REMOTE_PATH_BYTES: usize = 4096;
const MAX_REMOTE_NAME_BYTES: usize = 1024;

const SFTP_INIT: u8 = 1;
const SFTP_VERSION: u8 = 2;
const SFTP_OPEN: u8 = 3;
const SFTP_CLOSE: u8 = 4;
const SFTP_READ: u8 = 5;
const SFTP_WRITE: u8 = 6;
const SFTP_LSTAT: u8 = 7;
const SFTP_OPENDIR: u8 = 11;
const SFTP_READDIR: u8 = 12;
const SFTP_REMOVE: u8 = 13;
const SFTP_MKDIR: u8 = 14;
const SFTP_RMDIR: u8 = 15;
const SFTP_REALPATH: u8 = 16;
const SFTP_STAT: u8 = 17;
const SFTP_RENAME: u8 = 18;
const SFTP_STATUS: u8 = 101;
const SFTP_HANDLE: u8 = 102;
const SFTP_DATA: u8 = 103;
const SFTP_NAME: u8 = 104;
const SFTP_ATTRS: u8 = 105;

const SFTP_STATUS_OK: u32 = 0;
const SFTP_STATUS_EOF: u32 = 1;
const SFTP_STATUS_NO_SUCH_FILE: u32 = 2;
const SFTP_STATUS_PERMISSION_DENIED: u32 = 3;
const SFTP_STATUS_UNSUPPORTED: u32 = 8;

const SFTP_OPEN_READ: u32 = 0x0000_0001;
const SFTP_OPEN_WRITE: u32 = 0x0000_0002;
const SFTP_OPEN_CREATE: u32 = 0x0000_0008;
const SFTP_OPEN_TRUNCATE: u32 = 0x0000_0010;
const SFTP_OPEN_EXCLUSIVE: u32 = 0x0000_0020;

const SFTP_ATTR_SIZE: u32 = 0x0000_0001;
const SFTP_ATTR_UID_GID: u32 = 0x0000_0002;
const SFTP_ATTR_PERMISSIONS: u32 = 0x0000_0004;
const SFTP_ATTR_ACMODTIME: u32 = 0x0000_0008;
const SFTP_ATTR_EXTENDED: u32 = 0x8000_0000;
const SFTP_MODE_TYPE_MASK: u32 = 0o170000;
const SFTP_MODE_DIRECTORY: u32 = 0o040000;
const SFTP_MODE_REGULAR: u32 = 0o100000;
const SFTP_MODE_SYMLINK: u32 = 0o120000;
const REMOTE_TRANSFER_CHUNK_BYTES: usize = 64 * 1024;
const MAX_REMOTE_TRANSFER_ENTRIES: u32 = 10_000;
const MAX_REMOTE_TRANSFER_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_REMOTE_TRANSFER_DEPTH: usize = 64;
const MAX_SCP_LINE_BYTES: usize = 4096;
const MAX_REMOTE_TEXT_FILE_BYTES: u64 = 4 * 1024 * 1024;
const TEXT_READ_WINDOW: usize = 8;
const REMOTE_METRICS_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_REMOTE_METRICS_OUTPUT_BYTES: usize = 16 * 1024;
const REMOTE_PROCESS_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REMOTE_PROCESS_OUTPUT_BYTES: usize = 512 * 1024;
const MAX_REMOTE_PROCESS_ROWS: usize = 2_048;
const REMOTE_PROCESS_LIST_SUCCESS_MARKER: &str = "__TOOLS_DESKTOP_PROCESS_LIST_OK__";
const REMOTE_PROCESS_STOP_SUCCESS_MARKER: &str = "__TOOLS_DESKTOP_PROCESS_STOP_OK__";
const REMOTE_METRICS_COMMAND: &str = r#"export LC_ALL=C
os_version=""
if [ -r /etc/os-release ]; then
  os_version=$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release 2>/dev/null | head -n 1 | tr -d '"')
fi
if [ -z "$os_version" ]; then os_version=$(uname -sr 2>/dev/null); fi
cpu_cores=$(getconf _NPROCESSORS_ONLN 2>/dev/null)
if [ -z "$cpu_cores" ]; then cpu_cores=$(nproc 2>/dev/null); fi
if [ -z "$cpu_cores" ]; then cpu_cores=$(sysctl -n hw.ncpu 2>/dev/null); fi
uptime_seconds=$(awk '{ printf "%.0f", $1 }' /proc/uptime 2>/dev/null)
cpu_sample() {
  awk '/^cpu[[:space:]]/ { total=0; for (i=2; i<=NF; i++) total += $i; idle=$5+$6; printf "%.0f %.0f", total, idle; exit }' /proc/stat 2>/dev/null
}
cpu_sample_a=$(cpu_sample)
if [ -n "$cpu_sample_a" ]; then sleep 0.2 2>/dev/null; fi
cpu_sample_b=$(cpu_sample)
memory=$(awk '
  /^MemTotal:/ { total=$2*1024 }
  /^MemFree:/ { free=$2*1024 }
  /^MemAvailable:/ { available=$2*1024 }
  /^Buffers:/ { buffers=$2*1024 }
  /^Cached:/ { cached=$2*1024 }
  END { if (total>0) { if (available<=0) available=free+buffers+cached; used=total-available; if (used<0) used=0; printf "%.0f %.0f", used, total } }
' /proc/meminfo 2>/dev/null)
disk=$(df -Pk / 2>/dev/null | awk 'NR>1 { used=$3*1024; total=$2*1024 } END { if (total>0) printf "%.0f %.0f", used, total }')
printf 'systemVersion=%s\n' "$(printf '%s' "$os_version" | tr '\t\r\n' '   ')"
printf 'cpuCores=%s\n' "$cpu_cores"
printf 'uptimeSeconds=%s\n' "$uptime_seconds"
printf 'cpuSampleA=%s\n' "$cpu_sample_a"
printf 'cpuSampleB=%s\n' "$cpu_sample_b"
printf 'memory=%s\n' "$memory"
printf 'disk=%s\n' "$disk"
"#;
const REMOTE_PROCESS_LIST_COMMAND: &str = r#"export LC_ALL=C
current_uid=$(id -u 2>/dev/null) || exit 1
current_user=$(id -un 2>/dev/null) || exit 1
shell_pid=$$
command -v ps >/dev/null 2>&1 || exit 1
command -v awk >/dev/null 2>&1 || exit 1

emit_selected_processes() {
  awk -v shell_pid="$shell_pid" '
    {
      pid=$1
      ppid=$2
      cpu=$3
      rss=$4
      name=$5
      if (pid == shell_pid || ppid == shell_pid) next
      for (i=6; i<=NF; i++) name=name " " $i
      if (pid !~ /^[0-9]+$/ || rss !~ /^[0-9]+$/ || name == "") next
      if (cpu != "-" && cpu !~ /^[0-9]+([.][0-9]+)?$/) next
      if (count >= 2048) exit
      printf "%s\t%s\t%s\t%s\n", pid, cpu, rss, name
      count++
    }
  '
}

emit_uid_processes() {
  awk -v current_uid="$current_uid" -v shell_pid="$shell_pid" '
    {
      uid=$1
      pid=$2
      ppid=$3
      cpu=$4
      rss=$5
      name=$6
      if (uid != current_uid || pid == shell_pid || ppid == shell_pid) next
      for (i=7; i<=NF; i++) name=name " " $i
      if (pid !~ /^[0-9]+$/ || rss !~ /^[0-9]+$/ || name == "") next
      if (cpu != "-" && cpu !~ /^[0-9]+([.][0-9]+)?$/) next
      if (count >= 2048) exit
      printf "%s\t%s\t%s\t%s\n", pid, cpu, rss, name
      count++
    }
  '
}

emit_user_processes() {
  awk -v current_user="$current_user" -v current_uid="$current_uid" -v shell_pid="$shell_pid" '
    {
      user=$1
      pid=$2
      ppid=$3
      cpu=$4
      rss=$5
      name=$6
      if (user != current_user && user != current_uid) next
      if (pid == shell_pid || ppid == shell_pid) next
      for (i=7; i<=NF; i++) name=name " " $i
      if (pid !~ /^[0-9]+$/ || rss !~ /^[0-9]+$/ || name == "") next
      if (cpu != "-" && cpu !~ /^[0-9]+([.][0-9]+)?$/) next
      if (count >= 2048) exit
      printf "%s\t%s\t%s\t%s\n", pid, cpu, rss, name
      count++
    }
  '
}

if ps -u "$current_user" -o pid=,ppid=,pcpu=,rss=,comm= >/dev/null 2>&1; then
  ps -u "$current_user" -o pid=,ppid=,pcpu=,rss=,comm= 2>/dev/null | emit_selected_processes
  printf '%s\n' '__TOOLS_DESKTOP_PROCESS_LIST_OK__'
  exit 0
fi
if ps -u "$current_user" -o pid=,ppid=,rss=,comm= >/dev/null 2>&1; then
  ps -u "$current_user" -o pid=,ppid=,rss=,comm= 2>/dev/null | awk -v shell_pid="$shell_pid" '
    {
      pid=$1
      ppid=$2
      rss=$3
      name=$4
      if (pid == shell_pid || ppid == shell_pid || pid !~ /^[0-9]+$/ || rss !~ /^[0-9]+$/ || name == "") next
      for (i=5; i<=NF; i++) name=name " " $i
      if (count >= 2048) exit
      printf "%s\t-\t%s\t%s\n", pid, rss, name
      count++
    }
  '
  printf '%s\n' '__TOOLS_DESKTOP_PROCESS_LIST_OK__'
  exit 0
fi
if ps -eo uid=,pid=,ppid=,pcpu=,rss=,comm= >/dev/null 2>&1; then
  ps -eo uid=,pid=,ppid=,pcpu=,rss=,comm= 2>/dev/null | emit_uid_processes
  printf '%s\n' '__TOOLS_DESKTOP_PROCESS_LIST_OK__'
  exit 0
fi
if ps -axo uid=,pid=,ppid=,%cpu=,rss=,comm= >/dev/null 2>&1; then
  ps -axo uid=,pid=,ppid=,%cpu=,rss=,comm= 2>/dev/null | emit_uid_processes
  printf '%s\n' '__TOOLS_DESKTOP_PROCESS_LIST_OK__'
  exit 0
fi
if ps -o user,pid,ppid,pcpu,rss,comm >/dev/null 2>&1; then
  ps -o user,pid,ppid,pcpu,rss,comm 2>/dev/null | emit_user_processes
  printf '%s\n' '__TOOLS_DESKTOP_PROCESS_LIST_OK__'
  exit 0
fi
if ps -o user,pid,ppid,rss,comm >/dev/null 2>&1; then
  ps -o user,pid,ppid,rss,comm 2>/dev/null | awk -v current_user="$current_user" -v current_uid="$current_uid" -v shell_pid="$shell_pid" '
    {
      user=$1
      pid=$2
      ppid=$3
      rss=$4
      name=$5
      if ((user != current_user && user != current_uid) || pid == shell_pid || ppid == shell_pid || pid !~ /^[0-9]+$/ || rss !~ /^[0-9]+$/ || name == "") next
      for (i=6; i<=NF; i++) name=name " " $i
      if (count >= 2048) exit
      printf "%s\t-\t%s\t%s\n", pid, rss, name
      count++
    }
  '
  printf '%s\n' '__TOOLS_DESKTOP_PROCESS_LIST_OK__'
  exit 0
fi
exit 1
"#;

pub fn cancelled() -> AppErrorDto {
    AppErrorDto::new("connection.cancelled", "连接测试已取消")
}
pub fn timed_out() -> AppErrorDto {
    AppErrorDto::new("connection.timeout", "连接测试超时，请检查主机、端口和网络")
}

pub async fn probe_ssh_latency(
    host: &str,
    port: u16,
    timeout: Duration,
    cancellation: CancellationToken,
) -> AppResult<u32> {
    let started = Instant::now();
    let stream = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(cancelled()),
        value = tokio::time::timeout(timeout, tokio::net::TcpStream::connect((host.trim_matches(['[', ']']), port))) => {
            value
                .map_err(|_| timed_out())?
                .map_err(|_| AppErrorDto::new("ssh.connect_failed", "无法连接 SSH 主机，请检查地址、端口和防火墙"))?
        },
    };
    drop(stream);
    Ok(started.elapsed().as_millis().min(u32::MAX as u128) as u32)
}

pub(crate) struct HostVerifier {
    expected: Option<String>,
    observed: Arc<Mutex<Option<String>>>,
    verified_key: Option<Arc<Mutex<Option<String>>>>,
}
impl client::Handler for HostVerifier {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        let accepted = self.expected.as_ref() == Some(&fingerprint);
        *self.observed.lock() = Some(fingerprint);
        if accepted && let Some(verified_key) = &self.verified_key {
            *verified_key.lock() = key.public_key().to_openssh().ok();
        }
        Ok(accepted)
    }
}

// russh owns a spawned session after key exchange starts. Closing a Handle alone
// does not join it. The socket guard interrupts even an incomplete handshake;
// the stream's drop notification is the resource-release barrier.
struct TrackedStream {
    stream: tokio::net::TcpStream,
    _release: StreamRelease,
}
// Fields drop in declaration order: notify only after TcpStream has dropped.
struct StreamRelease(Arc<tokio::sync::Notify>);
impl Drop for StreamRelease {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}
impl AsyncRead for TrackedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}
impl AsyncWrite for TrackedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
struct SocketGuard(std::net::TcpStream);
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

pub async fn test_ssh(
    host: &str,
    port: u16,
    username: &str,
    expected: Option<String>,
    authentication: PreparedAuthentication,
    cancellation: CancellationToken,
) -> AppResult<ConnectionTestResult> {
    let started = Instant::now();
    let deadline = tokio::time::Instant::now() + TEST_TIMEOUT;
    let stream = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(cancelled()),
        value = tokio::time::timeout_at(deadline, tokio::net::TcpStream::connect((host.trim_matches(['[', ']']), port))) => value.map_err(|_| timed_out())?.map_err(|_| AppErrorDto::new("ssh.connect_failed", "无法连接 SSH 主机，请检查地址、端口和防火墙"))?,
    };
    let stream = stream
        .into_std()
        .map_err(|_| AppErrorDto::new("ssh.socket_failed", "无法准备 SSH 连接"))?;
    let guard = SocketGuard(
        stream
            .try_clone()
            .map_err(|_| AppErrorDto::new("ssh.socket_failed", "无法管理 SSH 连接"))?,
    );
    let released = Arc::new(tokio::sync::Notify::new());
    let stream = TrackedStream {
        stream: tokio::net::TcpStream::from_std(stream)
            .map_err(|_| AppErrorDto::new("ssh.socket_failed", "无法准备 SSH 连接"))?,
        _release: StreamRelease(released.clone()),
    };
    let observed = Arc::new(Mutex::new(None));
    let fingerprint = observed.clone();
    let exchange = async {
        let config = client::Config {
            inactivity_timeout: Some(TEST_TIMEOUT),
            window_size: 65536,
            maximum_packet_size: 32768,
            channel_buffer_size: 8,
            ..Default::default()
        };
        let mut session = match client::connect_stream(
            Arc::new(config),
            stream,
            HostVerifier {
                expected: expected.clone(),
                observed,
                verified_key: None,
            },
        )
        .await
        {
            Ok(session) => session,
            Err(_) => {
                if let Some(actual) = fingerprint.lock().clone() {
                    if expected.is_none() {
                        return Ok(ConnectionTestResult::HostVerificationRequired {
                            fingerprint: actual,
                        });
                    }
                    if expected.as_ref() != Some(&actual) {
                        return Err(AppErrorDto::new(
                            "ssh.host_key_changed",
                            "服务器主机指纹与已确认值不一致，连接已阻止",
                        ));
                    }
                }
                return Err(AppErrorDto::new(
                    "ssh.handshake_failed",
                    "SSH 握手失败，请确认服务和算法兼容性",
                ));
            }
        };
        let result = async {
            let authenticated = match authentication {
                PreparedAuthentication::None => session.authenticate_none(username).await,
                PreparedAuthentication::Password(password) => session.authenticate_password(username, password.as_str()).await,
                PreparedAuthentication::PrivateKey(key) => {
                    let hash = session.best_supported_rsa_hash().await.map_err(|_| AppErrorDto::new("ssh.authentication_failed", "无法协商私钥签名算法"))?.flatten();
                    session.authenticate_publickey(username, PrivateKeyWithHashAlg::new(key, hash)).await
                }
            }.map_err(|_| AppErrorDto::new("ssh.authentication_failed", "SSH 认证失败，请检查用户名与凭据"))?;
            if !authenticated.success() { return Err(AppErrorDto::new("ssh.authentication_rejected", "服务器拒绝认证，请检查用户名、密码或私钥；不验证仅适用于允许无凭据登录的服务器")); }
            let channel = session.channel_open_session().await.map_err(|_| AppErrorDto::new("ssh.session_rejected", "认证成功，但服务器拒绝创建 SSH 会话"))?;
            channel.close().await.map_err(|_| AppErrorDto::new("ssh.session_failed", "SSH 会话验证失败"))?;
            Ok(ConnectionTestResult::Connected { elapsed_ms: started.elapsed().as_millis().min(u32::MAX as u128) as u32, fingerprint: fingerprint.lock().clone() })
        }.await;
        let _ = session
            .disconnect(
                russh::Disconnect::ByApplication,
                "Connection test complete",
                "en",
            )
            .await;
        drop(session);
        result
    };
    let result = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(cancelled()),
        value = tokio::time::timeout_at(deadline, exchange) => value.unwrap_or_else(|_| Err(timed_out())),
    };
    drop(guard);
    tokio::time::timeout(CLEANUP_TIMEOUT, released.notified())
        .await
        .map_err(|_| {
            AppErrorDto::new("ssh.cleanup_failed", "连接关闭未完成，请重启应用后再测试")
        })?;
    result
}

pub struct SshTcpTunnelListener {
    listener: Option<TcpListener>,
    local_address: SocketAddr,
    remote_host: String,
    remote_port: u16,
}

pub struct SshTcpTunnel {
    cancellation: CancellationToken,
    task: Option<JoinHandle<AppResult<()>>>,
}

impl SshTcpTunnelListener {
    pub async fn bind(remote_host: &str, remote_port: u16) -> AppResult<Self> {
        if remote_host.is_empty()
            || remote_host.len() > 253
            || remote_port == 0
            || remote_host.chars().any(char::is_control)
        {
            return Err(AppErrorDto::new(
                "database.invalid_input",
                "SSH 转发目标无效",
            ));
        }
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|_| AppErrorDto::new("database.tunnel_failed", "无法创建本地 SSH 转发端口"))?;
        let local_address = listener
            .local_addr()
            .map_err(|_| AppErrorDto::new("database.tunnel_failed", "无法读取本地 SSH 转发端口"))?;
        Ok(Self {
            listener: Some(listener),
            local_address,
            remote_host: remote_host.to_owned(),
            remote_port,
        })
    }

    pub fn local_address(&self) -> SocketAddr {
        self.local_address
    }

    pub async fn start(
        mut self,
        connection: PreparedSshAsset,
        cancellation: CancellationToken,
        timeout: Duration,
    ) -> AppResult<SshTcpTunnel> {
        let deadline = tokio::time::Instant::now() + timeout;
        let stream = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(cancelled()),
            result = tokio::time::timeout_at(deadline, TcpStream::connect((connection.host.trim_matches(['[', ']']), connection.port))) => result
                .map_err(|_| timed_out())?
                .map_err(|_| AppErrorDto::new("ssh.connect_failed", "无法连接 SSH 主机，请检查地址、端口和防火墙"))?,
        };
        let stream = stream
            .into_std()
            .map_err(|_| AppErrorDto::new("ssh.socket_failed", "无法准备 SSH 连接"))?;
        let guard = SocketGuard(
            stream
                .try_clone()
                .map_err(|_| AppErrorDto::new("ssh.socket_failed", "无法管理 SSH 连接"))?,
        );
        let released = Arc::new(tokio::sync::Notify::new());
        let stream = TrackedStream {
            stream: TcpStream::from_std(stream)
                .map_err(|_| AppErrorDto::new("ssh.socket_failed", "无法准备 SSH 连接"))?,
            _release: StreamRelease(released.clone()),
        };
        let observed = Arc::new(Mutex::new(None));
        let fingerprint = observed.clone();
        let expected_fingerprint = connection.host_key_fingerprint.clone();
        let username = connection.username;
        let authentication = connection.authentication;
        let exchange = async {
            let mut session = client::connect_stream(
                Arc::new(client::Config {
                    inactivity_timeout: None,
                    keepalive_interval: Some(Duration::from_secs(30)),
                    keepalive_max: 3,
                    window_size: 1024 * 1024,
                    maximum_packet_size: 32768,
                    channel_buffer_size: 8,
                    nodelay: true,
                    ..Default::default()
                }),
                stream,
                HostVerifier {
                    expected: Some(expected_fingerprint.clone()),
                    observed,
                    verified_key: None,
                },
            )
            .await
            .map_err(|_| {
                if fingerprint
                    .lock()
                    .as_ref()
                    .is_some_and(|actual| actual != &expected_fingerprint)
                {
                    AppErrorDto::new(
                        "ssh.host_key_changed",
                        "服务器主机指纹与已确认值不一致，连接已阻止",
                    )
                } else {
                    AppErrorDto::new(
                        "ssh.handshake_failed",
                        "SSH 握手失败，请确认服务和算法兼容性",
                    )
                }
            })?;
            let authenticated = match authentication {
                PreparedAuthentication::None => session.authenticate_none(&username).await,
                PreparedAuthentication::Password(password) => {
                    session
                        .authenticate_password(&username, password.as_str())
                        .await
                }
                PreparedAuthentication::PrivateKey(key) => {
                    let hash = session
                        .best_supported_rsa_hash()
                        .await
                        .map_err(|_| {
                            AppErrorDto::new("ssh.authentication_failed", "无法协商私钥签名算法")
                        })?
                        .flatten();
                    session
                        .authenticate_publickey(&username, PrivateKeyWithHashAlg::new(key, hash))
                        .await
                }
            }
            .map_err(|_| {
                AppErrorDto::new(
                    "ssh.authentication_failed",
                    "SSH 认证失败，请检查用户名与凭据",
                )
            })?;
            if !authenticated.success() {
                return Err(AppErrorDto::new(
                    "ssh.authentication_rejected",
                    "服务器拒绝 SSH 认证，请检查用户名、密码或私钥",
                ));
            }
            Ok(session)
        };
        let session = tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(cancelled()),
            result = tokio::time::timeout_at(deadline, exchange) => result
                .unwrap_or_else(|_| Err(timed_out())),
        };
        let session = match session {
            Ok(session) => Arc::new(session),
            Err(error) => {
                drop(guard);
                tokio::time::timeout(CLEANUP_TIMEOUT, released.notified())
                    .await
                    .map_err(|_| {
                        AppErrorDto::new("ssh.cleanup_failed", "SSH 隧道连接未能及时释放")
                    })?;
                return Err(error);
            }
        };
        let listener = self
            .listener
            .take()
            .ok_or_else(|| AppErrorDto::new("database.tunnel_failed", "SSH 转发监听器状态无效"))?;
        let remote_host = self.remote_host;
        let remote_port = self.remote_port;
        let worker_cancellation = cancellation.clone();
        let task = tokio::spawn(async move {
            let result = forward_database_tcp(
                listener,
                session.clone(),
                remote_host,
                remote_port,
                worker_cancellation,
            )
            .await;
            let _ = session
                .disconnect(russh::Disconnect::ByApplication, "Tunnel closed", "en")
                .await;
            drop(session);
            drop(guard);
            tokio::time::timeout(CLEANUP_TIMEOUT, released.notified())
                .await
                .map_err(|_| AppErrorDto::new("ssh.cleanup_failed", "SSH 隧道连接未能及时释放"))?;
            result
        });
        Ok(SshTcpTunnel {
            cancellation,
            task: Some(task),
        })
    }
}

impl SshTcpTunnel {
    pub async fn wait(&mut self) -> AppResult<()> {
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        let result = task
            .await
            .map_err(|_| AppErrorDto::new("database.tunnel_failed", "SSH 转发任务意外退出"))?;
        self.task = None;
        result
    }

    pub async fn close(mut self) -> AppResult<()> {
        self.cancellation.cancel();
        self.wait().await
    }
}

impl Drop for SshTcpTunnel {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

async fn forward_database_tcp(
    listener: TcpListener,
    session: Arc<client::Handle<HostVerifier>>,
    remote_host: String,
    remote_port: u16,
    cancellation: CancellationToken,
) -> AppResult<()> {
    let mut streams = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => break,
            Some(_) = streams.join_next(), if !streams.is_empty() => {},
            accepted = listener.accept() => {
                let (mut local, origin) = accepted.map_err(|_| AppErrorDto::new("database.tunnel_failed", "本地 SSH 转发端口异常"))?;
                if streams.len() >= 4 {
                    drop(local);
                    continue;
                }
                let session = session.clone();
                let remote_host = remote_host.clone();
                streams.spawn(async move {
                    let channel = session
                        .channel_open_direct_tcpip(
                            remote_host,
                            u32::from(remote_port),
                            origin.ip().to_string(),
                            u32::from(origin.port()),
                        )
                        .await
                        .map_err(|_| AppErrorDto::new("database.tunnel_failed", "SSH 服务器拒绝数据库转发"))?;
                    let mut channel = channel.into_stream();
                    tokio::io::copy_bidirectional(&mut local, &mut channel)
                        .await
                        .map(|_| ())
                        .map_err(|_| AppErrorDto::new("database.tunnel_failed", "SSH 数据转发中断"))
                });
            }
        }
    }
    streams.abort_all();
    while streams.join_next().await.is_some() {}
    Ok(())
}

pub enum SshShellEvent {
    Output(Vec<u8>),
    Exited(Option<i32>),
    Closed,
}

#[derive(Debug)]
enum SftpError {
    Io,
    Status(u32),
    Protocol,
    Limit,
}

impl SftpError {
    fn app_error(&self, fallback: &'static str) -> AppErrorDto {
        match self {
            Self::Status(SFTP_STATUS_NO_SUCH_FILE) => {
                AppErrorDto::new("ssh.remote_path_not_found", "远程路径不存在")
            }
            Self::Status(SFTP_STATUS_PERMISSION_DENIED) => {
                AppErrorDto::new("ssh.remote_permission_denied", "没有权限访问该远程路径")
            }
            Self::Status(SFTP_STATUS_UNSUPPORTED) => {
                AppErrorDto::new("ssh.sftp_unsupported", "SSH 服务器不支持此文件操作")
            }
            Self::Limit => AppErrorDto::new(
                "ssh.remote_directory_too_large",
                "远程目录项目过多，请进入更小的目录",
            ),
            Self::Io | Self::Protocol | Self::Status(_) => {
                AppErrorDto::new("ssh.sftp_failed", fallback)
            }
        }
    }
}

#[derive(Default)]
struct SftpAttributes {
    size: Option<u64>,
    user_id: Option<u32>,
    group_id: Option<u32>,
    permissions: Option<u32>,
    modified_at: Option<u32>,
}

impl SftpAttributes {
    fn is_directory(&self) -> bool {
        self.permissions
            .is_some_and(|value| value & SFTP_MODE_TYPE_MASK == SFTP_MODE_DIRECTORY)
    }

    fn is_symlink(&self) -> bool {
        self.permissions
            .is_some_and(|value| value & SFTP_MODE_TYPE_MASK == SFTP_MODE_SYMLINK)
    }

    fn is_regular_file(&self) -> bool {
        remote_permissions_are_regular(self.permissions)
    }
}

struct SftpDirectoryEntry {
    name: String,
    attributes: SftpAttributes,
}

struct SftpReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> SftpReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.offset)
    }

    fn read_u8(&mut self) -> Result<u8, SftpError> {
        let value = *self.bytes.get(self.offset).ok_or(SftpError::Protocol)?;
        self.offset += 1;
        Ok(value)
    }

    fn read_u32(&mut self) -> Result<u32, SftpError> {
        let bytes = self.read_bytes(4)?;
        Ok(u32::from_be_bytes(
            bytes.try_into().map_err(|_| SftpError::Protocol)?,
        ))
    }

    fn read_u64(&mut self) -> Result<u64, SftpError> {
        let bytes = self.read_bytes(8)?;
        Ok(u64::from_be_bytes(
            bytes.try_into().map_err(|_| SftpError::Protocol)?,
        ))
    }

    fn read_bytes(&mut self, length: usize) -> Result<&'a [u8], SftpError> {
        let end = self.offset.checked_add(length).ok_or(SftpError::Protocol)?;
        let bytes = self
            .bytes
            .get(self.offset..end)
            .ok_or(SftpError::Protocol)?;
        self.offset = end;
        Ok(bytes)
    }

    fn read_string_bytes(&mut self) -> Result<&'a [u8], SftpError> {
        let length = usize::try_from(self.read_u32()?).map_err(|_| SftpError::Protocol)?;
        self.read_bytes(length)
    }

    fn read_string(&mut self) -> Result<String, SftpError> {
        String::from_utf8(self.read_string_bytes()?.to_vec()).map_err(|_| SftpError::Protocol)
    }

    fn read_attributes(&mut self) -> Result<SftpAttributes, SftpError> {
        let flags = self.read_u32()?;
        let size = (flags & SFTP_ATTR_SIZE != 0)
            .then(|| self.read_u64())
            .transpose()?;
        let (user_id, group_id) = if flags & SFTP_ATTR_UID_GID != 0 {
            (Some(self.read_u32()?), Some(self.read_u32()?))
        } else {
            (None, None)
        };
        let permissions = (flags & SFTP_ATTR_PERMISSIONS != 0)
            .then(|| self.read_u32())
            .transpose()?;
        let modified_at = if flags & SFTP_ATTR_ACMODTIME != 0 {
            let _ = self.read_u32()?;
            Some(self.read_u32()?)
        } else {
            None
        };
        if flags & SFTP_ATTR_EXTENDED != 0 {
            let count = usize::try_from(self.read_u32()?).map_err(|_| SftpError::Protocol)?;
            if count > self.remaining() / 8 {
                return Err(SftpError::Protocol);
            }
            for _ in 0..count {
                let _ = self.read_string_bytes()?;
                let _ = self.read_string_bytes()?;
            }
        }
        Ok(SftpAttributes {
            size,
            user_id,
            group_id,
            permissions,
            modified_at,
        })
    }
}

struct SftpClient<S> {
    stream: S,
    next_request_id: u32,
    awaiting_response: bool,
}

impl<S> SftpClient<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    fn new(stream: S) -> Self {
        Self {
            stream,
            next_request_id: 1,
            awaiting_response: false,
        }
    }

    async fn initialize(&mut self) -> Result<(), SftpError> {
        let mut payload = vec![SFTP_INIT];
        put_u32(&mut payload, 3);
        self.send_packet(&payload).await?;
        let response = self.read_packet().await?;
        let mut reader = SftpReader::new(&response);
        if reader.read_u8()? != SFTP_VERSION || reader.read_u32()? != 3 {
            return Err(SftpError::Protocol);
        }
        Ok(())
    }

    fn next_id(&mut self) -> u32 {
        let id = self.next_request_id;
        self.next_request_id = self.next_request_id.checked_add(1).unwrap_or(1);
        id
    }

    async fn send_request(
        &mut self,
        kind: u8,
        fields: impl FnOnce(&mut Vec<u8>) -> Result<(), SftpError>,
    ) -> Result<(u32, Vec<u8>), SftpError> {
        // A timeout can drop this future halfway through a frame. Never interpret
        // the trailing bytes as another request's response on this stream.
        if self.awaiting_response {
            return Err(SftpError::Protocol);
        }
        let id = self.next_id();
        let mut payload = Vec::with_capacity(128);
        payload.push(kind);
        put_u32(&mut payload, id);
        fields(&mut payload)?;
        self.awaiting_response = true;
        self.send_packet(&payload).await?;
        let response = self.read_packet().await?;
        self.awaiting_response = false;
        Ok((id, response))
    }

    async fn send_packet(&mut self, payload: &[u8]) -> Result<(), SftpError> {
        if payload.len() > MAX_SFTP_PACKET_BYTES {
            return Err(SftpError::Limit);
        }
        let length = u32::try_from(payload.len()).map_err(|_| SftpError::Limit)?;
        self.stream
            .write_all(&length.to_be_bytes())
            .await
            .map_err(|_| SftpError::Io)?;
        self.stream
            .write_all(payload)
            .await
            .map_err(|_| SftpError::Io)?;
        self.stream.flush().await.map_err(|_| SftpError::Io)
    }

    async fn read_packet(&mut self) -> Result<Vec<u8>, SftpError> {
        let mut length = [0u8; 4];
        self.stream
            .read_exact(&mut length)
            .await
            .map_err(|_| SftpError::Io)?;
        let length = usize::try_from(u32::from_be_bytes(length)).map_err(|_| SftpError::Limit)?;
        if length == 0 || length > MAX_SFTP_PACKET_BYTES {
            return Err(SftpError::Limit);
        }
        let mut payload = vec![0u8; length];
        self.stream
            .read_exact(&mut payload)
            .await
            .map_err(|_| SftpError::Io)?;
        Ok(payload)
    }

    async fn real_path(&mut self, path: &str) -> Result<String, SftpError> {
        let (id, response) = self
            .send_request(SFTP_REALPATH, |payload| {
                put_string(payload, path.as_bytes())
            })
            .await?;
        let mut reader = response_reader(&response, id, SFTP_NAME)?;
        let count = reader.read_u32()?;
        if count == 0 || count > 16 {
            return Err(SftpError::Protocol);
        }
        let path = reader.read_string()?;
        let _ = reader.read_string_bytes()?;
        let _ = reader.read_attributes()?;
        Ok(path)
    }

    async fn stat(&mut self, path: &str) -> Result<SftpAttributes, SftpError> {
        let (id, response) = self
            .send_request(SFTP_STAT, |payload| put_string(payload, path.as_bytes()))
            .await?;
        let mut reader = response_reader(&response, id, SFTP_ATTRS)?;
        reader.read_attributes()
    }

    async fn lstat(&mut self, path: &str) -> Result<SftpAttributes, SftpError> {
        let (id, response) = self
            .send_request(SFTP_LSTAT, |payload| put_string(payload, path.as_bytes()))
            .await?;
        let mut reader = response_reader(&response, id, SFTP_ATTRS)?;
        reader.read_attributes()
    }

    async fn open_file(
        &mut self,
        path: &str,
        flags: u32,
        permissions: u32,
    ) -> Result<Vec<u8>, SftpError> {
        let (id, response) = self
            .send_request(SFTP_OPEN, |payload| {
                put_string(payload, path.as_bytes())?;
                put_u32(payload, flags);
                if flags & SFTP_OPEN_CREATE != 0 {
                    put_u32(payload, SFTP_ATTR_PERMISSIONS);
                    put_u32(payload, permissions);
                } else {
                    put_u32(payload, 0);
                }
                Ok(())
            })
            .await?;
        let mut reader = response_reader(&response, id, SFTP_HANDLE)?;
        Ok(reader.read_string_bytes()?.to_vec())
    }

    async fn read_file_chunk(
        &mut self,
        handle: &[u8],
        offset: u64,
        length: u32,
    ) -> Result<Option<Vec<u8>>, SftpError> {
        let (id, response) = self
            .send_request(SFTP_READ, |payload| {
                put_string(payload, handle)?;
                put_u64(payload, offset);
                put_u32(payload, length);
                Ok(())
            })
            .await?;
        Self::file_data(&response, id, length)
    }

    fn file_data(response: &[u8], id: u32, length: u32) -> Result<Option<Vec<u8>>, SftpError> {
        let mut reader = match response_reader(response, id, SFTP_DATA) {
            Err(SftpError::Status(SFTP_STATUS_EOF)) => return Ok(None),
            result => result?,
        };
        let bytes = reader.read_string_bytes()?;
        if bytes.is_empty() || bytes.len() > length as usize || reader.remaining() != 0 {
            return Err(SftpError::Protocol);
        }
        Ok(Some(bytes.to_vec()))
    }

    // Metadata only schedules reads. Always prove EOF on the open handle.
    // At most 512 KiB of requested data plus a one-byte growth probe per window.
    async fn read_text_window(
        &mut self,
        handle: &[u8],
        offset: u64,
        size: Option<u64>,
        chunk: u32,
    ) -> Result<Vec<Option<Vec<u8>>>, SftpError> {
        if self.awaiting_response {
            return Err(SftpError::Protocol);
        }
        let mut requests = Vec::with_capacity(TEXT_READ_WINDOW + 1);
        let mut next = offset;
        self.awaiting_response = true;
        for index in 0..=TEXT_READ_WINDOW {
            let remaining = size.map(|end| end.saturating_sub(next));
            if index == TEXT_READ_WINDOW && remaining != Some(0) {
                break;
            }
            let length = remaining.map_or(chunk, |n| n.clamp(1, u64::from(chunk)) as u32);
            let id = self.next_id();
            let mut packet = vec![SFTP_READ];
            put_u32(&mut packet, id);
            put_string(&mut packet, handle)?;
            put_u64(&mut packet, next);
            put_u32(&mut packet, length);
            self.send_packet(&packet).await?;
            requests.push((id, length, None));
            if remaining.is_none() || remaining == Some(0) {
                break;
            }
            next += u64::from(length);
        }
        // Drain even an error reply before CLOSE. An interrupted frame or
        // unexpected ID poisons the stream just as it does for READDIR.
        for _ in 0..requests.len() {
            let packet = self.read_packet().await?;
            let mut header = SftpReader::new(&packet);
            header.read_u8()?;
            let id = header.read_u32()?;
            let (_, length, reply) = requests
                .iter_mut()
                .find(|(expected, _, slot)| *expected == id && slot.is_none())
                .ok_or(SftpError::Protocol)?;
            *reply = Some(Self::file_data(&packet, id, *length));
        }
        self.awaiting_response = false;
        let replies = requests
            .into_iter()
            .map(|(_, _, reply)| reply.ok_or(SftpError::Protocol)?)
            .collect::<Result<Vec<_>, _>>()?;
        if replies
            .windows(2)
            .any(|pair| pair[0].is_none() && pair[1].is_some())
        {
            return Err(SftpError::Protocol);
        }
        Ok(replies)
    }

    async fn read_text_bytes(
        &mut self,
        handle: &[u8],
        mut size: Option<u64>,
        cancellation: &CancellationToken,
    ) -> AppResult<Vec<u8>> {
        let mut bytes = Vec::with_capacity(size.unwrap_or_default() as usize);
        let mut chunk = REMOTE_TRANSFER_CHUNK_BYTES as u32;
        loop {
            check_transfer_cancelled(cancellation)?;
            let replies = self
                .read_text_window(handle, bytes.len() as u64, size, chunk)
                .await
                .map_err(|error| error.app_error("无法读取远程文本文件"))?;
            check_transfer_cancelled(cancellation)?;
            for reply in replies {
                let Some(data) = reply else { return Ok(bytes) };
                let offset = bytes.len() as u64;
                if offset + data.len() as u64 > MAX_REMOTE_TEXT_FILE_BYTES {
                    return Err(remote_text_too_large());
                }
                bytes.extend_from_slice(&data);
                if let Some(end) = size {
                    if offset >= end {
                        // The file grew. Continue from the probe without trusting stale size.
                        size = None;
                    } else if (data.len() as u64) < (end - offset).min(u64::from(chunk)) {
                        // Short DATA is legal. Later offsets would leave a hole.
                        chunk = data.len() as u32;
                        break;
                    }
                }
            }
        }
    }

    async fn write_file_chunk(
        &mut self,
        handle: &[u8],
        offset: u64,
        data: &[u8],
    ) -> Result<(), SftpError> {
        let (id, response) = self
            .send_request(SFTP_WRITE, |payload| {
                put_string(payload, handle)?;
                put_u64(payload, offset);
                put_string(payload, data)
            })
            .await?;
        expect_status(&response, id)
    }

    async fn open_directory(&mut self, path: &str) -> Result<Vec<u8>, SftpError> {
        let (id, response) = self
            .send_request(SFTP_OPENDIR, |payload| put_string(payload, path.as_bytes()))
            .await?;
        let mut reader = response_reader(&response, id, SFTP_HANDLE)?;
        Ok(reader.read_string_bytes()?.to_vec())
    }

    // SFTP v3 processes requests in order but may deliver replies out of order.
    // A pair covers the common single NAME packet and its EOF in one round trip.
    async fn read_directory_pair(
        &mut self,
        handle: &[u8],
    ) -> Result<[Option<Vec<SftpDirectoryEntry>>; 2], SftpError> {
        if self.awaiting_response {
            return Err(SftpError::Protocol);
        }
        let ids = [self.next_id(), self.next_id()];
        self.awaiting_response = true;
        for id in ids {
            let mut request = vec![SFTP_READDIR];
            put_u32(&mut request, id);
            put_string(&mut request, handle)?;
            self.send_packet(&request).await?;
        }

        // Drain both frames before interpreting a status. A cancelled or partial
        // exchange must leave the channel unusable, just like send_request.
        let mut replies = [self.read_packet().await?, self.read_packet().await?];
        if replies[0].get(1..5) == Some(&ids[1].to_be_bytes()) {
            replies.swap(0, 1);
        }
        for (reply, id) in replies.iter().zip(ids) {
            if reply.get(1..5) != Some(&id.to_be_bytes()) {
                return Err(SftpError::Protocol);
            }
        }
        self.awaiting_response = false;
        let first = Self::directory_batch(&replies[0], ids[0])?;
        let second = Self::directory_batch(&replies[1], ids[1])?;
        if first.is_none() && second.is_some() {
            return Err(SftpError::Protocol);
        }
        Ok([first, second])
    }

    fn directory_batch(
        response: &[u8],
        id: u32,
    ) -> Result<Option<Vec<SftpDirectoryEntry>>, SftpError> {
        let mut reader = match response_reader(response, id, SFTP_NAME) {
            Err(SftpError::Status(SFTP_STATUS_EOF)) => return Ok(None),
            result => result?,
        };
        let count = usize::try_from(reader.read_u32()?).map_err(|_| SftpError::Protocol)?;
        if count > MAX_REMOTE_DIRECTORY_ENTRIES || count > reader.remaining() / 12 {
            return Err(SftpError::Limit);
        }
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let name = reader.read_string_bytes()?.to_vec();
            let _ = reader.read_string_bytes()?;
            let attributes = reader.read_attributes()?;
            let Ok(name) = String::from_utf8(name) else {
                continue;
            };
            entries.push(SftpDirectoryEntry { name, attributes });
        }
        Ok(Some(entries))
    }

    async fn close_handle(&mut self, handle: &[u8]) -> Result<(), SftpError> {
        let (id, response) = self
            .send_request(SFTP_CLOSE, |payload| put_string(payload, handle))
            .await?;
        expect_status(&response, id)
    }

    async fn create_directory(&mut self, path: &str) -> Result<(), SftpError> {
        let (id, response) = self
            .send_request(SFTP_MKDIR, |payload| {
                put_string(payload, path.as_bytes())?;
                put_u32(payload, SFTP_ATTR_PERMISSIONS);
                put_u32(payload, 0o755);
                Ok(())
            })
            .await?;
        expect_status(&response, id)
    }

    async fn rename(&mut self, source: &str, target: &str) -> Result<(), SftpError> {
        let (id, response) = self
            .send_request(SFTP_RENAME, |payload| {
                put_string(payload, source.as_bytes())?;
                put_string(payload, target.as_bytes())
            })
            .await?;
        expect_status(&response, id)
    }

    async fn remove_file(&mut self, path: &str) -> Result<(), SftpError> {
        let (id, response) = self
            .send_request(SFTP_REMOVE, |payload| put_string(payload, path.as_bytes()))
            .await?;
        expect_status(&response, id)
    }

    async fn remove_directory(&mut self, path: &str) -> Result<(), SftpError> {
        let (id, response) = self
            .send_request(SFTP_RMDIR, |payload| put_string(payload, path.as_bytes()))
            .await?;
        expect_status(&response, id)
    }

    async fn close(&mut self) {
        let _ = self.stream.shutdown().await;
    }
}

fn response_reader<'a>(
    response: &'a [u8],
    expected_id: u32,
    expected_kind: u8,
) -> Result<SftpReader<'a>, SftpError> {
    let mut reader = SftpReader::new(response);
    let kind = reader.read_u8()?;
    let id = reader.read_u32()?;
    if id != expected_id {
        return Err(SftpError::Protocol);
    }
    if kind == SFTP_STATUS {
        return Err(SftpError::Status(reader.read_u32()?));
    }
    if kind != expected_kind {
        return Err(SftpError::Protocol);
    }
    Ok(reader)
}

fn expect_status(response: &[u8], expected_id: u32) -> Result<(), SftpError> {
    let mut reader = SftpReader::new(response);
    if reader.read_u8()? != SFTP_STATUS || reader.read_u32()? != expected_id {
        return Err(SftpError::Protocol);
    }
    let status = reader.read_u32()?;
    if status == SFTP_STATUS_OK {
        Ok(())
    } else {
        Err(SftpError::Status(status))
    }
}

fn put_u32(payload: &mut Vec<u8>, value: u32) {
    payload.extend_from_slice(&value.to_be_bytes());
}

fn put_u64(payload: &mut Vec<u8>, value: u64) {
    payload.extend_from_slice(&value.to_be_bytes());
}

fn put_string(payload: &mut Vec<u8>, value: &[u8]) -> Result<(), SftpError> {
    let length = u32::try_from(value.len()).map_err(|_| SftpError::Limit)?;
    put_u32(payload, length);
    payload.extend_from_slice(value);
    Ok(())
}

pub struct SshRemoteFiles {
    reader: Option<ChannelStream<client::Msg>>,
    client: SftpClient<ChannelStream<client::Msg>>,
}

pub type SharedSshRemoteFiles = Arc<tokio::sync::Mutex<SshRemoteFiles>>;

struct RemoteTransferBudget {
    entries: u32,
    bytes: u64,
}

impl RemoteTransferBudget {
    fn record_entry(&mut self) -> AppResult<()> {
        self.entries = self.entries.saturating_add(1);
        if self.entries > MAX_REMOTE_TRANSFER_ENTRIES {
            return Err(AppErrorDto::new(
                "ssh.transfer_entry_limit",
                "传输项目过多，请缩小选择范围",
            ));
        }
        Ok(())
    }

    fn record_bytes(&mut self, bytes: u64) -> AppResult<()> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > MAX_REMOTE_TRANSFER_BYTES {
            return Err(AppErrorDto::new(
                "ssh.transfer_size_limit",
                "传输内容超过 4 GiB 上限",
            ));
        }
        Ok(())
    }
}

impl SshRemoteFiles {
    pub(crate) async fn connect(session: &client::Handle<HostVerifier>) -> AppResult<Self> {
        let channel = session.channel_open_session().await.map_err(|_| {
            AppErrorDto::new("ssh.sftp_unavailable", "SSH 服务器拒绝创建远程文件通道")
        })?;
        channel.request_subsystem(true, "sftp").await.map_err(|_| {
            AppErrorDto::new("ssh.sftp_unavailable", "SSH 服务器不支持 SFTP 文件浏览")
        })?;
        let mut client = SftpClient::new(channel.into_stream());
        client
            .initialize()
            .await
            .map_err(|error| error.app_error("无法初始化 SSH 远程文件浏览"))?;
        Ok(Self {
            client,
            reader: None,
        })
    }

    pub async fn canonical_directory(&mut self, path: &str) -> AppResult<String> {
        validate_remote_path(path, false)?;
        let canonical = self
            .client
            .real_path(path)
            .await
            .map_err(|error| error.app_error("无法解析远程目录"))?;
        validate_remote_path(&canonical, true)?;
        let attributes = self
            .client
            .stat(&canonical)
            .await
            .map_err(|error| error.app_error("无法读取远程目录属性"))?;
        if !attributes.is_directory() {
            return Err(AppErrorDto::new(
                "ssh.remote_not_directory",
                "所选远程路径不是目录",
            ));
        }
        Ok(canonical)
    }

    pub async fn validate_download_tree(
        &mut self,
        path: &str,
        expected_directory: bool,
        cancellation: &CancellationToken,
    ) -> AppResult<()> {
        self.download_size(
            path,
            expected_directory,
            &TransferRun::new(cancellation, None),
        )
        .await
        .map(|_| ())
    }

    async fn download_size(
        &mut self,
        path: &str,
        expected_directory: bool,
        run: &TransferRun<'_>,
    ) -> AppResult<Option<u64>> {
        validate_canonical_remote_directory_path(remote_parent(path).as_deref().unwrap_or("/"))?;
        validate_remote_path(path, true)?;
        let attributes = self
            .client
            .lstat(path)
            .await
            .map_err(|error| error.app_error("无法读取远程项目属性"))?;
        validate_remote_entry_attributes(&attributes, expected_directory)?;
        if !expected_directory {
            return Ok(attributes.size);
        }
        let mut exact = true;

        let mut budget = RemoteTransferBudget {
            entries: 1,
            bytes: 0,
        };
        let mut pending = vec![(path.to_string(), 0_usize)];
        while let Some((directory, depth)) = pending.pop() {
            run.checkpoint().await?;
            if depth >= MAX_REMOTE_TRANSFER_DEPTH {
                return Err(AppErrorDto::new(
                    "ssh.transfer_depth_limit",
                    "远程目录层级过深",
                ));
            }
            let listing = self.list_directory(&directory).await?;
            for entry in listing.entries {
                run.checkpoint().await?;
                if entry.is_symlink {
                    return Err(AppErrorDto::new(
                        "ssh.remote_symlink_unsupported",
                        "传输目录中包含符号链接，操作已停止",
                    ));
                }
                if !entry.is_directory && !remote_permissions_are_regular(entry.permissions) {
                    return Err(AppErrorDto::new(
                        "ssh.remote_entry_unsupported",
                        "传输目录中包含特殊文件，操作已停止",
                    ));
                }
                validate_local_file_name(&entry.name)?;
                budget.record_entry()?;
                if entry.is_directory {
                    pending.push((entry.entry_ref, depth + 1));
                } else if let Some(size) =
                    entry.size_bytes.and_then(|size| u64::try_from(size).ok())
                {
                    budget.record_bytes(size)?;
                } else {
                    exact = false;
                }
            }
        }
        Ok(exact.then_some(budget.bytes))
    }

    pub async fn resolve_directory(&mut self, current: &str, requested: &str) -> AppResult<String> {
        validate_remote_path(current, true)?;
        validate_remote_path(requested, false)?;
        let candidate = if requested == "~" {
            ".".to_string()
        } else if let Some(relative) = requested.strip_prefix("~/") {
            let home = self.canonical_directory(".").await?;
            join_remote_path(&home, relative)
        } else if requested.starts_with('/') {
            requested.to_string()
        } else {
            join_remote_path(current, requested)
        };
        self.canonical_directory(&candidate).await
    }

    pub async fn list_directory(&mut self, path: &str) -> AppResult<DirectoryListing> {
        let started = Instant::now();
        validate_canonical_remote_directory_path(path)?;
        // File-tree paths originate from a canonical scope or resolve_directory.
        // Avoid repeating REALPATH + STAT before every OPENDIR; both are network
        // round trips and the SFTP handle still authoritatively validates the path.
        let canonical = path.to_string();
        let open_started = Instant::now();
        let handle = self
            .client
            .open_directory(&canonical)
            .await
            .map_err(|error| error.app_error("无法打开远程目录"))?;
        let open_ms = elapsed_millis(open_started);
        let read_started = Instant::now();
        let mut batches = 0_usize;
        let result = async {
            let mut entries = Vec::new();
            loop {
                let pair = self.client.read_directory_pair(&handle).await?;
                let finished = pair[1].is_none();
                batches += pair.iter().flatten().count();
                for entry in pair.into_iter().flatten().flatten() {
                    if !valid_remote_name(&entry.name) {
                        continue;
                    }
                    if entries.len() >= MAX_REMOTE_DIRECTORY_ENTRIES {
                        return Err(SftpError::Limit);
                    }
                    let is_symlink = entry.attributes.is_symlink();
                    let is_directory = entry.attributes.is_directory() && !is_symlink;
                    entries.push(DirectoryEntry {
                        created_at: None,
                        entry_ref: join_remote_path(&canonical, &entry.name),
                        is_hidden: entry.name.starts_with('.'),
                        name: entry.name,
                        display_path: String::new(),
                        is_directory,
                        is_symlink,
                        size_bytes: (!is_directory)
                            .then(|| {
                                entry
                                    .attributes
                                    .size
                                    .and_then(|size| i64::try_from(size).ok())
                            })
                            .flatten(),
                        modified_at: entry.attributes.modified_at.map(|seconds| {
                            chrono::DateTime::<chrono::Utc>::from(
                                std::time::UNIX_EPOCH + Duration::from_secs(u64::from(seconds)),
                            )
                            .to_rfc3339()
                        }),
                        permissions: entry.attributes.permissions,
                        user_id: entry.attributes.user_id,
                        group_id: entry.attributes.group_id,
                    });
                }
                if finished {
                    break;
                }
            }
            Ok::<_, SftpError>(entries)
        }
        .await;
        let read_ms = elapsed_millis(read_started);
        let close_started = Instant::now();
        let close_result = self.client.close_handle(&handle).await;
        let close_ms = elapsed_millis(close_started);
        let mut entries = result.map_err(|error| error.app_error("无法读取远程目录"))?;
        close_result.map_err(|error| error.app_error("无法关闭远程目录读取句柄"))?;
        for entry in &mut entries {
            entry.display_path = entry.entry_ref.clone();
        }
        tracing::info!(
            target: "file_browser::performance",
            operation = "sftp_list_directory",
            entries = entries.len(),
            batches,
            open_ms,
            read_ms,
            close_ms,
            total_ms = elapsed_millis(started),
            "SFTP directory listing completed"
        );
        Ok(DirectoryListing {
            entries,
            parent: remote_parent(&canonical).map(|display_path| DirectoryLocation {
                directory_ref: display_path.clone(),
                display_path,
            }),
        })
    }

    pub async fn download_entry(
        &mut self,
        remote_path: &str,
        expected_directory: bool,
        local_parent: &Path,
        cancellation: &CancellationToken,
    ) -> AppResult<(u32, PathBuf)> {
        validate_canonical_remote_directory_path(
            remote_parent(remote_path).as_deref().unwrap_or("/"),
        )?;
        let name = remote_file_name(remote_path)?;
        validate_local_file_name(name)?;
        let attributes = self
            .client
            .lstat(remote_path)
            .await
            .map_err(|error| error.app_error("无法读取远程项目属性"))?;
        validate_remote_entry_attributes(&attributes, expected_directory)?;
        let local_parent = validate_local_directory(local_parent).await?;
        let local_target = available_local_path(&local_parent, name).await?;
        let mut budget = RemoteTransferBudget {
            entries: 0,
            bytes: 0,
        };

        let transfer_result = async {
            if attributes.is_directory() {
                tokio::fs::create_dir(&local_target).await.map_err(|_| {
                    AppErrorDto::new("ssh.local_create_failed", "无法创建本地保存目录")
                })?;
                budget.record_entry()?;
                let mut pending = vec![(remote_path.to_string(), local_target.clone(), 0_usize)];
                while let Some((remote_directory, local_directory, depth)) = pending.pop() {
                    check_transfer_cancelled(cancellation)?;
                    if depth >= MAX_REMOTE_TRANSFER_DEPTH {
                        return Err(AppErrorDto::new(
                            "ssh.transfer_depth_limit",
                            "远程目录层级过深",
                        ));
                    }
                    let listing = self.list_directory(&remote_directory).await?;
                    for entry in listing.entries {
                        check_transfer_cancelled(cancellation)?;
                        if entry.is_symlink {
                            return Err(AppErrorDto::new(
                                "ssh.remote_symlink_unsupported",
                                "传输目录中包含符号链接，操作已停止",
                            ));
                        }
                        if !entry.is_directory && !remote_permissions_are_regular(entry.permissions)
                        {
                            return Err(AppErrorDto::new(
                                "ssh.remote_entry_unsupported",
                                "传输目录中包含特殊文件，操作已停止",
                            ));
                        }
                        validate_local_file_name(&entry.name)?;
                        budget.record_entry()?;
                        let local_path = local_directory.join(&entry.name);
                        if entry.is_directory {
                            tokio::fs::create_dir(&local_path).await.map_err(|_| {
                                AppErrorDto::new("ssh.local_create_failed", "无法创建本地保存目录")
                            })?;
                            pending.push((entry.entry_ref, local_path, depth + 1));
                        } else {
                            self.download_file(
                                &entry.entry_ref,
                                &local_path,
                                cancellation,
                                &mut budget,
                            )
                            .await?;
                        }
                    }
                }
            } else {
                budget.record_entry()?;
                self.download_file(remote_path, &local_target, cancellation, &mut budget)
                    .await?;
            }
            Ok(())
        }
        .await;
        if transfer_result.is_err() && attributes.is_directory() {
            let _ = tokio::fs::remove_dir_all(&local_target).await;
        }
        transfer_result?;
        Ok((budget.entries, local_target))
    }

    pub async fn upload_paths(
        &mut self,
        target_directory: &str,
        local_paths: &[PathBuf],
        cancellation: &CancellationToken,
    ) -> AppResult<u32> {
        let target_directory = self.canonical_directory(target_directory).await?;
        if local_paths.is_empty() {
            return Ok(0);
        }
        let mut budget = RemoteTransferBudget {
            entries: 0,
            bytes: 0,
        };
        let mut run = TransferRun::new(cancellation, None);
        for local_path in local_paths {
            let name = local_file_name(local_path)?;
            let remote_path = self.available_remote_path(&target_directory, name).await?;
            self.upload_tree(local_path, &remote_path, None, &mut budget, &mut run)
                .await?;
        }
        Ok(budget.entries)
    }

    pub async fn create_entry(
        &mut self,
        target_directory: &str,
        name: &str,
        is_directory: bool,
    ) -> AppResult<String> {
        let target_directory = self.canonical_directory(target_directory).await?;
        validate_remote_child_name(name)?;
        let target = join_remote_path(&target_directory, name);
        self.ensure_path_missing(&target).await?;
        if is_directory {
            self.create_remote_directory(&target).await?;
        } else {
            let handle = self
                .client
                .open_file(
                    &target,
                    SFTP_OPEN_WRITE | SFTP_OPEN_CREATE | SFTP_OPEN_EXCLUSIVE,
                    0o644,
                )
                .await
                .map_err(|error| error.app_error("无法新建远程文件"))?;
            if let Err(error) = self.client.close_handle(&handle).await {
                let _ = self.client.remove_file(&target).await;
                return Err(error.app_error("无法完成远程文件创建"));
            }
        }
        Ok(target)
    }

    pub async fn rename_entry(&mut self, entry_path: &str, new_name: &str) -> AppResult<String> {
        let parent = remote_parent(entry_path)
            .ok_or_else(|| AppErrorDto::new("ssh.remote_path_invalid", "远程项目路径无效"))?;
        validate_canonical_remote_directory_path(&parent)?;
        validate_remote_child_name(new_name)?;
        self.client
            .lstat(entry_path)
            .await
            .map_err(|error| error.app_error("无法读取远程项目属性"))?;
        let target = join_remote_path(&parent, new_name);
        if target == entry_path {
            return Ok(target);
        }
        self.ensure_path_missing(&target).await?;
        self.client
            .rename(entry_path, &target)
            .await
            .map_err(|error| error.app_error("无法重命名远程项目"))?;
        Ok(target)
    }

    pub async fn delete_entry(
        &mut self,
        entry_path: &str,
        expected_directory: bool,
        cancellation: &CancellationToken,
    ) -> AppResult<u32> {
        let parent = remote_parent(entry_path)
            .ok_or_else(|| AppErrorDto::new("ssh.remote_path_invalid", "远程项目路径无效"))?;
        validate_canonical_remote_directory_path(&parent)?;
        let attributes = self
            .client
            .lstat(entry_path)
            .await
            .map_err(|error| error.app_error("无法读取远程项目属性"))?;
        if attributes.is_symlink() {
            if expected_directory {
                return Err(AppErrorDto::new(
                    "ssh.remote_entry_changed",
                    "远程项目类型已变化，请刷新后重试",
                ));
            }
            self.client
                .remove_file(entry_path)
                .await
                .map_err(|error| error.app_error("无法删除远程符号链接"))?;
            return Ok(1);
        }
        if attributes.is_directory() != expected_directory {
            return Err(AppErrorDto::new(
                "ssh.remote_entry_changed",
                "远程项目类型已变化，请刷新后重试",
            ));
        }
        if !expected_directory {
            self.client
                .remove_file(entry_path)
                .await
                .map_err(|error| error.app_error("无法删除远程文件"))?;
            return Ok(1);
        }

        let mut budget = RemoteTransferBudget {
            entries: 1,
            bytes: 0,
        };
        let mut pending = vec![(entry_path.to_string(), false, 0_usize)];
        while let Some((path, children_visited, depth)) = pending.pop() {
            check_transfer_cancelled(cancellation)?;
            if children_visited {
                self.client
                    .remove_directory(&path)
                    .await
                    .map_err(|error| error.app_error("无法删除远程目录"))?;
                continue;
            }
            if depth >= MAX_REMOTE_TRANSFER_DEPTH {
                return Err(AppErrorDto::new(
                    "ssh.transfer_depth_limit",
                    "远程目录层级过深",
                ));
            }
            let listing = self.list_directory(&path).await?;
            pending.push((path, true, depth));
            for entry in listing.entries {
                budget.record_entry()?;
                if entry.is_directory && !entry.is_symlink {
                    pending.push((entry.entry_ref, false, depth + 1));
                } else {
                    self.client
                        .remove_file(&entry.entry_ref)
                        .await
                        .map_err(|error| error.app_error("无法删除远程文件"))?;
                }
            }
        }
        Ok(budget.entries)
    }

    pub async fn transfer_entry(
        &mut self,
        entry_path: &str,
        expected_directory: bool,
        target_directory: &str,
        move_entry: bool,
        cancellation: &CancellationToken,
    ) -> AppResult<(u32, String)> {
        let parent = remote_parent(entry_path)
            .ok_or_else(|| AppErrorDto::new("ssh.remote_path_invalid", "远程项目路径无效"))?;
        validate_canonical_remote_directory_path(&parent)?;
        let target_directory = self.canonical_directory(target_directory).await?;
        if expected_directory
            && (target_directory == entry_path
                || target_directory.starts_with(&format!("{}/", entry_path.trim_end_matches('/'))))
        {
            return Err(AppErrorDto::new(
                "ssh.remote_target_invalid",
                "不能将远程目录粘贴到自身或其子目录",
            ));
        }
        let attributes = self
            .client
            .lstat(entry_path)
            .await
            .map_err(|error| error.app_error("无法读取远程项目属性"))?;
        if attributes.is_symlink() {
            if !move_entry || expected_directory {
                return Err(AppErrorDto::new(
                    "ssh.remote_symlink_unsupported",
                    "远程符号链接仅支持移动、重命名或删除",
                ));
            }
            let target = self
                .available_remote_path(&target_directory, remote_file_name(entry_path)?)
                .await?;
            self.client
                .rename(entry_path, &target)
                .await
                .map_err(|error| error.app_error("无法移动远程符号链接"))?;
            return Ok((1, target));
        }
        validate_remote_entry_attributes(&attributes, expected_directory)?;
        let target = self
            .available_remote_path(&target_directory, remote_file_name(entry_path)?)
            .await?;
        if move_entry {
            self.client
                .rename(entry_path, &target)
                .await
                .map_err(|error| error.app_error("无法移动远程项目"))?;
            return Ok((1, target));
        }

        let mut budget = RemoteTransferBudget {
            entries: 1,
            bytes: 0,
        };
        let result = async {
            if expected_directory {
                self.create_remote_directory(&target).await?;
                let mut pending = vec![(entry_path.to_string(), target.clone(), 0_usize)];
                while let Some((source_directory, target_directory, depth)) = pending.pop() {
                    check_transfer_cancelled(cancellation)?;
                    if depth >= MAX_REMOTE_TRANSFER_DEPTH {
                        return Err(AppErrorDto::new(
                            "ssh.transfer_depth_limit",
                            "远程目录层级过深",
                        ));
                    }
                    let listing = self.list_directory(&source_directory).await?;
                    for entry in listing.entries {
                        check_transfer_cancelled(cancellation)?;
                        if entry.is_symlink {
                            return Err(AppErrorDto::new(
                                "ssh.remote_symlink_unsupported",
                                "复制目录中包含符号链接，操作已停止",
                            ));
                        }
                        if !entry.is_directory && !remote_permissions_are_regular(entry.permissions)
                        {
                            return Err(AppErrorDto::new(
                                "ssh.remote_entry_unsupported",
                                "复制目录中包含特殊文件，操作已停止",
                            ));
                        }
                        budget.record_entry()?;
                        let child_target = join_remote_path(&target_directory, &entry.name);
                        if entry.is_directory {
                            self.create_remote_directory(&child_target).await?;
                            pending.push((entry.entry_ref, child_target, depth + 1));
                        } else {
                            self.copy_remote_file(
                                &entry.entry_ref,
                                &child_target,
                                cancellation,
                                &mut budget,
                            )
                            .await?;
                        }
                    }
                }
            } else {
                self.copy_remote_file(entry_path, &target, cancellation, &mut budget)
                    .await?;
            }
            Ok(())
        }
        .await;
        if let Err(error) = result {
            let cleanup = CancellationToken::new();
            let _ = self
                .delete_entry(&target, expected_directory, &cleanup)
                .await;
            return Err(error);
        }
        Ok((budget.entries, target))
    }

    pub async fn read_text_file(
        &mut self,
        entry_path: &str,
        cancellation: &CancellationToken,
    ) -> AppResult<TextFileContent> {
        validate_canonical_remote_directory_path(
            remote_parent(entry_path).as_deref().unwrap_or("/"),
        )?;
        let attributes = self
            .client
            .lstat(entry_path)
            .await
            .map_err(|error| error.app_error("无法读取远程文本文件属性"))?;
        validate_remote_entry_attributes(&attributes, false)?;
        if attributes
            .size
            .is_some_and(|size| size > MAX_REMOTE_TEXT_FILE_BYTES)
        {
            return Err(remote_text_too_large());
        }
        let bytes = self
            .read_remote_file_bytes(entry_path, attributes.size, cancellation)
            .await?;
        decode_remote_text_file(bytes)
    }

    pub async fn save_text_file(
        &mut self,
        entry_path: &str,
        content: &str,
        encoding: TextFileEncoding,
        expected_revision: &str,
        cancellation: &CancellationToken,
    ) -> AppResult<SaveTextFileResponse> {
        if content.contains('\0') {
            return Err(AppErrorDto::new(
                "file.binary_not_supported",
                "文本内容不能包含二进制空字符",
            ));
        }
        let mut bytes = Vec::with_capacity(content.len().saturating_add(3));
        if encoding == TextFileEncoding::Utf8Bom {
            bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
        }
        bytes.extend_from_slice(content.as_bytes());
        if bytes.len() as u64 > MAX_REMOTE_TEXT_FILE_BYTES {
            return Err(remote_text_too_large());
        }
        let current = self.read_text_file(entry_path, cancellation).await?;
        if current.revision != expected_revision {
            return Err(AppErrorDto::new(
                "file.save_conflict",
                "远程文件已被其他程序修改，请重新打开后再保存",
            ));
        }
        let handle = self
            .client
            .open_file(entry_path, SFTP_OPEN_WRITE | SFTP_OPEN_TRUNCATE, 0)
            .await
            .map_err(|error| error.app_error("无法打开远程文本文件进行保存"))?;
        let result = async {
            for (index, chunk) in bytes.chunks(REMOTE_TRANSFER_CHUNK_BYTES).enumerate() {
                check_transfer_cancelled(cancellation)?;
                let offset = u64::try_from(index)
                    .unwrap_or(u64::MAX)
                    .saturating_mul(REMOTE_TRANSFER_CHUNK_BYTES as u64);
                self.client
                    .write_file_chunk(&handle, offset, chunk)
                    .await
                    .map_err(|error| error.app_error("无法写入远程文本文件"))?;
            }
            Ok(())
        }
        .await;
        let close_result = self.client.close_handle(&handle).await;
        result?;
        close_result.map_err(|error| error.app_error("无法完成远程文本文件保存"))?;
        let saved = self
            .client
            .lstat(entry_path)
            .await
            .map_err(|error| error.app_error("无法读取保存后的远程文件属性"))?;
        Ok(SaveTextFileResponse {
            revision: remote_text_revision(&bytes),
            modified_at: saved.modified_at.map(remote_modified_at),
            size_bytes: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
        })
    }

    pub async fn available_remote_path(&mut self, parent: &str, name: &str) -> AppResult<String> {
        validate_canonical_remote_directory_path(parent)?;
        if !valid_remote_name(name) {
            return Err(AppErrorDto::new(
                "ssh.remote_name_invalid",
                "远程文件名无效",
            ));
        }
        for index in 0..=999_u16 {
            let candidate_name = numbered_file_name(name, index);
            let candidate = join_remote_path(parent, &candidate_name);
            match self.client.lstat(&candidate).await {
                Err(SftpError::Status(SFTP_STATUS_NO_SUCH_FILE)) => return Ok(candidate),
                Ok(_) => {}
                Err(error) => return Err(error.app_error("无法检查远程目标路径")),
            }
        }
        Err(AppErrorDto::new(
            "ssh.remote_name_conflict",
            "远程目录中同名项目过多",
        ))
    }

    pub async fn prepare_compress_command(
        &mut self,
        entry_path: &str,
        expected_directory: bool,
    ) -> AppResult<(String, String)> {
        let parent = remote_parent(entry_path)
            .ok_or_else(|| AppErrorDto::new("ssh.remote_path_invalid", "远程项目路径无效"))?;
        validate_canonical_remote_directory_path(&parent)?;
        let name = remote_file_name(entry_path)?;
        let attributes = self
            .client
            .lstat(entry_path)
            .await
            .map_err(|error| error.app_error("无法读取远程项目属性"))?;
        validate_remote_entry_attributes(&attributes, expected_directory)?;
        let output_path = self
            .available_remote_path(&parent, &format!("{name}.tar.gz"))
            .await?;
        let command = format!(
            "tar -czf {} -C {} -- {}",
            shell_single_quote(&output_path),
            shell_single_quote(&parent),
            shell_single_quote(name),
        );
        Ok((command, output_path))
    }

    pub async fn prepare_extract_command(
        &mut self,
        entry_path: &str,
        expected_directory: bool,
    ) -> AppResult<(String, String)> {
        if expected_directory {
            return Err(AppErrorDto::new(
                "ssh.archive_invalid",
                "请选择压缩文件进行解压",
            ));
        }
        let parent = remote_parent(entry_path)
            .ok_or_else(|| AppErrorDto::new("ssh.remote_path_invalid", "远程项目路径无效"))?;
        validate_canonical_remote_directory_path(&parent)?;
        let name = remote_file_name(entry_path)?;
        let attributes = self
            .client
            .lstat(entry_path)
            .await
            .map_err(|error| error.app_error("无法读取远程压缩文件属性"))?;
        validate_remote_entry_attributes(&attributes, false)?;
        let (stem, format) = extraction_format(name)?;
        let output_path = self.available_remote_path(&parent, stem).await?;
        let extraction = archive_extraction_command(format, entry_path, &output_path);
        let command = format!(
            "mkdir -- {target} && ( {extraction} ) || ( rmdir -- {target} 2>/dev/null; exit 1 )",
            target = shell_single_quote(&output_path),
        );
        Ok((command, output_path))
    }

    async fn ensure_path_missing(&mut self, path: &str) -> AppResult<()> {
        match self.client.lstat(path).await {
            Err(SftpError::Status(SFTP_STATUS_NO_SUCH_FILE)) => Ok(()),
            Ok(_) => Err(AppErrorDto::new(
                "ssh.remote_name_conflict",
                "远程目录中已存在同名项目",
            )),
            Err(error) => Err(error.app_error("无法检查远程目标路径")),
        }
    }

    async fn copy_remote_file(
        &mut self,
        source: &str,
        target: &str,
        cancellation: &CancellationToken,
        budget: &mut RemoteTransferBudget,
    ) -> AppResult<()> {
        let source_handle = self
            .client
            .open_file(source, SFTP_OPEN_READ, 0)
            .await
            .map_err(|error| error.app_error("无法打开远程源文件"))?;
        let parent = remote_parent(target)
            .ok_or_else(|| AppErrorDto::new("ssh.remote_path_invalid", "远程目标路径无效"))?;
        let temporary = join_remote_path(
            &parent,
            &format!(".tools-desktop-copy-{}", uuid::Uuid::new_v4().simple()),
        );
        let target_handle_result = self
            .client
            .open_file(
                &temporary,
                SFTP_OPEN_WRITE | SFTP_OPEN_CREATE | SFTP_OPEN_TRUNCATE | SFTP_OPEN_EXCLUSIVE,
                0o644,
            )
            .await;
        let target_handle = match target_handle_result {
            Ok(handle) => handle,
            Err(error) => {
                let _ = self.client.close_handle(&source_handle).await;
                return Err(error.app_error("无法创建远程目标文件"));
            }
        };
        let result = async {
            let mut offset = 0_u64;
            loop {
                check_transfer_cancelled(cancellation)?;
                let Some(data) = self
                    .client
                    .read_file_chunk(&source_handle, offset, REMOTE_TRANSFER_CHUNK_BYTES as u32)
                    .await
                    .map_err(|error| error.app_error("读取远程源文件失败"))?
                else {
                    break;
                };
                if data.is_empty() {
                    return Err(AppErrorDto::new(
                        "ssh.sftp_failed",
                        "远程源文件返回了无效数据",
                    ));
                }
                budget.record_bytes(data.len() as u64)?;
                self.client
                    .write_file_chunk(&target_handle, offset, &data)
                    .await
                    .map_err(|error| error.app_error("写入远程目标文件失败"))?;
                offset = offset.saturating_add(data.len() as u64);
            }
            Ok(())
        }
        .await;
        let source_close = self.client.close_handle(&source_handle).await;
        let target_close = self.client.close_handle(&target_handle).await;
        if let Err(error) = result {
            let _ = self.client.remove_file(&temporary).await;
            return Err(error);
        }
        if let Err(error) = source_close {
            let _ = self.client.remove_file(&temporary).await;
            return Err(error.app_error("无法关闭远程源文件"));
        }
        if let Err(error) = target_close {
            let _ = self.client.remove_file(&temporary).await;
            return Err(error.app_error("无法关闭远程目标文件"));
        }
        if let Err(error) = self.client.rename(&temporary, target).await {
            let _ = self.client.remove_file(&temporary).await;
            return Err(error.app_error("无法完成远程文件复制"));
        }
        Ok(())
    }

    async fn read_remote_file_bytes(
        &mut self,
        path: &str,
        size: Option<u64>,
        cancellation: &CancellationToken,
    ) -> AppResult<Vec<u8>> {
        let handle = self
            .client
            .open_file(path, SFTP_OPEN_READ, 0)
            .await
            .map_err(|error| error.app_error("无法打开远程文本文件"))?;
        let result = self
            .client
            .read_text_bytes(&handle, size, cancellation)
            .await;
        let close_result = self.client.close_handle(&handle).await;
        let bytes = result?;
        close_result.map_err(|error| error.app_error("无法关闭远程文本文件"))?;
        Ok(bytes)
    }

    async fn create_remote_directory(&mut self, path: &str) -> AppResult<()> {
        validate_remote_path(path, true)?;
        self.client
            .create_directory(path)
            .await
            .map_err(|error| error.app_error("无法创建远程目录"))
    }

    async fn download_file(
        &mut self,
        remote_path: &str,
        local_path: &Path,
        cancellation: &CancellationToken,
        budget: &mut RemoteTransferBudget,
    ) -> AppResult<()> {
        validate_remote_path(remote_path, true)?;
        let temporary = temporary_local_path(local_path);
        let handle = self
            .client
            .open_file(remote_path, SFTP_OPEN_READ, 0)
            .await
            .map_err(|error| error.app_error("无法打开远程文件"))?;
        let result = async {
            let mut file = tokio::fs::File::create(&temporary)
                .await
                .map_err(|_| AppErrorDto::new("ssh.local_create_failed", "无法创建本地文件"))?;
            let mut offset = 0_u64;
            loop {
                check_transfer_cancelled(cancellation)?;
                let Some(data) = self
                    .client
                    .read_file_chunk(&handle, offset, REMOTE_TRANSFER_CHUNK_BYTES as u32)
                    .await
                    .map_err(|error| error.app_error("读取远程文件失败"))?
                else {
                    break;
                };
                if data.is_empty() {
                    return Err(AppErrorDto::new(
                        "ssh.sftp_failed",
                        "远程文件返回了无效数据",
                    ));
                }
                budget.record_bytes(data.len() as u64)?;
                file.write_all(&data)
                    .await
                    .map_err(|_| AppErrorDto::new("ssh.local_write_failed", "写入本地文件失败"))?;
                offset = offset.saturating_add(data.len() as u64);
            }
            file.flush()
                .await
                .map_err(|_| AppErrorDto::new("ssh.local_write_failed", "写入本地文件失败"))?;
            Ok(())
        }
        .await;
        let close_result = self.client.close_handle(&handle).await;
        if let Err(error) = result {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(error);
        }
        close_result.map_err(|error| error.app_error("无法关闭远程文件"))?;
        tokio::fs::rename(&temporary, local_path)
            .await
            .map_err(|_| AppErrorDto::new("ssh.local_write_failed", "无法完成本地文件保存"))
    }

    async fn upload_file(
        &mut self,
        local_path: &Path,
        remote_path: &str,
        size: u64,
        run: &mut TransferRun<'_>,
    ) -> AppResult<()> {
        validate_remote_path(remote_path, true)?;
        let metadata = tokio::fs::symlink_metadata(local_path)
            .await
            .map_err(|_| AppErrorDto::new("ssh.local_read_failed", "无法读取本地文件"))?;
        if !metadata.is_file() || transfer::linked(&metadata) {
            return Err(AppErrorDto::new(
                "ssh.local_entry_unsupported",
                "所选项目不是普通文件",
            ));
        }
        if metadata.len() != size {
            return Err(transfer::size_changed());
        }
        let parent = remote_parent(remote_path)
            .ok_or_else(|| AppErrorDto::new("ssh.remote_path_invalid", "远程目标路径无效"))?;
        let temporary = join_remote_path(
            &parent,
            &format!(".tools-desktop-upload-{}", uuid::Uuid::new_v4().simple()),
        );
        let handle = self
            .client
            .open_file(
                &temporary,
                SFTP_OPEN_WRITE | SFTP_OPEN_CREATE | SFTP_OPEN_EXCLUSIVE,
                0o644,
            )
            .await
            .map_err(|error| error.app_error("无法创建远程文件"))?;
        let result = async {
            let mut file = tokio::fs::File::open(local_path)
                .await
                .map_err(|_| AppErrorDto::new("ssh.local_read_failed", "无法读取本地文件"))?;
            let mut buffer = vec![0_u8; REMOTE_TRANSFER_CHUNK_BYTES];
            let mut offset = 0_u64;
            loop {
                run.checkpoint().await?;
                let count = file
                    .read(&mut buffer)
                    .await
                    .map_err(|_| AppErrorDto::new("ssh.local_read_failed", "读取本地文件失败"))?;
                if count == 0 {
                    if offset != size {
                        return Err(transfer::size_changed());
                    }
                    break;
                }
                if offset + count as u64 > size {
                    return Err(transfer::size_changed());
                }
                self.client
                    .write_file_chunk(&handle, offset, &buffer[..count])
                    .await
                    .map_err(|error| error.app_error("写入远程文件失败"))?;
                offset += count as u64;
                run.advance(count as u64);
            }
            Ok(())
        }
        .await;
        let close_result = self.client.close_handle(&handle).await;
        if let Err(error) = result {
            let _ = self.client.remove_file(&temporary).await;
            return Err(error);
        }
        close_result.map_err(|error| error.app_error("无法关闭远程文件"))?;
        self.client
            .rename(&temporary, remote_path)
            .await
            .map_err(|error| error.app_error("无法完成远程文件上传"))
    }

    async fn close(&mut self) {
        self.stop_reader().await;
        self.client.close().await;
    }
}

fn check_transfer_cancelled(cancellation: &CancellationToken) -> AppResult<()> {
    if cancellation.is_cancelled() {
        Err(transfer::cancelled_transfer())
    } else {
        Ok(())
    }
}

fn remote_permissions_are_regular(permissions: Option<u32>) -> bool {
    permissions.is_none_or(|value| value & SFTP_MODE_TYPE_MASK == SFTP_MODE_REGULAR)
}

fn validate_remote_child_name(name: &str) -> AppResult<()> {
    if valid_remote_name(name) {
        Ok(())
    } else {
        Err(AppErrorDto::new(
            "ssh.remote_name_invalid",
            "远程项目名称无效",
        ))
    }
}

fn remote_text_too_large() -> AppErrorDto {
    AppErrorDto::new("file.text_too_large", "文本编辑器仅支持不超过 4MB 的文件")
}

fn remote_text_revision(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn decode_remote_text_file(bytes: Vec<u8>) -> AppResult<TextFileContent> {
    let revision = remote_text_revision(&bytes);
    let (encoding, content_bytes) = if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        (TextFileEncoding::Utf8Bom, &bytes[3..])
    } else {
        (TextFileEncoding::Utf8, bytes.as_slice())
    };
    if content_bytes.contains(&0) {
        return Err(AppErrorDto::new(
            "file.binary_not_supported",
            "该文件包含二进制内容，无法使用文本编辑器打开",
        ));
    }
    let content = String::from_utf8(content_bytes.to_vec()).map_err(|_| {
        AppErrorDto::new("file.encoding_not_supported", "当前仅支持 UTF-8 文本文件")
    })?;
    Ok(TextFileContent {
        content,
        encoding,
        revision,
    })
}

fn remote_modified_at(seconds: u32) -> String {
    chrono::DateTime::<chrono::Utc>::from(
        std::time::UNIX_EPOCH + Duration::from_secs(u64::from(seconds)),
    )
    .to_rfc3339()
}

fn validate_remote_entry_attributes(
    attributes: &SftpAttributes,
    expected_directory: bool,
) -> AppResult<()> {
    if attributes.is_symlink() {
        return Err(AppErrorDto::new(
            "ssh.remote_symlink_unsupported",
            "不支持传输远程符号链接",
        ));
    }
    if attributes.is_directory() != expected_directory {
        return Err(AppErrorDto::new(
            "ssh.remote_entry_changed",
            "远程项目类型已变化，请刷新后重试",
        ));
    }
    if !expected_directory && !attributes.is_regular_file() {
        return Err(AppErrorDto::new(
            "ssh.remote_entry_unsupported",
            "不支持操作远程特殊文件",
        ));
    }
    Ok(())
}

async fn validate_local_directory(path: &Path) -> AppResult<PathBuf> {
    let metadata = tokio::fs::symlink_metadata(path)
        .await
        .map_err(|_| AppErrorDto::new("ssh.local_path_invalid", "所选本地保存目录无效"))?;
    if !metadata.is_dir() || transfer::linked(&metadata) {
        return Err(AppErrorDto::new(
            "ssh.local_path_invalid",
            "所选本地保存位置不是普通目录",
        ));
    }
    tokio::fs::canonicalize(path)
        .await
        .map_err(|_| AppErrorDto::new("ssh.local_path_invalid", "无法解析本地保存目录"))
}

async fn available_local_path(parent: &Path, name: &str) -> AppResult<PathBuf> {
    for index in 0..=999_u16 {
        let candidate = parent.join(numbered_file_name(name, index));
        match tokio::fs::symlink_metadata(&candidate).await {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Ok(_) => {}
            Err(_) => {
                return Err(AppErrorDto::new(
                    "ssh.local_path_invalid",
                    "无法检查本地保存位置",
                ));
            }
        }
    }
    Err(AppErrorDto::new(
        "ssh.local_name_conflict",
        "本地保存目录中同名项目过多",
    ))
}

fn temporary_local_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("download");
    target.with_file_name(format!(
        ".{name}.tools-desktop-{}.part",
        uuid::Uuid::new_v4().simple()
    ))
}

fn local_file_name(path: &Path) -> AppResult<&str> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            AppErrorDto::new(
                "ssh.local_name_invalid",
                "本地文件名不是有效的 Unicode 文本",
            )
        })?;
    if valid_remote_name(name) {
        Ok(name)
    } else {
        Err(AppErrorDto::new(
            "ssh.local_name_invalid",
            "本地文件名不能用于远程上传",
        ))
    }
}

fn validate_local_file_name(name: &str) -> AppResult<()> {
    let windows_reserved = [
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
        "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    let base = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    let valid = valid_remote_name(name)
        && !name.contains(['\\', ':'])
        && !name.ends_with(['.', ' '])
        && !windows_reserved.contains(&base.as_str());
    if valid {
        Ok(())
    } else {
        Err(AppErrorDto::new(
            "ssh.local_name_invalid",
            "远程文件名不能安全地保存到本地",
        ))
    }
}

fn remote_file_name(path: &str) -> AppResult<&str> {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    if valid_remote_name(name) {
        Ok(name)
    } else {
        Err(AppErrorDto::new(
            "ssh.remote_path_invalid",
            "远程项目路径无效",
        ))
    }
}

fn numbered_file_name(name: &str, index: u16) -> String {
    if index == 0 {
        return name.to_string();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
            (stem, Some(extension))
        }
        _ => (name, None),
    };
    match extension {
        Some(extension) => format!("{stem} ({index}).{extension}"),
        None => format!("{stem} ({index})"),
    }
}

#[derive(Clone, Copy)]
enum ArchiveFormat {
    Tar,
    TarGzip,
    TarBzip2,
    TarXz,
    Zip,
}

fn extraction_format(name: &str) -> AppResult<(&str, ArchiveFormat)> {
    let lower = name.to_ascii_lowercase();
    for (suffix, format) in [
        (".tar.gz", ArchiveFormat::TarGzip),
        (".tgz", ArchiveFormat::TarGzip),
        (".tar.bz2", ArchiveFormat::TarBzip2),
        (".tbz2", ArchiveFormat::TarBzip2),
        (".tar.xz", ArchiveFormat::TarXz),
        (".txz", ArchiveFormat::TarXz),
        (".tar", ArchiveFormat::Tar),
        (".zip", ArchiveFormat::Zip),
    ] {
        if lower.ends_with(suffix) {
            let stem_length = name.len().saturating_sub(suffix.len());
            let stem = &name[..stem_length];
            if valid_remote_name(stem) {
                return Ok((stem, format));
            }
        }
    }
    Err(AppErrorDto::new(
        "ssh.archive_format_unsupported",
        "仅支持 zip、tar、tar.gz、tar.bz2 和 tar.xz 压缩文件",
    ))
}

fn archive_extraction_command(format: ArchiveFormat, archive: &str, target: &str) -> String {
    let archive = shell_single_quote(archive);
    let target = shell_single_quote(target);
    match format {
        ArchiveFormat::Zip => format!("unzip -q -n -- {archive} -d {target}"),
        ArchiveFormat::Tar => {
            format!("tar --no-same-owner --no-same-permissions -xf {archive} -C {target}")
        }
        ArchiveFormat::TarGzip => {
            format!("tar --no-same-owner --no-same-permissions -xzf {archive} -C {target}")
        }
        ArchiveFormat::TarBzip2 => {
            format!("tar --no-same-owner --no-same-permissions -xjf {archive} -C {target}")
        }
        ArchiveFormat::TarXz => {
            format!("tar --no-same-owner --no-same-permissions -xJf {archive} -C {target}")
        }
    }
}

fn validate_remote_path(path: &str, absolute: bool) -> AppResult<()> {
    let valid = !path.is_empty()
        && path.len() <= MAX_REMOTE_PATH_BYTES
        && (!absolute || path.starts_with('/'))
        && !path.chars().any(char::is_control);
    if valid {
        Ok(())
    } else {
        Err(AppErrorDto::new(
            "ssh.remote_path_invalid",
            "远程目录路径无效",
        ))
    }
}

fn validate_canonical_remote_directory_path(path: &str) -> AppResult<()> {
    validate_remote_path(path, true)?;
    let canonical_shape = path == "/"
        || (!path.ends_with('/')
            && path
                .split('/')
                .skip(1)
                .all(|component| !component.is_empty() && component != "." && component != ".."));
    if canonical_shape {
        Ok(())
    } else {
        Err(AppErrorDto::new(
            "ssh.remote_path_invalid",
            "远程目录路径无效",
        ))
    }
}

fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn valid_remote_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.len() <= MAX_REMOTE_NAME_BYTES
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

fn join_remote_path(parent: &str, child: &str) -> String {
    if parent == "/" {
        format!("/{child}")
    } else {
        format!("{}/{child}", parent.trim_end_matches('/'))
    }
}

fn remote_parent(path: &str) -> Option<String> {
    if path == "/" {
        return None;
    }
    let parent = path.trim_end_matches('/').rsplit_once('/')?.0;
    Some(if parent.is_empty() { "/" } else { parent }.to_string())
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub fn bash_change_directory_input(path: &str) -> AppResult<Vec<u8>> {
    validate_remote_path(path, true)?;
    Ok(format!("builtin cd -- {}\r", shell_single_quote(path)).into_bytes())
}

async fn open_exec_stream(
    session: &SharedSshSession,
    command: &str,
    cancellation: &CancellationToken,
) -> AppResult<ChannelStream<client::Msg>> {
    if command.is_empty() || command.len() > 16 * 1024 || command.chars().any(|value| value == '\0')
    {
        return Err(AppErrorDto::new("ssh.command_invalid", "远程文件命令无效"));
    }
    let mut channel = session
        .channel_open_session()
        .await
        .map_err(|_| AppErrorDto::new("ssh.exec_unavailable", "服务器拒绝创建远程文件命令通道"))?;
    channel
        .exec(true, command.as_bytes())
        .await
        .map_err(|_| AppErrorDto::new("ssh.exec_unavailable", "服务器拒绝执行远程文件命令"))?;
    wait_for_channel_success(
        &mut channel,
        tokio::time::Instant::now() + Duration::from_secs(10),
        cancellation,
        AppErrorDto::new("ssh.exec_unavailable", "服务器拒绝执行远程文件命令"),
    )
    .await?;
    Ok(channel.into_stream())
}

pub(crate) async fn execute_remote_command(
    session: &SharedSshSession,
    command: &str,
    cancellation: &CancellationToken,
) -> AppResult<()> {
    if command.is_empty() || command.len() > 16 * 1024 || command.chars().any(|value| value == '\0')
    {
        return Err(AppErrorDto::new("ssh.command_invalid", "远程文件命令无效"));
    }
    let mut channel = session
        .channel_open_session()
        .await
        .map_err(|_| AppErrorDto::new("ssh.exec_unavailable", "服务器拒绝创建远程文件命令通道"))?;
    channel
        .exec(true, command.as_bytes())
        .await
        .map_err(|_| AppErrorDto::new("ssh.exec_unavailable", "服务器拒绝执行远程文件命令"))?;
    wait_for_channel_success(
        &mut channel,
        tokio::time::Instant::now() + Duration::from_secs(10),
        cancellation,
        AppErrorDto::new("ssh.exec_unavailable", "服务器拒绝执行远程文件命令"),
    )
    .await?;
    let _ = channel.eof().await;
    let mut exit_status = None;
    let mut output_bytes = 0_usize;
    loop {
        let message = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                let _ = channel.close().await;
                return Err(AppErrorDto::new("ssh.transfer_cancelled", "远程文件操作已取消"));
            }
            message = channel.wait() => message,
        };
        match message {
            Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                output_bytes = output_bytes.saturating_add(data.len());
                if output_bytes > 64 * 1024 {
                    let _ = channel.close().await;
                    return Err(AppErrorDto::new(
                        "ssh.command_output_limit",
                        "远程文件命令输出过多",
                    ));
                }
            }
            Some(ChannelMsg::ExitStatus {
                exit_status: status,
            }) => exit_status = Some(status),
            Some(ChannelMsg::Eof | ChannelMsg::Close) | None => break,
            Some(_) => {}
        }
    }
    if exit_status == Some(0) {
        Ok(())
    } else {
        Err(AppErrorDto::new(
            "ssh.command_failed",
            "远程文件命令执行失败",
        ))
    }
}

#[derive(Default)]
pub(crate) struct RemoteSystemMetrics {
    pub(crate) uptime_seconds: Option<u64>,
    pub(crate) system_version: Option<String>,
    pub(crate) cpu_cores: Option<u32>,
    pub(crate) cpu_usage_percent: Option<f32>,
    pub(crate) memory: Option<(u64, u64)>,
    pub(crate) disk: Option<(u64, u64)>,
}

pub(crate) async fn collect_remote_system_metrics(
    session: &SharedSshSession,
    cancellation: &CancellationToken,
) -> AppResult<RemoteSystemMetrics> {
    let output = collect_remote_command_output(
        session,
        REMOTE_METRICS_COMMAND,
        cancellation,
        REMOTE_METRICS_TIMEOUT,
        MAX_REMOTE_METRICS_OUTPUT_BYTES,
    )
    .await?;
    if output.exit_status != Some(0) {
        return Err(AppErrorDto::new(
            "ssh.metrics_failed",
            "远程系统状态命令执行失败",
        ));
    }
    Ok(parse_remote_system_metrics(&output.stdout))
}

pub(crate) struct RemoteProcessInfo {
    pub(crate) pid: u32,
    pub(crate) name: String,
    pub(crate) cpu_usage_percent: Option<f32>,
    pub(crate) memory_bytes: u64,
}

pub(crate) async fn collect_remote_processes(
    session: &SharedSshSession,
    cancellation: &CancellationToken,
) -> AppResult<Vec<RemoteProcessInfo>> {
    let output = collect_remote_command_output(
        session,
        REMOTE_PROCESS_LIST_COMMAND,
        cancellation,
        REMOTE_PROCESS_TIMEOUT,
        MAX_REMOTE_PROCESS_OUTPUT_BYTES,
    )
    .await
    .map_err(|error| {
        if error.code == "terminal.closed" {
            error
        } else {
            tracing::debug!(code = %error.code, "SSH process list is unavailable");
            AppErrorDto::new("ssh.process_list_failed", "无法读取远程进程列表").retryable()
        }
    })?;
    if output.exit_status.is_some_and(|status| status != 0) {
        return Err(
            AppErrorDto::new("ssh.process_list_failed", "远程进程列表命令执行失败").retryable(),
        );
    }
    parse_remote_processes(&output.stdout).ok_or_else(|| {
        AppErrorDto::new(
            "ssh.process_list_protocol",
            "远程进程列表响应不完整，请重试",
        )
        .retryable()
    })
}

pub(crate) async fn terminate_remote_process(
    session: &SharedSshSession,
    pid: u32,
    expected_name: &str,
    cancellation: &CancellationToken,
) -> AppResult<()> {
    let command = remote_process_stop_command(pid, expected_name)?;
    collect_remote_command_output(
        session,
        &command,
        cancellation,
        REMOTE_PROCESS_TIMEOUT,
        4 * 1024,
    )
    .await
    .map_err(|error| {
        if error.code == "terminal.closed" {
            error
        } else {
            tracing::debug!(code = %error.code, pid, "SSH process termination failed");
            AppErrorDto::new(
                "ssh.process_stop_failed",
                "远程进程已退出、身份已变化、无权终止或拒绝了终止请求",
            )
        }
    })
    .and_then(|output| {
        if output.exit_status.is_some_and(|status| status != 0)
            || !output
                .stdout
                .lines()
                .any(|line| line == REMOTE_PROCESS_STOP_SUCCESS_MARKER)
        {
            return Err(AppErrorDto::new(
                "ssh.process_stop_failed",
                "远程进程已退出、身份已变化、无权终止或拒绝了终止请求",
            ));
        }
        Ok(())
    })
}

fn remote_process_stop_command(pid: u32, expected_name: &str) -> AppResult<String> {
    if pid <= 1 {
        return Err(AppErrorDto::new(
            "ssh.process_pid_invalid",
            "不允许终止系统初始进程",
        ));
    }
    let bounded_name = bounded_process_name(expected_name).filter(|name| name == expected_name);
    let expected_name = bounded_name
        .ok_or_else(|| AppErrorDto::new("ssh.process_name_invalid", "待终止的进程标识无效"))?;
    let command = format!(
        "target_pid={pid}\n\
         expected_name={}\n\
         current_uid=$(id -u 2>/dev/null) || exit 2\n\
         process_uid=\n\
         process_name=\n\
         if [ -r \"/proc/$target_pid/status\" ] && [ -r \"/proc/$target_pid/comm\" ]; then\n\
           while IFS=: read -r key value; do\n\
             if [ \"$key\" = Uid ]; then set -- $value; process_uid=$1; break; fi\n\
           done < \"/proc/$target_pid/status\"\n\
           IFS= read -r process_name < \"/proc/$target_pid/comm\"\n\
         else\n\
           process_record=$(ps -o uid=,comm= -p \"$target_pid\" 2>/dev/null) || exit 3\n\
           set -- $process_record\n\
           process_uid=$1\n\
           shift\n\
           process_name=$*\n\
         fi\n\
         [ -n \"$process_uid\" ] && [ \"$process_uid\" = \"$current_uid\" ] || exit 3\n\
         [ \"$process_name\" = \"$expected_name\" ] || exit 4\n\
         kill -TERM \"$target_pid\"\n\
         printf '%s\n' '__TOOLS_DESKTOP_PROCESS_STOP_OK__'\n",
        shell_single_quote(&expected_name),
    );
    Ok(command)
}

struct RemoteCommandOutput {
    stdout: String,
    exit_status: Option<u32>,
}

async fn collect_remote_command_output(
    session: &SharedSshSession,
    command: &str,
    cancellation: &CancellationToken,
    timeout: Duration,
    max_output_bytes: usize,
) -> AppResult<RemoteCommandOutput> {
    if command.is_empty()
        || command.len() > 16 * 1024
        || command.chars().any(|value| value == '\0')
        || max_output_bytes == 0
    {
        return Err(AppErrorDto::new("ssh.command_invalid", "远程指标命令无效"));
    }
    let deadline = tokio::time::Instant::now() + timeout;
    let mut channel = tokio::select! {
        biased;
        _ = cancellation.cancelled() => {
            return Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭"));
        }
        result = tokio::time::timeout_at(deadline, session.channel_open_session()) => {
            result
                .map_err(|_| AppErrorDto::new("ssh.exec_timeout", "远程命令执行超时"))?
                .map_err(|_| AppErrorDto::new("ssh.exec_unavailable", "服务器拒绝创建远程指标通道"))?
        }
    };
    let exec_result = tokio::select! {
        biased;
        _ = cancellation.cancelled() => {
            let _ = channel.close().await;
            return Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭"));
        }
        result = tokio::time::timeout_at(deadline, channel.exec(false, command.as_bytes())) => result,
    };
    let exec_result = match exec_result {
        Ok(result) => result
            .map_err(|_| AppErrorDto::new("ssh.exec_unavailable", "服务器拒绝执行远程指标命令")),
        Err(_) => Err(AppErrorDto::new("ssh.exec_timeout", "远程命令执行超时")),
    };
    if let Err(error) = exec_result {
        let _ = channel.close().await;
        return Err(error);
    }
    let _ = tokio::time::timeout_at(deadline, channel.eof()).await;

    let mut exit_status = None;
    let mut output = Vec::new();
    let mut output_bytes = 0_usize;
    loop {
        let message = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                let _ = channel.close().await;
                return Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭"));
            }
            result = tokio::time::timeout_at(deadline, channel.wait()) => {
                match result {
                    Ok(message) => message,
                    Err(_) => {
                        let _ = channel.close().await;
                        return Err(AppErrorDto::new("ssh.exec_timeout", "远程命令执行超时"));
                    }
                }
            }
        };
        match message {
            Some(ChannelMsg::Data { data }) => {
                output_bytes = output_bytes.saturating_add(data.len());
                if output_bytes > max_output_bytes {
                    let _ = channel.close().await;
                    return Err(AppErrorDto::new(
                        "ssh.exec_output_limit",
                        "远程命令输出超过限制",
                    ));
                }
                output.extend_from_slice(&data);
            }
            Some(ChannelMsg::ExtendedData { data, .. }) => {
                output_bytes = output_bytes.saturating_add(data.len());
                if output_bytes > max_output_bytes {
                    let _ = channel.close().await;
                    return Err(AppErrorDto::new(
                        "ssh.exec_output_limit",
                        "远程命令输出超过限制",
                    ));
                }
            }
            Some(ChannelMsg::ExitStatus {
                exit_status: status,
            }) => exit_status = Some(status),
            Some(ChannelMsg::Eof | ChannelMsg::Close) | None => break,
            Some(_) => {}
        }
    }
    Ok(RemoteCommandOutput {
        stdout: String::from_utf8_lossy(&output).into_owned(),
        exit_status,
    })
}

fn parse_remote_system_metrics(output: &str) -> RemoteSystemMetrics {
    let values = output
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect::<HashMap<_, _>>();
    let cpu_usage_percent = values
        .get("cpuSampleA")
        .and_then(|value| parse_metric_pair(value))
        .zip(
            values
                .get("cpuSampleB")
                .and_then(|value| parse_metric_pair(value)),
        )
        .and_then(|(first, second)| {
            let total = second.0.checked_sub(first.0)?;
            let idle = second.1.checked_sub(first.1)?;
            if total == 0 || idle > total {
                return None;
            }
            Some(((total - idle) as f64 * 100.0 / total as f64) as f32)
        });
    RemoteSystemMetrics {
        uptime_seconds: values
            .get("uptimeSeconds")
            .and_then(|value| value.trim().parse().ok()),
        system_version: values
            .get("systemVersion")
            .and_then(|value| bounded_metric_text(value)),
        cpu_cores: values
            .get("cpuCores")
            .and_then(|value| value.trim().parse().ok())
            .filter(|value| (1..=262_144).contains(value)),
        cpu_usage_percent,
        memory: values
            .get("memory")
            .and_then(|value| parse_metric_capacity(value)),
        disk: values
            .get("disk")
            .and_then(|value| parse_metric_capacity(value)),
    }
}

fn parse_remote_processes(output: &str) -> Option<Vec<RemoteProcessInfo>> {
    let mut completed = false;
    let mut processes = Vec::new();
    for line in output.lines() {
        if line == REMOTE_PROCESS_LIST_SUCCESS_MARKER {
            completed = true;
            continue;
        }
        if completed || processes.len() >= MAX_REMOTE_PROCESS_ROWS {
            continue;
        }
        if let Some(process) =
            (|| {
                let mut values = line.split_whitespace();
                let pid = values.next()?.parse::<u32>().ok().filter(|pid| *pid > 1)?;
                let cpu_value = values.next()?;
                let cpu_usage_percent =
                    if cpu_value == "-" {
                        None
                    } else {
                        Some(cpu_value.parse::<f32>().ok().filter(|value| {
                            value.is_finite() && (0.0..=1_000_000.0).contains(value)
                        })?)
                    };
                let memory_kib = values.next()?.parse::<u64>().ok()?;
                let memory_bytes = memory_kib.checked_mul(1024)?;
                let name = values.collect::<Vec<_>>().join(" ");
                let name = bounded_process_name(&name)?;
                Some(RemoteProcessInfo {
                    pid,
                    name,
                    cpu_usage_percent,
                    memory_bytes,
                })
            })()
        {
            processes.push(process);
        }
    }
    completed.then_some(processes)
}

fn bounded_process_name(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    Some(value.chars().take(160).collect())
}

fn parse_metric_pair(value: &str) -> Option<(u64, u64)> {
    let mut values = value.split_whitespace();
    let first = values.next()?.parse().ok()?;
    let second = values.next()?.parse().ok()?;
    values.next().is_none().then_some((first, second))
}

fn parse_metric_capacity(value: &str) -> Option<(u64, u64)> {
    let (used, total) = parse_metric_pair(value)?;
    (total > 0 && used <= total).then_some((used, total))
}

fn bounded_metric_text(value: &str) -> Option<String> {
    let value = value.trim();
    if value.chars().any(char::is_control) {
        return None;
    }
    let value = value.chars().take(160).collect::<String>();
    (!value.is_empty()).then_some(value)
}

pub(crate) async fn scp_download_entry(
    session: &SharedSshSession,
    remote_path: &str,
    expected_directory: bool,
    local_parent: &Path,
    cancellation: &CancellationToken,
) -> AppResult<PathBuf> {
    download_scp(
        session,
        remote_path,
        expected_directory,
        local_parent,
        &mut TransferRun::new(cancellation, None),
    )
    .await
}

async fn download_scp(
    session: &SharedSshSession,
    remote_path: &str,
    expected_directory: bool,
    local_parent: &Path,
    run: &mut TransferRun<'_>,
) -> AppResult<PathBuf> {
    let cancellation = run.cancellation;
    validate_remote_path(remote_path, true)?;
    validate_canonical_remote_directory_path(remote_parent(remote_path).as_deref().unwrap_or("/"))?;
    let name = remote_file_name(remote_path)?;
    validate_local_file_name(name)?;
    let local_parent = validate_local_directory(local_parent).await?;
    let target = available_local_path(&local_parent, name).await?;
    let command = format!(
        "scp -f {}-- {}",
        if expected_directory { "-r " } else { "" },
        shell_single_quote(remote_path)
    );
    let mut stream = run.open_scp(session, &command).await?;
    stream
        .write_all(&[0])
        .await
        .map_err(|_| AppErrorDto::new("ssh.scp_failed", "无法启动 SCP 下载"))?;

    let mut budget = RemoteTransferBudget {
        entries: 0,
        bytes: 0,
    };
    let staging = local_parent.join(format!(".tools-desktop-{}", uuid::Uuid::new_v4().simple()));
    tokio::fs::create_dir(&staging)
        .await
        .map_err(|_| AppErrorDto::new("ssh.local_create_failed", "无法创建本地暂存目录"))?;
    let receive = async {
        let record = read_scp_record(&mut stream).await?;
        let record_matches = match &record {
            ScpRecord::File {
                name: server_name, ..
            } => !expected_directory && server_name == name,
            ScpRecord::Directory { name: server_name } => expected_directory && server_name == name,
            ScpRecord::End => false,
        };
        if !record_matches {
            return Err(AppErrorDto::new(
                "ssh.scp_entry_changed",
                "SCP 下载项目类型或名称已变化，请刷新后重试",
            ));
        }
        receive_scp_record(&mut stream, &staging, record, &mut budget, run, 0).await?;
        run.checkpoint().await?;
        run.verify_size()
    };
    let result = tokio::select! {
        _ = cancellation.cancelled() => Err(transfer::cancelled_transfer()),
        result = receive => result,
    };
    drop(stream);
    let result = match result {
        Ok(()) => transfer::publish_local(staging.join(name), target).await,
        Err(error) => Err(error),
    };
    if tokio::fs::remove_dir_all(&staging).await.is_err() {
        return Err(run.cleanup_error(&result, false));
    }
    result
}

enum ScpRecord {
    File { name: String, size: u64 },
    Directory { name: String },
    End,
}

fn receive_scp_record<'a, S>(
    stream: &'a mut S,
    parent: &'a Path,
    record: ScpRecord,
    budget: &'a mut RemoteTransferBudget,
    run: &'a mut TransferRun<'_>,
    depth: usize,
) -> Pin<Box<dyn Future<Output = AppResult<PathBuf>> + Send + 'a>>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'a,
{
    Box::pin(async move {
        if depth > MAX_REMOTE_TRANSFER_DEPTH {
            return Err(AppErrorDto::new(
                "ssh.transfer_depth_limit",
                "远程目录层级过深",
            ));
        }
        run.checkpoint().await?;
        let (name, size) = match record {
            ScpRecord::File { name, size } => (name, Some(size)),
            ScpRecord::Directory { name } => (name, None),
            ScpRecord::End => {
                return Err(AppErrorDto::new("ssh.scp_protocol", "SCP 目录响应无效"));
            }
        };
        budget.record_entry()?;
        if let Some(size) = size {
            budget.record_bytes(size)?;
        }
        let target = parent.join(&name);
        if target.parent() != Some(parent) {
            return Err(AppErrorDto::new(
                "ssh.local_path_invalid",
                "SCP 下载目标路径无效",
            ));
        }
        match tokio::fs::symlink_metadata(&target).await {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(AppErrorDto::new(
                    "ssh.scp_protocol",
                    "SCP 下载包含重复项目名",
                ));
            }
            Err(_) => {
                return Err(AppErrorDto::new(
                    "ssh.local_path_invalid",
                    "无法检查本地保存位置",
                ));
            }
        }

        let Some(size) = size else {
            tokio::fs::create_dir(&target)
                .await
                .map_err(|_| AppErrorDto::new("ssh.local_create_failed", "无法创建本地目录"))?;
            if let Err(error) = write_scp_ack(stream).await {
                let _ = tokio::fs::remove_dir(&target).await;
                return Err(error);
            }
            loop {
                run.checkpoint().await?;
                let child = read_scp_record(stream).await?;
                if matches!(&child, ScpRecord::End) {
                    write_scp_ack(stream).await?;
                    break;
                }
                receive_scp_record(stream, &target, child, budget, run, depth + 1).await?;
            }
            return Ok(target);
        };
        if depth == 0 {
            run.file_size(size)?;
        }
        let mut file = tokio::fs::File::create_new(&target)
            .await
            .map_err(|_| AppErrorDto::new("ssh.local_create_failed", "无法创建本地文件"))?;
        write_scp_ack(stream).await?;
        let mut remaining = size;
        let mut buffer = vec![0_u8; REMOTE_TRANSFER_CHUNK_BYTES];
        while remaining > 0 {
            run.checkpoint().await?;
            let count = usize::try_from(remaining.min(buffer.len() as u64)).unwrap_or(buffer.len());
            stream
                .read_exact(&mut buffer[..count])
                .await
                .map_err(|_| AppErrorDto::new("ssh.scp_failed", "SCP 文件数据不完整"))?;
            file.write_all(&buffer[..count])
                .await
                .map_err(|_| AppErrorDto::new("ssh.local_write_failed", "写入本地文件失败"))?;
            remaining -= count as u64;
            run.advance(count as u64);
        }
        let mut terminator = [0_u8; 1];
        stream
            .read_exact(&mut terminator)
            .await
            .map_err(|_| AppErrorDto::new("ssh.scp_failed", "SCP 下载未正常结束"))?;
        if terminator[0] != 0 {
            return Err(AppErrorDto::new(
                "ssh.scp_failed",
                "远程服务器报告 SCP 下载失败",
            ));
        }
        file.flush()
            .await
            .map_err(|_| AppErrorDto::new("ssh.local_write_failed", "写入本地文件失败"))?;
        write_scp_ack(stream).await?;
        Ok(target)
    })
}

pub(crate) async fn scp_upload_file(
    session: &SharedSshSession,
    local_path: &Path,
    remote_path: &str,
    cancellation: &CancellationToken,
) -> AppResult<()> {
    send_scp(
        session,
        local_path,
        remote_path,
        &mut TransferRun::new(cancellation, None),
    )
    .await
}

async fn send_scp(
    session: &SharedSshSession,
    local_path: &Path,
    remote_path: &str,
    run: &mut TransferRun<'_>,
) -> AppResult<()> {
    validate_remote_path(remote_path, true)?;
    let metadata = tokio::fs::symlink_metadata(local_path)
        .await
        .map_err(|_| AppErrorDto::new("ssh.local_read_failed", "无法读取所选本地文件"))?;
    if !metadata.is_file()
        || transfer::linked(&metadata)
        || metadata.len() > MAX_REMOTE_TRANSFER_BYTES
    {
        return Err(AppErrorDto::new(
            "ssh.local_entry_unsupported",
            "所选项目不是可上传的普通文件",
        ));
    }
    run.start(Some(metadata.len()));
    let remote_parent = remote_parent(remote_path)
        .ok_or_else(|| AppErrorDto::new("ssh.remote_path_invalid", "远程目标路径无效"))?;
    let remote_name = remote_file_name(remote_path)?;
    let command = format!("scp -t -- {}", shell_single_quote(&remote_parent));
    let mut stream = run.open_scp(session, &command).await?;
    read_scp_ack(&mut stream).await?;
    let header = format!("C0644 {} {remote_name}\n", metadata.len());
    stream
        .write_all(header.as_bytes())
        .await
        .map_err(|_| AppErrorDto::new("ssh.scp_failed", "无法发送 SCP 文件信息"))?;
    read_scp_ack(&mut stream).await?;
    let mut file = tokio::fs::File::open(local_path)
        .await
        .map_err(|_| AppErrorDto::new("ssh.local_read_failed", "无法读取所选本地文件"))?;
    let mut buffer = vec![0_u8; REMOTE_TRANSFER_CHUNK_BYTES];
    loop {
        run.checkpoint().await?;
        let count = file
            .read(&mut buffer)
            .await
            .map_err(|_| AppErrorDto::new("ssh.local_read_failed", "读取本地文件失败"))?;
        if count == 0 {
            run.verify_size()?;
            break;
        }
        if run.done + count as u64 > metadata.len() {
            return Err(transfer::size_changed());
        }
        stream
            .write_all(&buffer[..count])
            .await
            .map_err(|_| AppErrorDto::new("ssh.scp_failed", "写入 SCP 文件数据失败"))?;
        run.advance(count as u64);
    }
    stream
        .write_all(&[0])
        .await
        .map_err(|_| AppErrorDto::new("ssh.scp_failed", "无法结束 SCP 文件上传"))?;
    read_scp_ack(&mut stream).await?;
    let _ = stream.shutdown().await;
    Ok(())
}

async fn read_scp_line<S: AsyncRead + Unpin>(stream: &mut S) -> AppResult<Vec<u8>> {
    let mut line = Vec::new();
    while line.len() < MAX_SCP_LINE_BYTES {
        let mut byte = [0_u8; 1];
        stream
            .read_exact(&mut byte)
            .await
            .map_err(|_| AppErrorDto::new("ssh.scp_failed", "SCP 连接意外关闭"))?;
        line.push(byte[0]);
        if byte[0] == b'\n' {
            return Ok(line);
        }
    }
    Err(AppErrorDto::new("ssh.scp_protocol", "SCP 响应行过长"))
}

async fn write_scp_ack<S: AsyncWrite + Unpin>(stream: &mut S) -> AppResult<()> {
    stream
        .write_all(&[0])
        .await
        .map_err(|_| AppErrorDto::new("ssh.scp_failed", "SCP 下载握手失败"))
}

async fn read_scp_record<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
) -> AppResult<ScpRecord> {
    loop {
        let line = read_scp_line(stream).await?;
        match line.first().copied() {
            Some(b'T') => {
                write_scp_ack(stream).await?;
            }
            Some(1 | 2) => {
                return Err(AppErrorDto::new(
                    "ssh.scp_failed",
                    "远程服务器拒绝 SCP 下载",
                ));
            }
            Some(b'E') if line == b"E\n" => return Ok(ScpRecord::End),
            Some(kind @ (b'C' | b'D')) => {
                let header = std::str::from_utf8(&line[1..])
                    .map_err(|_| AppErrorDto::new("ssh.scp_protocol", "SCP 下载响应无效"))?;
                let mut parts = header.trim_end_matches('\n').splitn(3, ' ');
                let mode = parts.next().unwrap_or_default();
                let size = parts
                    .next()
                    .and_then(|value| value.parse::<u64>().ok())
                    .ok_or_else(|| AppErrorDto::new("ssh.scp_protocol", "SCP 项目大小无效"))?;
                let name = parts
                    .next()
                    .ok_or_else(|| AppErrorDto::new("ssh.scp_protocol", "SCP 项目名无效"))?;
                if mode.len() != 4 || !mode.bytes().all(|value| matches!(value, b'0'..=b'7')) {
                    return Err(AppErrorDto::new("ssh.scp_protocol", "SCP 项目权限信息无效"));
                }
                validate_local_file_name(name)?;
                if kind == b'D' {
                    if size != 0 {
                        return Err(AppErrorDto::new("ssh.scp_protocol", "SCP 目录响应无效"));
                    }
                    return Ok(ScpRecord::Directory {
                        name: name.to_string(),
                    });
                }
                if size > MAX_REMOTE_TRANSFER_BYTES {
                    return Err(AppErrorDto::new(
                        "ssh.transfer_size_limit",
                        "传输内容超过 4 GiB 上限",
                    ));
                }
                return Ok(ScpRecord::File {
                    name: name.to_string(),
                    size,
                });
            }
            _ => {
                return Err(AppErrorDto::new("ssh.scp_protocol", "SCP 下载响应无效"));
            }
        }
    }
}

async fn read_scp_ack<S: AsyncRead + Unpin>(stream: &mut S) -> AppResult<()> {
    let mut status = [0_u8; 1];
    stream
        .read_exact(&mut status)
        .await
        .map_err(|_| AppErrorDto::new("ssh.scp_failed", "SCP 连接意外关闭"))?;
    match status[0] {
        0 => Ok(()),
        1 | 2 => {
            let _ = read_scp_line(stream).await;
            Err(AppErrorDto::new(
                "ssh.scp_failed",
                "远程服务器报告 SCP 操作失败",
            ))
        }
        _ => Err(AppErrorDto::new("ssh.scp_protocol", "SCP 响应无效")),
    }
}

fn remote_shell_command(nonce: &str, initial_cwd: Option<&str>) -> String {
    // Leave stdin attached to the PTY. A quoted here-document on a separate fd
    // keeps the bootstrap out of terminal history and needs no SFTP write.
    let cwd = initial_cwd.map_or_else(|| "\"$HOME\"".to_string(), shell_single_quote);
    let bootstrap = format!(
        r#"if command -v bash >/dev/null 2>&1 && [ -d /dev/fd ]; then
  exec bash --noprofile --rcfile /dev/fd/3 -i 3<<'TOOLS_DESKTOP_RC'
exec 3<&-
if [[ -r "$HOME/.bashrc" ]]; then
  source "$HOME/.bashrc"
fi
builtin cd -- {cwd} 2>/dev/null || builtin cd -- "$HOME"
__tools_desktop_emit_cwd() {{
  builtin printf '\033]633;R;{nonce};%s\007' "$PWD"
}}
if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
  PROMPT_COMMAND+=(__tools_desktop_emit_cwd)
else
  PROMPT_COMMAND="${{PROMPT_COMMAND-}}"$'\n''__tools_desktop_emit_cwd'
fi
PS1="${{PS1-}}"'\[\033]633;B;{nonce}\007\]'
TOOLS_DESKTOP_RC
fi
exec "${{SHELL:-/bin/sh}}" -i"#,
    );
    format!("exec sh -c {}", shell_single_quote(&bootstrap))
}

mod directory;
pub mod modem;
mod transfer;
use transfer::TransferRun;
pub(crate) use transfer::{TransferProgress, transfer_between};

pub struct SshShell {
    pending_output: Vec<u8>,
    session: SharedSshSession,
    channel: russh::Channel<client::Msg>,
    remote_files: Option<SharedSshRemoteFiles>,
    initial_cwd: Option<String>,
    verified_host_key: Option<String>,
    integration_nonce: Option<String>,
    socket_guard: Option<SocketGuard>,
    released: Arc<tokio::sync::Notify>,
}

pub(crate) type SharedSshSession = Arc<client::Handle<HostVerifier>>;

async fn wait_for_channel_success(
    channel: &mut russh::Channel<client::Msg>,
    deadline: tokio::time::Instant,
    cancellation: &CancellationToken,
    error: AppErrorDto,
) -> AppResult<()> {
    loop {
        let message = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(cancelled()),
            value = tokio::time::timeout_at(deadline, channel.wait()) => value.map_err(|_| timed_out())?,
        };
        match message {
            Some(ChannelMsg::Success) => return Ok(()),
            Some(ChannelMsg::Failure | ChannelMsg::Eof | ChannelMsg::Close) | None => {
                return Err(error);
            }
            Some(_) => {}
        }
    }
}

async fn open_pty_channel(
    session: &mut client::Handle<HostVerifier>,
    columns: u16,
    rows: u16,
    deadline: tokio::time::Instant,
    cancellation: &CancellationToken,
) -> AppResult<russh::Channel<client::Msg>> {
    let mut channel = session
        .channel_open_session()
        .await
        .map_err(|_| AppErrorDto::new("ssh.session_rejected", "服务器拒绝创建 SSH 终端会话"))?;
    channel
        .request_pty(
            true,
            "xterm-256color",
            u32::from(columns),
            u32::from(rows),
            0,
            0,
            &[],
        )
        .await
        .map_err(|_| AppErrorDto::new("ssh.pty_rejected", "服务器拒绝分配 SSH PTY"))?;
    wait_for_channel_success(
        &mut channel,
        deadline,
        cancellation,
        AppErrorDto::new("ssh.pty_rejected", "服务器拒绝分配 SSH PTY"),
    )
    .await?;
    Ok(channel)
}

impl SshShell {
    pub(crate) fn verified_host_key(&self) -> Option<&str> {
        self.verified_host_key.as_deref()
    }

    pub fn initial_cwd(&self) -> Option<String> {
        self.initial_cwd.clone()
    }

    pub fn integration_nonce(&self) -> Option<String> {
        self.integration_nonce.clone()
    }

    pub fn remote_files(&self) -> Option<SharedSshRemoteFiles> {
        self.remote_files.clone()
    }

    pub(crate) fn session_handle(&self) -> SharedSshSession {
        Arc::clone(&self.session)
    }

    pub async fn write(&self, data: Vec<u8>) -> AppResult<()> {
        self.channel
            .data_bytes(data)
            .await
            .map_err(|_| AppErrorDto::new("ssh.write_failed", "无法写入 SSH 终端"))
    }

    pub async fn resize(&self, columns: u16, rows: u16) -> AppResult<()> {
        self.channel
            .window_change(u32::from(columns), u32::from(rows), 0, 0)
            .await
            .map_err(|_| AppErrorDto::new("ssh.resize_failed", "无法调整 SSH 终端尺寸"))
    }

    pub async fn next_event(&mut self) -> SshShellEvent {
        if !self.pending_output.is_empty() {
            return SshShellEvent::Output(std::mem::take(&mut self.pending_output));
        }
        loop {
            match self.channel.wait().await {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    return SshShellEvent::Output(data.to_vec());
                }
                Some(ChannelMsg::ExitStatus { exit_status }) => {
                    return SshShellEvent::Exited(i32::try_from(exit_status).ok());
                }
                Some(ChannelMsg::ExitSignal { .. }) => return SshShellEvent::Exited(None),
                Some(ChannelMsg::Eof | ChannelMsg::Close) | None => {
                    return SshShellEvent::Closed;
                }
                Some(_) => {}
            }
        }
    }

    pub async fn close(mut self) -> AppResult<()> {
        if let Some(remote_files) = self.remote_files.take() {
            let _ = tokio::time::timeout(CLEANUP_TIMEOUT, async {
                let mut remote_files = remote_files.lock().await;
                remote_files.close().await;
            })
            .await;
        }
        let _ = tokio::time::timeout(Duration::from_millis(100), self.channel.eof()).await;
        let _ = tokio::time::timeout(Duration::from_millis(100), self.channel.close()).await;
        let _ = tokio::time::timeout(
            Duration::from_millis(100),
            self.session.disconnect(
                russh::Disconnect::ByApplication,
                "Terminal session closed",
                "en",
            ),
        )
        .await;
        drop(self.channel);
        drop(self.session);
        drop(self.socket_guard.take());
        tokio::time::timeout(CLEANUP_TIMEOUT, self.released.notified())
            .await
            .map_err(|_| AppErrorDto::new("ssh.cleanup_failed", "SSH 终端连接未能及时释放"))?;
        Ok(())
    }
}

// An authenticated connection owns its socket until a terminal takes it over
// or a single non-interactive project operation finishes.
pub(crate) struct SshTransport {
    pub session: client::Handle<HostVerifier>,
    pub verified_host_key: Option<String>,
    guard: SocketGuard,
    released: Arc<tokio::sync::Notify>,
}

impl SshTransport {
    pub async fn close(self) -> AppResult<()> {
        let _ = tokio::time::timeout(
            CLEANUP_TIMEOUT,
            self.session.disconnect(
                russh::Disconnect::ByApplication,
                "Project operation finished",
                "en",
            ),
        )
        .await;
        drop(self.session);
        drop(self.guard);
        wait_for_ssh_release(self.released).await
    }
}

async fn wait_for_ssh_release(released: Arc<tokio::sync::Notify>) -> AppResult<()> {
    tokio::time::timeout(CLEANUP_TIMEOUT, released.notified())
        .await
        .map_err(|_| AppErrorDto::new("ssh.cleanup_failed", "SSH 终端连接未能及时释放"))
}

pub(crate) async fn open_ssh_transport(
    connection: PreparedSshAsset,
    deadline: tokio::time::Instant,
    cancellation: &CancellationToken,
) -> AppResult<SshTransport> {
    let PreparedSshAsset {
        host,
        port,
        username,
        host_key_fingerprint: expected_fingerprint,
        authentication,
    } = connection;
    let stream = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(cancelled()),
        value = tokio::time::timeout_at(deadline, tokio::net::TcpStream::connect((host.trim_matches(['[', ']']), port))) => value.map_err(|_| timed_out())?.map_err(|_| AppErrorDto::new("ssh.connect_failed", "无法连接 SSH 主机，请检查地址、端口和防火墙"))?,
    };
    let stream = stream
        .into_std()
        .map_err(|_| AppErrorDto::new("ssh.socket_failed", "无法准备 SSH 连接"))?;
    let guard = SocketGuard(
        stream
            .try_clone()
            .map_err(|_| AppErrorDto::new("ssh.socket_failed", "无法管理 SSH 连接"))?,
    );
    let released = Arc::new(tokio::sync::Notify::new());
    let stream = TrackedStream {
        stream: tokio::net::TcpStream::from_std(stream)
            .map_err(|_| AppErrorDto::new("ssh.socket_failed", "无法准备 SSH 连接"))?,
        _release: StreamRelease(released.clone()),
    };
    let observed = Arc::new(Mutex::new(None));
    let fingerprint = observed.clone();
    let expected = expected_fingerprint.clone();
    let verified_key = Arc::new(Mutex::new(None));
    let exchange = async {
        let config = client::Config {
            inactivity_timeout: None,
            keepalive_interval: Some(Duration::from_secs(30)),
            keepalive_max: 3,
            window_size: 1024 * 1024,
            maximum_packet_size: 32768,
            channel_buffer_size: 8,
            nodelay: true,
            ..Default::default()
        };
        let mut session = client::connect_stream(
            Arc::new(config),
            stream,
            HostVerifier {
                expected: Some(expected.clone()),
                observed,
                verified_key: Some(verified_key.clone()),
            },
        )
        .await
        .map_err(|_| {
            if fingerprint
                .lock()
                .as_ref()
                .is_some_and(|actual| actual != &expected)
            {
                AppErrorDto::new(
                    "ssh.host_key_changed",
                    "服务器主机指纹与已确认值不一致，连接已阻止",
                )
            } else {
                AppErrorDto::new(
                    "ssh.handshake_failed",
                    "SSH 握手失败，请确认服务和算法兼容性",
                )
            }
        })?;
        let authenticated = match authentication {
            PreparedAuthentication::None => session.authenticate_none(&username).await,
            PreparedAuthentication::Password(password) => {
                session
                    .authenticate_password(&username, password.as_str())
                    .await
            }
            PreparedAuthentication::PrivateKey(key) => {
                let hash = session
                    .best_supported_rsa_hash()
                    .await
                    .map_err(|_| {
                        AppErrorDto::new("ssh.authentication_failed", "无法协商私钥签名算法")
                    })?
                    .flatten();
                session
                    .authenticate_publickey(&username, PrivateKeyWithHashAlg::new(key, hash))
                    .await
            }
        }
        .map_err(|_| {
            AppErrorDto::new(
                "ssh.authentication_failed",
                "SSH 认证失败，请检查用户名与凭据",
            )
        })?;
        if !authenticated.success() {
            return Err(AppErrorDto::new(
                "ssh.authentication_rejected",
                "服务器拒绝认证，请检查用户名、密码或私钥",
            ));
        }
        Ok(session)
    };
    let result = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(cancelled()),
        value = tokio::time::timeout_at(deadline, exchange) => value.unwrap_or_else(|_| Err(timed_out())),
    };
    match result {
        Ok(session) => Ok(SshTransport {
            session,
            verified_host_key: verified_key.lock().clone(),
            guard,
            released,
        }),
        Err(error) => {
            drop(guard);
            wait_for_ssh_release(released).await?;
            Err(error)
        }
    }
}

pub async fn open_ssh_shell(
    connection: PreparedSshAsset,
    starting_directory: Option<String>,
    columns: u16,
    rows: u16,
    cancellation: CancellationToken,
) -> AppResult<SshShell> {
    let deadline = tokio::time::Instant::now() + TEST_TIMEOUT;
    let SshTransport {
        mut session,
        verified_host_key,
        guard,
        released,
    } = open_ssh_transport(connection, deadline, &cancellation).await?;
    let exchange = async {
        let mut remote_files =
            match tokio::time::timeout(SFTP_START_TIMEOUT, SshRemoteFiles::connect(&session)).await
            {
                Ok(Ok(remote_files)) => Some(remote_files),
                Ok(Err(error)) => {
                    tracing::debug!(code = %error.code, "SSH server has no usable SFTP subsystem");
                    None
                }
                Err(_) => {
                    tracing::debug!("SSH SFTP initialization timed out");
                    None
                }
            };
        let initial_cwd = if let Some(files) = remote_files.as_mut()
            && let Ok(home) = files.canonical_directory(".").await
        {
            // The home path was just canonicalized and checked above.
            match starting_directory.as_deref() {
                Some(requested) if requested != home => Some(
                    files
                        .resolve_directory(&home, requested)
                        .await
                        .unwrap_or(home),
                ),
                _ => Some(home),
            }
        } else {
            None
        };

        let mut channel =
            open_pty_channel(&mut session, columns, rows, deadline, &cancellation).await?;
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let command = remote_shell_command(&nonce, initial_cwd.as_deref());
        let integrated = channel.exec(true, command.as_bytes()).await.is_ok()
            && wait_for_channel_success(
                &mut channel,
                deadline,
                &cancellation,
                AppErrorDto::new(
                    "ssh.shell_integration_rejected",
                    "服务器拒绝启动带目录同步的 SSH Shell",
                ),
            )
            .await
            .is_ok();
        if !integrated {
            let _ = channel.close().await;
            channel =
                open_pty_channel(&mut session, columns, rows, deadline, &cancellation).await?;
            channel.request_shell(true).await.map_err(|_| {
                AppErrorDto::new("ssh.shell_rejected", "服务器拒绝启动交互式 Shell")
            })?;
            wait_for_channel_success(
                &mut channel,
                deadline,
                &cancellation,
                AppErrorDto::new("ssh.shell_rejected", "服务器拒绝启动交互式 Shell"),
            )
            .await?;
        }
        Ok((
            session,
            channel,
            remote_files.map(|files| Arc::new(tokio::sync::Mutex::new(files))),
            initial_cwd,
            integrated.then_some(nonce),
        ))
    };
    let result = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(cancelled()),
        value = tokio::time::timeout_at(deadline, exchange) => value.unwrap_or_else(|_| Err(timed_out())),
    };
    match result {
        Ok((session, channel, remote_files, initial_cwd, integration_nonce)) => Ok(SshShell {
            pending_output: Vec::new(),
            session: Arc::new(session),
            channel,
            remote_files,
            initial_cwd,
            verified_host_key,
            integration_nonce,
            socket_guard: Some(guard),
            released,
        }),
        Err(error) => {
            drop(guard);
            wait_for_ssh_release(released).await?;
            Err(error)
        }
    }
}

pub fn decode_private_key(
    raw: &str,
    passphrase: Option<&str>,
) -> AppResult<russh::keys::PrivateKey> {
    use base64::Engine;
    let invalid = || {
        AppErrorDto::new(
            "ssh.key_invalid",
            "私钥格式无效或口令错误，请选择 OpenSSH 或未加密 PEM 私钥",
        )
    };
    if raw.len() > 256 * 1024 || passphrase.is_some_and(|value| value.len() > 1024) {
        return Err(invalid());
    }
    if raw.contains("BEGIN OPENSSH PRIVATE KEY") {
        let encoded = zeroize::Zeroizing::new(
            raw.lines()
                .filter(|line| !line.starts_with("-----"))
                .collect::<String>(),
        );
        let decoded = zeroize::Zeroizing::new(
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|_| invalid())?,
        );
        let mut bytes = decoded
            .strip_prefix(b"openssh-key-v1\0")
            .ok_or_else(invalid)?;
        fn field<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
            let size = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
            let value = bytes.get(4..4usize.checked_add(size)?)?;
            *bytes = &bytes[4 + size..];
            Some(value)
        }
        let _cipher = field(&mut bytes).ok_or_else(invalid)?;
        let kdf = field(&mut bytes).ok_or_else(invalid)?;
        let mut options = field(&mut bytes).ok_or_else(invalid)?;
        if kdf == b"bcrypt" {
            field(&mut options).ok_or_else(invalid)?;
            let rounds = u32::from_be_bytes(options.try_into().map_err(|_| invalid())?);
            if rounds == 0 || rounds > 64 {
                return Err(AppErrorDto::new(
                    "ssh.key_kdf_limit",
                    "私钥加密轮数超过支持上限 64，请在本机转换后导入",
                ));
            }
        } else if kdf != b"none" {
            return Err(invalid());
        }
    } else if raw.contains("ENCRYPTED") || raw.contains("Proc-Type:") {
        return Err(invalid());
    }
    let key = russh::keys::decode_secret_key(raw, passphrase).map_err(|_| invalid())?;
    if key.public_key().to_bytes().map_err(|_| invalid())?.len() > 2048 {
        return Err(invalid());
    }
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::{
        keys::{PrivateKey, PublicKey, ssh_key::private::Ed25519Keypair},
        server,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    fn key(seed: u8) -> PrivateKey {
        Ed25519Keypair::from_seed(&[seed; 32]).into()
    }

    #[test]
    fn sftp_attributes_preserve_remote_identity_and_permissions() {
        let mut payload = Vec::new();
        put_u32(
            &mut payload,
            SFTP_ATTR_SIZE | SFTP_ATTR_UID_GID | SFTP_ATTR_PERMISSIONS | SFTP_ATTR_ACMODTIME,
        );
        put_u64(&mut payload, 42);
        put_u32(&mut payload, 1000);
        put_u32(&mut payload, 100);
        put_u32(&mut payload, 0o100750);
        put_u32(&mut payload, 1_700_000_000);
        put_u32(&mut payload, 1_700_000_100);

        let attributes = SftpReader::new(&payload).read_attributes().unwrap();
        assert_eq!(attributes.size, Some(42));
        assert_eq!(attributes.user_id, Some(1000));
        assert_eq!(attributes.group_id, Some(100));
        assert_eq!(attributes.permissions, Some(0o100750));
        assert_eq!(attributes.modified_at, Some(1_700_000_100));
    }

    #[test]
    fn remote_metrics_parser_calculates_usage_and_capacities() {
        let metrics = parse_remote_system_metrics(
            "systemVersion=Ubuntu 24.04.3 LTS\n\
             cpuCores=16\n\
             uptimeSeconds=93784\n\
             cpuSampleA=1000 200\n\
             cpuSampleB=1200 250\n\
             memory=6442450944 17179869184\n\
             disk=107374182400 214748364800\n",
        );
        assert_eq!(
            metrics.system_version.as_deref(),
            Some("Ubuntu 24.04.3 LTS")
        );
        assert_eq!(metrics.cpu_cores, Some(16));
        assert_eq!(metrics.uptime_seconds, Some(93_784));
        assert_eq!(metrics.cpu_usage_percent, Some(75.0));
        assert_eq!(metrics.memory, Some((6_442_450_944, 17_179_869_184)));
        assert_eq!(metrics.disk, Some((107_374_182_400, 214_748_364_800)));
    }

    #[test]
    fn remote_metrics_parser_rejects_invalid_or_unbounded_values() {
        let metrics = parse_remote_system_metrics(
            "systemVersion=\u{1b}[31mLinux\n\
             cpuCores=0\n\
             cpuSampleA=100 90\n\
             cpuSampleB=110 120\n\
             memory=12 10\n\
             disk=0 0\n",
        );
        assert_eq!(metrics.system_version, None);
        assert_eq!(metrics.cpu_cores, None);
        assert_eq!(metrics.cpu_usage_percent, None);
        assert_eq!(metrics.memory, None);
        assert_eq!(metrics.disk, None);
    }

    #[test]
    fn remote_process_parser_bounds_and_validates_rows() {
        let processes = parse_remote_processes(
            "2954853 1.0 1677721 mysqld\n\
             125430 0.9 130048 sub2api\n\
             1 99.0 1 init\n\
             invalid 4.0 10 ignored\n\
             99 NaN 10 ignored\n\
             __TOOLS_DESKTOP_PROCESS_LIST_OK__\n",
        )
        .unwrap();
        assert_eq!(processes.len(), 2);
        assert_eq!(processes[0].pid, 2_954_853);
        assert_eq!(processes[0].name, "mysqld");
        assert_eq!(processes[0].cpu_usage_percent, Some(1.0));
        assert_eq!(processes[0].memory_bytes, 1_717_986_304);
        assert_eq!(processes[1].pid, 125_430);

        let busybox_processes =
            parse_remote_processes("88 - 256 worker\n__TOOLS_DESKTOP_PROCESS_LIST_OK__\n").unwrap();
        assert_eq!(busybox_processes.len(), 1);
        assert_eq!(busybox_processes[0].cpu_usage_percent, None);
        assert!(parse_remote_processes("88 0.0 256 worker\n").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn remote_process_list_command_falls_back_to_busybox_shape() {
        let mock_commands = r#"
id() {
  case "$1" in
    -u) printf '1000\n' ;;
    -un) printf 'tester\n' ;;
    *) return 1 ;;
  esac
}
ps() {
  case "$*" in
    '-u tester -o pid=,ppid=,pcpu=,rss=,comm=') return 1 ;;
    '-u tester -o pid=,ppid=,rss=,comm=') return 1 ;;
    '-eo uid=,pid=,ppid=,pcpu=,rss=,comm=') return 1 ;;
    '-axo uid=,pid=,ppid=,%cpu=,rss=,comm=') return 1 ;;
    '-o user,pid,ppid,pcpu,rss,comm') return 1 ;;
    '-o user,pid,ppid,rss,comm')
      printf 'USER PID PPID RSS COMMAND\ntester 88 2 256 worker\n'
      ;;
    *) return 1 ;;
  esac
}
"#;
        let script = [mock_commands, REMOTE_PROCESS_LIST_COMMAND].concat();
        let output = std::process::Command::new("sh")
            .args(["-c", &script])
            .output()
            .unwrap();
        assert!(output.status.success());
        let stdout = String::from_utf8(output.stdout).unwrap();
        let processes = parse_remote_processes(&stdout).unwrap();
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].pid, 88);
        assert_eq!(processes[0].name, "worker");
        assert_eq!(processes[0].cpu_usage_percent, None);
        assert_eq!(processes[0].memory_bytes, 256 * 1024);
    }

    #[test]
    fn remote_process_stop_command_revalidates_identity_and_quotes_names() {
        let command = remote_process_stop_command(42, "worker's job").unwrap();
        assert!(command.contains("target_pid=42"));
        assert!(command.contains("expected_name='worker'\\''s job'"));
        assert!(command.contains("process_uid"));
        assert!(command.contains("process_name"));
        assert!(command.contains("/proc/$target_pid/status"));
        assert!(command.contains("__TOOLS_DESKTOP_PROCESS_STOP_OK__"));
        assert!(!command.contains("awk"));
        assert_eq!(
            remote_process_stop_command(1, "init").unwrap_err().code,
            "ssh.process_pid_invalid"
        );
        assert_eq!(
            remote_process_stop_command(42, "bad\nname")
                .unwrap_err()
                .code,
            "ssh.process_name_invalid"
        );
    }

    #[tokio::test]
    async fn ssh_latency_probe_measures_a_reachable_endpoint_without_authenticating() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let accepted = tokio::spawn(async move { listener.accept().await.unwrap() });

        let latency = probe_ssh_latency(
            "127.0.0.1",
            address.port(),
            Duration::from_secs(1),
            CancellationToken::new(),
        )
        .await
        .unwrap();

        assert!(latency < 1_000);
        accepted.await.unwrap();
    }
    #[tokio::test]
    async fn ssh_latency_probe_honors_precancelled_requests() {
        let cancellation = CancellationToken::new();
        cancellation.cancel();

        assert_eq!(
            probe_ssh_latency("127.0.0.1", 22, Duration::from_secs(1), cancellation,)
                .await
                .err()
                .unwrap()
                .code,
            "connection.cancelled"
        );
    }
    struct TestServer {
        public_key: PublicKey,
        allow_none: bool,
        allow_session: bool,
        attempts: Arc<AtomicUsize>,
    }
    impl server::Handler for TestServer {
        type Error = russh::Error;
        async fn auth_none(&mut self, user: &str) -> Result<server::Auth, Self::Error> {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            Ok(if self.allow_none && user == "tester" {
                server::Auth::Accept
            } else {
                server::Auth::reject()
            })
        }
        async fn auth_password(
            &mut self,
            user: &str,
            password: &str,
        ) -> Result<server::Auth, Self::Error> {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            Ok(
                if user == "tester" && password == "isolated-test-password" {
                    server::Auth::Accept
                } else {
                    server::Auth::reject()
                },
            )
        }
        async fn auth_publickey(
            &mut self,
            user: &str,
            public: &PublicKey,
        ) -> Result<server::Auth, Self::Error> {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            Ok(if user == "tester" && public == &self.public_key {
                server::Auth::Accept
            } else {
                server::Auth::reject()
            })
        }
        async fn channel_open_session(
            &mut self,
            _channel: russh::Channel<server::Msg>,
            reply: server::ChannelOpenHandle,
            _session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            if self.allow_session {
                reply.accept().await;
            }
            Ok(())
        }
        async fn pty_request(
            &mut self,
            channel: russh::ChannelId,
            _term: &str,
            _col_width: u32,
            _row_height: u32,
            _pix_width: u32,
            _pix_height: u32,
            _modes: &[(russh::Pty, u32)],
            session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            session.channel_success(channel)?;
            Ok(())
        }
        async fn shell_request(
            &mut self,
            channel: russh::ChannelId,
            session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            session.channel_success(channel)?;
            Ok(())
        }
        async fn subsystem_request(
            &mut self,
            channel: russh::ChannelId,
            _name: &str,
            session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            session.channel_failure(channel)?;
            Ok(())
        }
        async fn exec_request(
            &mut self,
            channel: russh::ChannelId,
            command: &[u8],
            session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            if command == b"process-list-test" {
                session.data(
                    channel,
                    b"88 1.0 128 worker\n__TOOLS_DESKTOP_PROCESS_LIST_OK__\n".to_vec(),
                )?;
                session.eof(channel)?;
                session.close(channel)?;
            } else {
                session.channel_failure(channel)?;
            }
            Ok(())
        }
        async fn data(
            &mut self,
            channel: russh::ChannelId,
            data: &[u8],
            session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            session.data(channel, data.to_vec())?;
            Ok(())
        }
    }
    struct TcpForwardServer {
        target: SocketAddr,
    }
    impl server::Handler for TcpForwardServer {
        type Error = russh::Error;

        async fn auth_none(&mut self, user: &str) -> Result<server::Auth, Self::Error> {
            Ok(if user == "tester" {
                server::Auth::Accept
            } else {
                server::Auth::reject()
            })
        }

        async fn channel_open_direct_tcpip(
            &mut self,
            channel: russh::Channel<server::Msg>,
            _host_to_connect: &str,
            _port_to_connect: u32,
            _originator_address: &str,
            _originator_port: u32,
            reply: server::ChannelOpenHandle,
            _session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            let Ok(mut target) = TcpStream::connect(self.target).await else {
                return Ok(());
            };
            reply.accept().await;
            tokio::spawn(async move {
                let mut channel = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut target, &mut channel).await;
            });
            Ok(())
        }
    }
    async fn run_case(
        auth: PreparedAuthentication,
        trusted: Option<bool>,
        allow_none: bool,
        allow_session: bool,
    ) -> (AppResult<ConnectionTestResult>, usize) {
        let host_key = key(7);
        let fingerprint = host_key
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let attempts = Arc::new(AtomicUsize::new(0));
        let server = TestServer {
            public_key: key(9).public_key().clone(),
            allow_none,
            allow_session,
            attempts: attempts.clone(),
        };
        let server_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let config = server::Config {
                keys: vec![host_key],
                auth_rejection_time: Duration::ZERO,
                auth_rejection_time_initial: Some(Duration::ZERO),
                inactivity_timeout: Some(Duration::from_secs(3)),
                ..Default::default()
            };
            if let Ok(session) = server::run_stream(Arc::new(config), stream, server).await {
                let _ = session.await;
            }
        });
        let expected = trusted.map(|correct| {
            if correct {
                fingerprint
            } else {
                "SHA256:wrong-host".into()
            }
        });
        let result = test_ssh(
            "127.0.0.1",
            address.port(),
            "tester",
            expected,
            auth,
            CancellationToken::new(),
        )
        .await;
        tokio::time::timeout(Duration::from_secs(3), server_task)
            .await
            .unwrap()
            .unwrap();
        // The listener and server session must have both gone away.
        assert!(tokio::net::TcpStream::connect(address).await.is_err());
        (result, attempts.load(Ordering::SeqCst))
    }
    fn password(value: &str) -> PreparedAuthentication {
        PreparedAuthentication::Password(zeroize::Zeroizing::new(value.into()))
    }
    #[tokio::test]
    async fn ssh_real_password_authentication_and_session_succeed() {
        assert!(matches!(
            run_case(password("isolated-test-password"), Some(true), false, true)
                .await
                .0
                .unwrap(),
            ConnectionTestResult::Connected { .. }
        ));
    }

    #[tokio::test]
    async fn database_tcp_tunnel_forwards_data_and_releases_listener_and_ssh_session() {
        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_address = echo_listener.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = echo_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buffer = [0; 4096];
                    loop {
                        let Ok(size) = stream.read(&mut buffer).await else {
                            break;
                        };
                        if size == 0 || stream.write_all(&buffer[..size]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let host_key = key(45);
        let fingerprint = host_key
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();
        let ssh_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ssh_address = ssh_listener.local_addr().unwrap();
        let ssh_task = tokio::spawn(async move {
            let (stream, _) = ssh_listener.accept().await.unwrap();
            let config = server::Config {
                keys: vec![host_key],
                auth_rejection_time: Duration::ZERO,
                auth_rejection_time_initial: Some(Duration::ZERO),
                inactivity_timeout: Some(Duration::from_secs(5)),
                ..Default::default()
            };
            if let Ok(session) = server::run_stream(
                Arc::new(config),
                stream,
                TcpForwardServer {
                    target: echo_address,
                },
            )
            .await
            {
                let _ = session.await;
            }
        });
        let listener = SshTcpTunnelListener::bind("127.0.0.1", echo_address.port())
            .await
            .unwrap();
        let local_address = listener.local_address();
        let tunnel = listener
            .start(
                PreparedSshAsset {
                    host: "127.0.0.1".into(),
                    port: ssh_address.port(),
                    username: "tester".into(),
                    host_key_fingerprint: fingerprint,
                    authentication: PreparedAuthentication::None,
                },
                CancellationToken::new(),
                Duration::from_secs(3),
            )
            .await
            .unwrap();
        let mut client = TcpStream::connect(local_address).await.unwrap();
        client.write_all(b"database-packet").await.unwrap();
        let mut response = [0; 15];
        tokio::time::timeout(Duration::from_secs(2), client.read_exact(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&response, b"database-packet");
        drop(client);
        tunnel.close().await.unwrap();
        assert!(TcpStream::connect(local_address).await.is_err());
        tokio::time::timeout(Duration::from_secs(2), ssh_task)
            .await
            .unwrap()
            .unwrap();
        echo_task.abort();
        let _ = echo_task.await;
    }

    #[tokio::test]
    #[ignore = "requires isolated MYSQL_TEST_PORT from the P8 MySQL fixture"]
    async fn database_tcp_tunnel_runs_a_real_mysql_query_and_releases_all_sessions() {
        use sqlx::{ConnectOptions, Connection};

        let mysql_port = std::env::var("MYSQL_TEST_PORT")
            .expect("isolated P8 fixture")
            .parse::<u16>()
            .expect("fixture port");
        let target = SocketAddr::from(([127, 0, 0, 1], mysql_port));
        let host_key = key(46);
        let fingerprint = host_key
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();
        let ssh_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ssh_address = ssh_listener.local_addr().unwrap();
        let ssh_task = tokio::spawn(async move {
            let (stream, _) = ssh_listener.accept().await.unwrap();
            let config = server::Config {
                keys: vec![host_key],
                auth_rejection_time: Duration::ZERO,
                auth_rejection_time_initial: Some(Duration::ZERO),
                inactivity_timeout: Some(Duration::from_secs(10)),
                ..Default::default()
            };
            if let Ok(session) =
                server::run_stream(Arc::new(config), stream, TcpForwardServer { target }).await
            {
                let _ = session.await;
            }
        });
        let listener = SshTcpTunnelListener::bind("127.0.0.1", mysql_port)
            .await
            .unwrap();
        let local_address = listener.local_address();
        let tunnel = listener
            .start(
                PreparedSshAsset {
                    host: "127.0.0.1".into(),
                    port: ssh_address.port(),
                    username: "tester".into(),
                    host_key_fingerprint: fingerprint,
                    authentication: PreparedAuthentication::None,
                },
                CancellationToken::new(),
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        let options = sqlx::mysql::MySqlConnectOptions::new()
            .host("127.0.0.1")
            .port(local_address.port())
            .username("toolbox_p8_reader")
            .ssl_mode(sqlx::mysql::MySqlSslMode::Disabled)
            .disable_statement_logging();
        let mut connection = sqlx::mysql::MySqlConnection::connect_with(&options)
            .await
            .unwrap();
        let result = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = 'toolbox_p8'",
        )
        .fetch_one(&mut connection)
        .await;
        let _ = sqlx::Connection::close(connection).await;
        tunnel.close().await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), ssh_task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.unwrap(), 1);
    }
    #[tokio::test]
    async fn ssh_real_private_key_signature_is_verified() {
        assert!(matches!(
            run_case(
                PreparedAuthentication::PrivateKey(Arc::new(key(9))),
                Some(true),
                false,
                true
            )
            .await
            .0
            .unwrap(),
            ConnectionTestResult::Connected { .. }
        ));
        assert_eq!(
            run_case(
                PreparedAuthentication::PrivateKey(Arc::new(key(10))),
                Some(true),
                false,
                true
            )
            .await
            .0
            .err()
            .unwrap()
            .code,
            "ssh.authentication_rejected"
        );
    }
    #[tokio::test]
    async fn ssh_real_password_and_none_rejections_are_not_reported_as_success() {
        assert_eq!(
            run_case(password("wrong-password"), Some(true), false, true)
                .await
                .0
                .err()
                .unwrap()
                .code,
            "ssh.authentication_rejected"
        );
        assert_eq!(
            run_case(PreparedAuthentication::None, Some(true), false, true)
                .await
                .0
                .err()
                .unwrap()
                .code,
            "ssh.authentication_rejected"
        );
        assert!(matches!(
            run_case(PreparedAuthentication::None, Some(true), true, true)
                .await
                .0
                .unwrap(),
            ConnectionTestResult::Connected { .. }
        ));
    }
    #[tokio::test]
    async fn ssh_untrusted_and_changed_hosts_never_receive_credentials() {
        let (result, attempts) =
            run_case(password("isolated-test-password"), None, false, true).await;
        assert!(matches!(
            result.unwrap(),
            ConnectionTestResult::HostVerificationRequired { .. }
        ));
        assert_eq!(attempts, 0);
        let (result, attempts) =
            run_case(password("isolated-test-password"), Some(false), false, true).await;
        assert_eq!(result.err().unwrap().code, "ssh.host_key_changed");
        assert_eq!(attempts, 0);
    }
    #[tokio::test]
    async fn ssh_session_denial_after_authentication_is_a_failure() {
        assert_eq!(
            run_case(password("isolated-test-password"), Some(true), false, false)
                .await
                .0
                .err()
                .unwrap()
                .code,
            "ssh.session_rejected"
        );
    }
    #[tokio::test]
    async fn interactive_shell_forwards_input_and_releases_connection() {
        let host_key = key(21);
        let fingerprint = host_key
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = TestServer {
            public_key: key(22).public_key().clone(),
            allow_none: true,
            allow_session: true,
            attempts: Arc::new(AtomicUsize::new(0)),
        };
        let server_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let config = server::Config {
                keys: vec![host_key],
                auth_rejection_time: Duration::ZERO,
                auth_rejection_time_initial: Some(Duration::ZERO),
                inactivity_timeout: Some(Duration::from_secs(3)),
                ..Default::default()
            };
            if let Ok(session) = server::run_stream(Arc::new(config), stream, server).await {
                let _ = session.await;
            }
        });
        let mut shell = open_ssh_shell(
            PreparedSshAsset {
                host: "127.0.0.1".into(),
                port: address.port(),
                username: "tester".into(),
                host_key_fingerprint: fingerprint,
                authentication: PreparedAuthentication::None,
            },
            None,
            100,
            30,
            CancellationToken::new(),
        )
        .await
        .unwrap();
        shell.write(b"hello".to_vec()).await.unwrap();
        let event = tokio::time::timeout(Duration::from_secs(2), shell.next_event())
            .await
            .unwrap();
        assert!(matches!(event, SshShellEvent::Output(value) if value == b"hello"));
        shell.resize(120, 40).await.unwrap();
        shell.close().await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), server_task)
            .await
            .unwrap()
            .unwrap();
    }
    #[tokio::test]
    async fn remote_command_output_accepts_completed_output_without_exit_status() {
        let host_key = key(31);
        let fingerprint = host_key
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = TestServer {
            public_key: key(32).public_key().clone(),
            allow_none: true,
            allow_session: true,
            attempts: Arc::new(AtomicUsize::new(0)),
        };
        let server_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let config = server::Config {
                keys: vec![host_key],
                auth_rejection_time: Duration::ZERO,
                auth_rejection_time_initial: Some(Duration::ZERO),
                inactivity_timeout: Some(Duration::from_secs(3)),
                ..Default::default()
            };
            if let Ok(session) = server::run_stream(Arc::new(config), stream, server).await {
                let _ = session.await;
            }
        });
        let shell = open_ssh_shell(
            PreparedSshAsset {
                host: "127.0.0.1".into(),
                port: address.port(),
                username: "tester".into(),
                host_key_fingerprint: fingerprint,
                authentication: PreparedAuthentication::None,
            },
            None,
            100,
            30,
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let output = collect_remote_command_output(
            &shell.session_handle(),
            "process-list-test",
            &CancellationToken::new(),
            Duration::from_secs(2),
            4 * 1024,
        )
        .await
        .unwrap();
        assert_eq!(output.exit_status, None);
        let processes = parse_remote_processes(&output.stdout).unwrap();
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].name, "worker");
        shell.close().await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), server_task)
            .await
            .unwrap()
            .unwrap();
    }
    #[tokio::test]
    async fn ssh_cancel_during_banner_wait_releases_socket() {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let token = CancellationToken::new();
        let cancellation = token.clone();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            cancellation.cancel();
            let mut bytes = Vec::new();
            tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut bytes))
                .await
                .unwrap()
                .unwrap();
        });
        assert_eq!(
            test_ssh(
                "127.0.0.1",
                address.port(),
                "tester",
                None,
                PreparedAuthentication::None,
                token
            )
            .await
            .err()
            .unwrap()
            .code,
            "connection.cancelled"
        );
        server.await.unwrap();
        assert!(tokio::net::TcpStream::connect(address).await.is_err());
    }
    #[test]
    fn ssh_encrypted_private_key_requires_correct_passphrase_and_bounds_kdf() {
        use russh::keys::ssh_key::{Cipher, Kdf, LineEnding};
        let encrypted = key(9)
            .encrypt_with(
                Cipher::Aes256Ctr,
                Kdf::Bcrypt {
                    salt: vec![1; 16],
                    rounds: 2,
                },
                7,
                "test-passphrase",
            )
            .unwrap()
            .to_openssh(LineEnding::LF)
            .unwrap();
        assert!(decode_private_key(&encrypted, Some("test-passphrase")).is_ok());
        assert!(decode_private_key(&encrypted, Some("wrong-passphrase")).is_err());
        assert!(decode_private_key(&encrypted, None).is_err());
        // Mutate the serialized KDF round count without actually performing it.
        use base64::Engine;
        let encoded: String = encrypted
            .lines()
            .filter(|line| !line.starts_with("-----"))
            .collect();
        let mut bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        let position = bytes
            .windows(16)
            .position(|value| value == [1; 16])
            .unwrap()
            + 16;
        bytes[position..position + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        let malicious = format!(
            "-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        assert_eq!(
            decode_private_key(&malicious, Some("test-passphrase"))
                .err()
                .unwrap()
                .code,
            "ssh.key_kdf_limit"
        );
    }

    #[test]
    fn ssh_private_key_parser_rejects_public_keys_and_invalid_files() {
        let private = key(9)
            .to_openssh(russh::keys::ssh_key::LineEnding::LF)
            .unwrap();
        assert!(decode_private_key(&private, None).is_ok());
        assert!(decode_private_key(&key(9).public_key().to_openssh().unwrap(), None).is_err());
        assert!(decode_private_key("invalid", None).is_err());
        assert!(decode_private_key(&"x".repeat(256 * 1024 + 1), None).is_err());
    }

    #[test]
    fn remote_paths_and_bash_commands_are_bounded_and_quoted() {
        assert!(validate_remote_path("/home/test/project", true).is_ok());
        assert!(validate_remote_path("relative", true).is_err());
        assert!(validate_remote_path("/home/test\nproject", true).is_err());
        assert!(validate_canonical_remote_directory_path("/home/test/project").is_ok());
        assert!(validate_canonical_remote_directory_path("/").is_ok());
        assert!(validate_canonical_remote_directory_path("/home/../etc").is_err());
        assert!(validate_canonical_remote_directory_path("/home//test").is_err());
        assert!(validate_canonical_remote_directory_path("/home/test/").is_err());
        assert_eq!(remote_parent("/home/test"), Some("/home".into()));
        assert_eq!(remote_parent("/"), None);
        assert_eq!(
            String::from_utf8(bash_change_directory_input("/tmp/a'b").unwrap()).unwrap(),
            "builtin cd -- '/tmp/a'\\''b'\r"
        );
        assert_eq!(numbered_file_name("report.txt", 2), "report (2).txt");
        assert_eq!(numbered_file_name("archive", 1), "archive (1)");
        assert!(validate_local_file_name("report.txt").is_ok());
        assert!(validate_local_file_name("..\\escape.txt").is_err());
        assert!(validate_local_file_name("CON.txt").is_err());
        assert!(matches!(
            extraction_format("backup.tar.gz"),
            Ok(("backup", ArchiveFormat::TarGzip))
        ));
        assert_eq!(
            extraction_format("payload.exe").err().unwrap().code,
            "ssh.archive_format_unsupported"
        );
        let command = archive_extraction_command(ArchiveFormat::Zip, "/tmp/a'b.zip", "/tmp/output");
        assert_eq!(
            command,
            "unzip -q -n -- '/tmp/a'\\''b.zip' -d '/tmp/output'"
        );
    }

    #[test]
    fn remote_text_files_preserve_utf8_bom_and_reject_binary_content() {
        let content = decode_remote_text_file(b"\xef\xbb\xbfhello".to_vec()).unwrap();
        assert_eq!(content.content, "hello");
        assert_eq!(content.encoding, TextFileEncoding::Utf8Bom);
        assert_eq!(content.revision, remote_text_revision(b"\xef\xbb\xbfhello"));
        assert_eq!(
            decode_remote_text_file(b"bad\0data".to_vec())
                .err()
                .unwrap()
                .code,
            "file.binary_not_supported"
        );
        assert!(validate_remote_child_name("new file.txt").is_ok());
        assert!(validate_remote_child_name("../escape").is_err());
    }

    #[tokio::test]
    async fn scp_recursive_receiver_writes_a_bounded_directory_tree() {
        let temporary = tempfile::tempdir().unwrap();
        let target = temporary.path().join("folder");
        let (mut receiver, mut sender) = tokio::io::duplex(256);
        let sender_task = tokio::spawn(async move {
            let mut ack = [1_u8; 1];
            sender.write_all(b"D0755 0 folder\n").await.unwrap();
            sender.read_exact(&mut ack).await.unwrap();
            assert_eq!(ack, [0]);
            sender.write_all(b"C0644 5 first.txt\n").await.unwrap();
            sender.read_exact(&mut ack).await.unwrap();
            assert_eq!(ack, [0]);
            sender.write_all(b"hello\0").await.unwrap();
            sender.read_exact(&mut ack).await.unwrap();
            assert_eq!(ack, [0]);
            sender.write_all(b"D0755 0 nested\n").await.unwrap();
            sender.read_exact(&mut ack).await.unwrap();
            assert_eq!(ack, [0]);
            sender.write_all(b"C0644 5 second.txt\n").await.unwrap();
            sender.read_exact(&mut ack).await.unwrap();
            assert_eq!(ack, [0]);
            sender.write_all(b"world\0").await.unwrap();
            sender.read_exact(&mut ack).await.unwrap();
            assert_eq!(ack, [0]);
            sender.write_all(b"E\n").await.unwrap();
            sender.read_exact(&mut ack).await.unwrap();
            assert_eq!(ack, [0]);
            sender.write_all(b"E\n").await.unwrap();
            sender.read_exact(&mut ack).await.unwrap();
            assert_eq!(ack, [0]);
        });

        let record = read_scp_record(&mut receiver).await.unwrap();
        let mut budget = RemoteTransferBudget {
            entries: 0,
            bytes: 0,
        };
        let output = receive_scp_record(
            &mut receiver,
            temporary.path(),
            record,
            &mut budget,
            &mut TransferRun::new(&CancellationToken::new(), None),
            0,
        )
        .await
        .unwrap();
        sender_task.await.unwrap();

        assert_eq!(output, target);
        assert_eq!(budget.entries, 4);
        assert_eq!(budget.bytes, 10);
        assert_eq!(
            tokio::fs::read(target.join("first.txt")).await.unwrap(),
            b"hello"
        );
        assert_eq!(
            tokio::fs::read(target.join("nested/second.txt"))
                .await
                .unwrap(),
            b"world"
        );
    }

    #[tokio::test]
    async fn scp_receiver_rejects_unsafe_local_names() {
        let (mut receiver, mut sender) = tokio::io::duplex(64);
        sender.write_all(b"C0644 1 ..\\escape.txt\n").await.unwrap();

        assert_eq!(
            read_scp_record(&mut receiver).await.err().unwrap().code,
            "ssh.local_name_invalid"
        );
    }

    #[test]
    fn remote_shell_does_not_require_a_writable_home() {
        let command = remote_shell_command("trusted", None);
        assert!(command.contains("--rcfile /dev/fd/3"));
        assert!(!command.contains(".tools-desktop-"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn remote_bash_reports_real_directories_after_success_failed_cd_and_return() {
        use crate::modules::terminal::{IntegrationParser, ParsedTerminalItem};
        use std::io::Write;
        use std::process::{Command, Stdio};

        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let start = home.join("目录 'a'; $HOME");
        std::fs::create_dir_all(&start).unwrap();
        for hook in ["PROMPT_COMMAND=':;'", "PROMPT_COMMAND=(':')"] {
            std::fs::write(home.join(".bashrc"), hook).unwrap();
            let command = remote_shell_command("trusted", start.to_str());
            let mut child = Command::new("sh")
                .args(["-c", &command])
                .env_clear()
                .env("HOME", &home)
                .env("PATH", "/usr/bin:/bin")
                .env("HISTFILE", "/dev/null")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(b"cd ..\ncd missing-directory\ncd -\nexit 0\n")
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success());
            let mut parser = IntegrationParser::new("trusted".into());
            let paths: Vec<_> = output
                .stdout
                .chunks(3)
                .flat_map(|part| parser.push(part))
                .filter_map(|item| match item {
                    ParsedTerminalItem::Payload(
                        crate::contracts::TerminalStreamPayload::ShellState {
                            cwd: Some(cwd), ..
                        },
                    ) => Some(PathBuf::from(cwd)),
                    _ => None,
                })
                .collect();
            assert_eq!(paths, [&start, &home, &home, &start].map(PathBuf::from));
        }
        std::fs::remove_file(home.join(".bashrc")).unwrap();
        std::fs::remove_dir(start).unwrap();
        std::fs::remove_dir(home).unwrap();
    }

    fn directory_status(id: u32, status: u32) -> Vec<u8> {
        let mut packet = vec![SFTP_STATUS];
        put_u32(&mut packet, id);
        put_u32(&mut packet, status);
        packet
    }

    fn directory_name(id: u32, name: &[u8]) -> Vec<u8> {
        let mut packet = vec![SFTP_NAME];
        put_u32(&mut packet, id);
        put_u32(&mut packet, 1);
        put_string(&mut packet, name).unwrap();
        put_string(&mut packet, b"").unwrap();
        put_u32(&mut packet, 0);
        packet
    }

    fn text_data(id: u32, bytes: &[u8]) -> Vec<u8> {
        let mut packet = vec![SFTP_DATA];
        put_u32(&mut packet, id);
        put_string(&mut packet, bytes).unwrap();
        packet
    }

    #[tokio::test]
    async fn text_window_orders_data_and_probes_eof_even_at_request_id_wrap() {
        let (stream, server) = tokio::io::duplex(256);
        let mut client = SftpClient::new(stream);
        client.next_request_id = u32::MAX;
        let mut peer = SftpClient::new(server);
        let serve = async {
            for (id, offset, len) in [(u32::MAX, 0, 3), (1, 3, 2), (2, 5, 1)] {
                let packet = peer.read_packet().await.unwrap();
                let mut reader = response_reader(&packet, id, SFTP_READ).unwrap();
                assert_eq!(reader.read_string_bytes().unwrap(), b"h");
                assert_eq!(reader.read_u64().unwrap(), offset);
                assert_eq!(reader.read_u32().unwrap(), len);
            }
            peer.send_packet(&directory_status(2, SFTP_STATUS_EOF))
                .await
                .unwrap();
            peer.send_packet(&text_data(1, b"de")).await.unwrap();
            peer.send_packet(&text_data(u32::MAX, b"abc"))
                .await
                .unwrap();
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(client.read_text_window(b"h", 0, Some(5), 3), serve)
        })
        .await
        .unwrap();
        assert_eq!(
            result.unwrap(),
            vec![Some(b"abc".to_vec()), Some(b"de".to_vec()), None]
        );
    }

    #[tokio::test]
    async fn text_reads_recover_short_data_and_growth_without_gaps() {
        let (stream, server) = tokio::io::duplex(512);
        let mut client = SftpClient::new(stream);
        let mut peer = SftpClient::new(server);
        // Short first block invalidates the speculative probe. Retry at byte 2,
        // then include the growth discovered at byte 4 and read to actual EOF.
        for (id, data) in [
            (1, &b"ab"[..]),
            (2, b"e"),
            (3, b"cd"),
            (4, b"e"),
            (5, b"fg"),
        ] {
            peer.send_packet(&text_data(id, data)).await.unwrap();
        }
        peer.send_packet(&directory_status(6, SFTP_STATUS_EOF))
            .await
            .unwrap();
        let data = client
            .read_text_bytes(b"h", Some(4), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(data, b"abcdefg");
        for (id, offset) in [(1, 0), (2, 4), (3, 2), (4, 4), (5, 5), (6, 7)] {
            let packet = peer.read_packet().await.unwrap();
            let mut reader = response_reader(&packet, id, SFTP_READ).unwrap();
            assert_eq!(reader.read_string_bytes().unwrap(), b"h");
            assert_eq!(reader.read_u64().unwrap(), offset);
        }
    }

    #[tokio::test]
    async fn text_window_drains_errors_before_close_and_rejects_duplicate_or_cancelled_replies() {
        let (stream, server) = tokio::io::duplex(256);
        let mut client = SftpClient::new(stream);
        let mut peer = SftpClient::new(server);
        peer.send_packet(&directory_status(1, SFTP_STATUS_EOF))
            .await
            .unwrap();
        peer.send_packet(&text_data(2, b"x")).await.unwrap();
        assert!(client.read_text_window(b"h", 0, Some(1), 1).await.is_err());
        for duplicate in [false, true] {
            let (stream, server) = tokio::io::duplex(256);
            let mut client = SftpClient::new(stream);
            let mut peer = SftpClient::new(server);
            peer.send_packet(&directory_status(1, SFTP_STATUS_PERMISSION_DENIED))
                .await
                .unwrap();
            peer.send_packet(&directory_status(
                if duplicate { 1 } else { 2 },
                SFTP_STATUS_EOF,
            ))
            .await
            .unwrap();
            peer.send_packet(&directory_status(3, SFTP_STATUS_OK))
                .await
                .unwrap();
            assert!(client.read_text_window(b"h", 0, Some(4), 4).await.is_err());
            assert_eq!(client.close_handle(b"h").await.is_err(), duplicate);
        }
        let (stream, server) = tokio::io::duplex(256);
        let mut client = SftpClient::new(stream);
        let mut peer = SftpClient::new(server);
        peer.send_packet(&text_data(1, b"x")).await.unwrap();
        assert!(
            tokio::time::timeout(
                Duration::from_millis(20),
                client.read_text_window(b"h", 0, Some(1), 1)
            )
            .await
            .is_err()
        );
        assert!(client.close_handle(b"h").await.is_err());
    }

    #[tokio::test]
    async fn sftp_readdir_sends_both_requests_before_waiting_and_orders_replies() {
        let (stream, server) = tokio::io::duplex(256);
        let mut client = SftpClient::new(stream);
        client.next_request_id = u32::MAX;
        let mut peer = SftpClient::new(server);
        let serve = async {
            for id in [u32::MAX, 1] {
                let packet = peer.read_packet().await.unwrap();
                let mut reader = response_reader(&packet, id, SFTP_READDIR).unwrap();
                assert_eq!(reader.read_string_bytes().unwrap(), b"dir");
            }
            peer.send_packet(&directory_name(1, b"b")).await.unwrap();
            peer.send_packet(&directory_name(u32::MAX, b"a"))
                .await
                .unwrap();
        };
        let pair = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(client.read_directory_pair(b"dir"), serve)
                .0
                .unwrap()
        })
        .await
        .unwrap();
        let [Some(first), Some(second)] = pair else {
            panic!("missing batch")
        };
        assert_eq!(first[0].name, "a");
        assert_eq!(second[0].name, "b");
    }

    #[tokio::test]
    async fn sftp_readdir_drains_both_frames_before_close_even_on_error() {
        for status in [SFTP_STATUS_EOF, SFTP_STATUS_PERMISSION_DENIED] {
            let (stream, server) = tokio::io::duplex(256);
            let mut client = SftpClient::new(stream);
            let mut peer = SftpClient::new(server);
            peer.send_packet(&directory_status(2, SFTP_STATUS_EOF))
                .await
                .unwrap();
            peer.send_packet(&directory_status(1, status))
                .await
                .unwrap();
            peer.send_packet(&directory_status(3, SFTP_STATUS_OK))
                .await
                .unwrap();
            let result = client.read_directory_pair(b"dir").await;
            if status == SFTP_STATUS_EOF {
                assert!(matches!(result, Ok([None, None])));
            } else {
                assert!(matches!(
                    result,
                    Err(SftpError::Status(SFTP_STATUS_PERMISSION_DENIED))
                ));
            }
            client.close_handle(b"dir").await.unwrap();
        }
    }

    #[tokio::test]
    async fn sftp_readdir_rejects_duplicate_ids_and_data_after_eof() {
        for id in [1, 2, 3] {
            let (stream, server) = tokio::io::duplex(256);
            let mut client = SftpClient::new(stream);
            let mut peer = SftpClient::new(server);
            peer.send_packet(&directory_status(1, SFTP_STATUS_EOF))
                .await
                .unwrap();
            peer.send_packet(&directory_name(id, b"late"))
                .await
                .unwrap();
            assert!(matches!(
                client.read_directory_pair(b"dir").await,
                Err(SftpError::Protocol)
            ));
        }
    }

    #[tokio::test]
    async fn sftp_readdir_cancelled_after_first_reply_rejects_reuse() {
        let (stream, server) = tokio::io::duplex(256);
        let mut client = SftpClient::new(stream);
        let mut peer = SftpClient::new(server);
        peer.send_packet(&directory_name(1, b"a")).await.unwrap();
        tokio::select! {
            biased;
            _ = client.read_directory_pair(b"dir") => panic!("second reply not sent"),
            _ = tokio::task::yield_now() => {}
        }
        peer.send_packet(&directory_status(2, SFTP_STATUS_EOF))
            .await
            .unwrap();
        assert!(matches!(
            client.real_path(".").await,
            Err(SftpError::Protocol)
        ));
    }

    #[tokio::test]
    async fn sftp_cancelled_request_cannot_consume_a_stale_response() {
        let (stream, mut server) = tokio::io::duplex(256);
        let mut client = SftpClient::new(stream);
        tokio::select! {
            _ = client.real_path(".") => panic!("server sent no reply"),
            length = server.read_u32() => assert!(length.unwrap() > 0),
        }
        assert!(matches!(
            client.real_path(".").await,
            Err(SftpError::Protocol)
        ));
    }

    #[tokio::test]
    async fn sftp_reader_rejects_oversized_packets_before_allocation() {
        let (stream, mut server) = tokio::io::duplex(16);
        let server_task = tokio::spawn(async move {
            server
                .write_all(
                    &u32::try_from(MAX_SFTP_PACKET_BYTES + 1)
                        .unwrap()
                        .to_be_bytes(),
                )
                .await
                .unwrap();
        });
        let mut client = SftpClient::new(stream);
        assert!(matches!(client.read_packet().await, Err(SftpError::Limit)));
        server_task.await.unwrap();
    }
}
