use crate::{
    error::{AppErrorDto, AppResult},
    modules::terminal_connections::{
        ConnectionTestResult, PreparedAuthentication, PreparedSshAsset,
    },
};
use parking_lot::Mutex;
use russh::{
    ChannelMsg, client,
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate},
};
use std::{
    net::Shutdown,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_util::sync::CancellationToken;

pub const TEST_TIMEOUT: Duration = Duration::from_secs(15);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);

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

struct HostVerifier {
    expected: Option<String>,
    observed: Arc<Mutex<Option<String>>>,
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

pub enum SshShellEvent {
    Output(Vec<u8>),
    Exited(Option<i32>),
    Closed,
}

pub struct SshShell {
    session: client::Handle<HostVerifier>,
    channel: russh::Channel<client::Msg>,
    socket_guard: Option<SocketGuard>,
    released: Arc<tokio::sync::Notify>,
}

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

impl SshShell {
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

pub async fn open_ssh_shell(
    connection: PreparedSshAsset,
    columns: u16,
    rows: u16,
    cancellation: CancellationToken,
) -> AppResult<SshShell> {
    let PreparedSshAsset {
        host,
        port,
        username,
        host_key_fingerprint: expected_fingerprint,
        authentication,
    } = connection;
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
    let expected = expected_fingerprint.clone();
    let exchange =
        async {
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
            let mut channel = session.channel_open_session().await.map_err(|_| {
                AppErrorDto::new("ssh.session_rejected", "服务器拒绝创建 SSH 终端会话")
            })?;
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
                &cancellation,
                AppErrorDto::new("ssh.pty_rejected", "服务器拒绝分配 SSH PTY"),
            )
            .await?;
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
            Ok((session, channel))
        };
    let result = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(cancelled()),
        value = tokio::time::timeout_at(deadline, exchange) => value.unwrap_or_else(|_| Err(timed_out())),
    };
    match result {
        Ok((session, channel)) => Ok(SshShell {
            session,
            channel,
            socket_guard: Some(guard),
            released,
        }),
        Err(error) => {
            drop(guard);
            tokio::time::timeout(CLEANUP_TIMEOUT, released.notified())
                .await
                .map_err(|_| AppErrorDto::new("ssh.cleanup_failed", "SSH 终端连接未能及时释放"))?;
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
}
