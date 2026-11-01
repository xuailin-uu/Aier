use super::{
    Inner,
    certificate::Authority,
    connection::{Activity, ClientFactory, ConnectionClient, Exchange},
    domain::*,
    error,
    store::Record,
};
use crate::error::AppResult;
use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use http::{HeaderMap, Method, Request, Response, StatusCode, Version};
use http_body_util::{BodyExt, Full, StreamBody, combinators::UnsyncBoxBody};
use hyper::{
    body::{Body as HttpBody, Frame, Incoming},
    service::service_fn,
    upgrade::OnUpgrade,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    convert::Infallible,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

type BoxError = Box<dyn std::error::Error + Send + Sync>;
type Body = UnsyncBoxBody<Bytes, BoxError>;
pub(super) const MAX_CONNECTIONS: usize = 16;
const ADMISSION_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECTION_LIFETIME: Duration = Duration::from_secs(300);
const HEADER_LIMIT: usize = 32 * 1024;

pub fn listen_address(request: &CaptureListenRequest) -> AppResult<SocketAddr> {
    let ip: IpAddr = request
        .ip
        .parse()
        .map_err(|_| error("invalid_ip", "请输入有效的本机 IP 地址"))?;
    if ip.is_unspecified() || ip.is_multicast() || request.port < 1024 {
        return Err(error(
            "invalid_address",
            "请选择明确的本机 IP 和 1024–65535 的端口",
        ));
    }
    Ok(SocketAddr::new(ip, request.port))
}
pub fn bind(address: SocketAddr) -> std::io::Result<TcpListener> {
    let socket = if address.is_ipv4() {
        tokio::net::TcpSocket::new_v4()?
    } else {
        tokio::net::TcpSocket::new_v6()?
    };
    socket.bind(address)?;
    socket.listen(MAX_CONNECTIONS as u32)
}
fn empty(status: StatusCode, message: &'static str) -> Response<Body> {
    let mut response = Response::new(
        Full::new(Bytes::from_static(message.as_bytes()))
            .map_err(|never: Infallible| match never {})
            .boxed_unsync(),
    );
    *response.status_mut() = status;
    response
}
struct ConnectionSlot {
    activity: Arc<Activity>,
    cancel: CancellationToken,
}
struct PendingAdmission {
    socket: TcpStream,
    deadline: tokio::time::Instant,
}
pub async fn run(
    listener: TcpListener,
    client: ClientFactory,
    ca: Option<Arc<Authority>>,
    upstream: super::system_proxy::Upstream,
    inner: Arc<Inner>,
    cancel: CancellationToken,
) {
    let Ok(address) = listener.local_addr() else {
        return;
    };
    let mut connections = JoinSet::new();
    let mut slots: HashMap<tokio::task::Id, ConnectionSlot> = HashMap::new();
    let mut pending: Option<PendingAdmission> = None;
    let admission_changed = Arc::new(tokio::sync::Notify::new());
    let stopping = CancellationToken::new();
    loop {
        if pending.is_some() {
            if slots.len() >= MAX_CONNECTIONS
                && !slots.values().any(|slot| slot.cancel.is_cancelled())
                && let Some(slot) = slots
                    .values()
                    .filter_map(|slot| slot.activity.idle_since().map(|idle| (idle, slot)))
                    .min_by_key(|(idle, _)| *idle)
                    .map(|(_, slot)| slot)
                && slot.activity.retire_idle()
            {
                // Graceful HTTP shutdown flushes any queued final response bytes.
                // Never abort an in-flight response, handshake, SSE or tunnel here.
                slot.cancel.cancel();
            }
            if slots.len() < MAX_CONNECTIONS
                && let Some(next) = pending.take()
            {
                let activity = Activity::new(admission_changed.clone());
                let cancelled = stopping.child_token();
                let follow = next
                    .socket
                    .peer_addr()
                    .ok()
                    .and_then(|peer| inner.follows.lock().get(&peer).cloned());
                let context = Context {
                    client: ConnectionClient::new(if let Some(info) = &follow {
                        client.clone().verification(info.verify_ssl)
                    } else {
                        client.clone()
                    }),
                    ca: follow
                        .as_ref()
                        .map(|info| {
                            if info.tunnel_only {
                                None
                            } else {
                                info.authority.clone()
                            }
                        })
                        .unwrap_or_else(|| ca.clone()),
                    follow,
                    upstream: upstream.clone(),
                    inner: inner.clone(),
                    address,
                    origin: None,
                    stopping: cancelled.clone(),
                    activity: activity.clone(),
                    application: None,
                };
                let handle = connections.spawn(async move {
                    let _ =
                        tokio::time::timeout(CONNECTION_LIFETIME, connection(next.socket, context))
                            .await;
                });
                slots.insert(
                    handle.id(),
                    ConnectionSlot {
                        activity,
                        cancel: cancelled,
                    },
                );
            }
        }
        let deadline = pending
            .as_ref()
            .map(|next| next.deadline)
            .unwrap_or_else(|| tokio::time::Instant::now() + ADMISSION_TIMEOUT);
        tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            _ = inner.shutdown.cancelled() => break,
            Some(result) = connections.join_next_with_id(), if !connections.is_empty() => {
                let id = match result { Ok((id, ())) => id, Err(error) => error.id() };
                slots.remove(&id);
            },
            _ = admission_changed.notified(), if pending.is_some() => {},
            _ = tokio::time::sleep_until(deadline), if pending.is_some() => { pending.take(); },
            accepted = listener.accept(), if pending.is_none() => {
                let Ok((socket, peer)) = accepted else { break; };
                if !peer.ip().is_loopback() && peer.ip() != address.ip() { continue; }
                if socket.set_nodelay(true).is_err() { continue; }
                // Exactly one bounded admission socket. At capacity, reclaim an
                // idle keep-alive; if all are busy, wait for an exchange to finish.
                pending = Some(PendingAdmission { socket, deadline: tokio::time::Instant::now() + ADMISSION_TIMEOUT });
            },
        }
    }
    drop(pending);
    drop(listener);
    stopping.cancel();
    let grace = tokio::time::sleep(Duration::from_millis(300));
    tokio::pin!(grace);
    while !connections.is_empty() {
        tokio::select! { _ = &mut grace => break, _ = connections.join_next() => {}, }
    }
    connections.abort_all();
    while connections.join_next().await.is_some() {}
    inner.tls_jobs.close();
    inner.tls_jobs.wait().await;
}
#[derive(Clone)]
struct Context {
    upstream: super::system_proxy::Upstream,
    client: Arc<ConnectionClient>,
    ca: Option<Arc<Authority>>,
    inner: Arc<Inner>,
    address: SocketAddr,
    origin: Option<String>,
    stopping: CancellationToken,
    activity: Arc<Activity>,
    application: Option<String>,
    follow: Option<Arc<super::collections::FollowInfo>>,
}
enum Tunnel {
    Tls(OnUpgrade, Arc<rustls::ServerConfig>, String, Exchange),
    Plain(OnUpgrade, TcpStream, Option<Record>, Exchange),
    WebSocket(OnUpgrade, reqwest::Response, Option<Record>, Exchange),
}
async fn connection(socket: TcpStream, context: Context) {
    #[cfg(windows)]
    let context = {
        let mut context = context;
        if let (Ok(peer), Ok(local)) = (socket.peer_addr(), socket.local_addr()) {
            // Attribution is best effort: never wait indefinitely for the
            // shared blocking budget. Started jobs remain owned by the tracker.
            if let Ok(Ok(permit)) = tokio::time::timeout(
                Duration::from_millis(100),
                context.inner.blocking.clone().acquire_owned(),
            )
            .await
            {
                let job = context.inner.tls_jobs.spawn_blocking(move || {
                    let _permit = permit;
                    crate::infrastructure::platform::windows::port_processes::capture_application(
                        peer, local,
                    )
                });
                context.application = tokio::time::timeout(Duration::from_millis(250), job)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten();
            }
        }
        context
    };
    if let Some(tunnel) = serve(socket, context.clone()).await {
        handle_tunnel(tunnel, context).await;
    }
}
async fn handle_tunnel(tunnel: Tunnel, mut context: Context) {
    match tunnel {
        Tunnel::Tls(upgrade, config, origin, exchange) => {
            let Ok(upgrade) = upgrade.await else {
                return;
            };
            let Ok(Ok(stream)) = tokio::time::timeout(
                Duration::from_secs(10),
                tokio_rustls::TlsAcceptor::from(config).accept(TokioIo::new(upgrade)),
            )
            .await
            else {
                return;
            };
            context.origin = Some(origin);
            drop(exchange);
            if let Some(Tunnel::WebSocket(downstream, upstream, record, exchange)) =
                serve(stream, context.clone()).await
            {
                let _exchange = exchange;
                websocket(downstream, upstream, record, &context.inner).await;
            }
        }
        Tunnel::Plain(upgrade, mut upstream, record, exchange) => {
            let _exchange = exchange;
            let mut guard = Completion::new(record.clone(), context.inner.clone());
            let Ok(upgrade) = upgrade.await else {
                return;
            };
            let Ok((_, bytes)) =
                tokio::io::copy_bidirectional(&mut TokioIo::new(upgrade), &mut upstream).await
            else {
                return;
            };
            if let Some(r) = &record {
                r.lock().data.summary.size = bytes.min(u32::MAX as u64) as u32;
            }
            guard.complete = true;
        }
        Tunnel::WebSocket(downstream, upstream, record, exchange) => {
            let _exchange = exchange;
            websocket(downstream, upstream, record, &context.inner).await
        }
    }
}
async fn websocket(
    downstream: OnUpgrade,
    upstream: reqwest::Response,
    record: Option<Record>,
    inner: &Arc<Inner>,
) {
    let mut guard = Completion::new(record.clone(), inner.clone());
    let (Ok(downstream), Ok(mut upstream)) = tokio::join!(downstream, upstream.upgrade()) else {
        return;
    };
    let Ok((_, bytes)) =
        tokio::io::copy_bidirectional(&mut TokioIo::new(downstream), &mut upstream).await
    else {
        return;
    };
    if let Some(r) = &record {
        r.lock().data.summary.size = bytes.min(u32::MAX as u64) as u32;
    }
    guard.complete = true;
}
async fn serve<I: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    io: I,
    context: Context,
) -> Option<Tunnel> {
    let stopping = context.stopping.clone();
    let (tx, mut rx) = oneshot::channel();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let service = service_fn(move |request| {
        let context = context.clone();
        let tx = tx.clone();
        async move {
            let Some(exchange) = context.activity.enter() else {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionAborted,
                    "Idle connection retired",
                ));
            };
            let response = handle(request, context, tx).await;
            Ok::<_, std::io::Error>(response.map(|body| {
                body.map_frame(move |frame| {
                    let _exchange = &exchange;
                    frame
                })
                .boxed_unsync()
            }))
        }
    });
    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(15))
        .max_buf_size(HEADER_LIMIT)
        .max_headers(128);
    let connection = builder
        .serve_connection(TokioIo::new(io), service)
        .with_upgrades();
    tokio::pin!(connection);
    tokio::select! {
        _ = &mut connection => {},
        _ = stopping.cancelled() => {
            connection.as_mut().graceful_shutdown();
            let _ = connection.await;
        },
    }
    rx.try_recv().ok()
}
async fn handle(
    mut request: Request<Incoming>,
    context: Context,
    tunnel: Arc<Mutex<Option<oneshot::Sender<Tunnel>>>>,
) -> Response<Body> {
    if request.method() == Method::CONNECT {
        if context.origin.is_some() {
            return empty(StatusCode::BAD_REQUEST, "Nested CONNECT is not supported");
        }
        let Some(authority) = request.uri().authority() else {
            return empty(StatusCode::BAD_REQUEST, "Invalid CONNECT target");
        };
        let host = authority.host().trim_matches(['[', ']']).to_owned();
        let port = authority.port_u16().unwrap_or(443);
        if host.len() > 253 || port == context.address.port() || port == 0 {
            return empty(StatusCode::BAD_REQUEST, "Invalid CONNECT target");
        }
        let origin = format!("https://{authority}");
        let Some(exchange) = context.activity.enter() else {
            return empty(StatusCode::SERVICE_UNAVAILABLE, "Connection retired");
        };
        if let Some(ca) = &context.ca {
            let ca = ca.clone();
            let blocking = context.inner.blocking.clone();
            let Ok(permit) = blocking.acquire_owned().await else {
                return empty(StatusCode::SERVICE_UNAVAILABLE, "Shutting down");
            };
            let config = context
                .inner
                .tls_jobs
                .spawn_blocking(move || {
                    let _permit = permit;
                    ca.server_config(&host)
                })
                .await;
            let Ok(Ok(config)) = config else {
                return empty(StatusCode::BAD_GATEWAY, "Certificate generation failed");
            };
            if let Some(tx) = tunnel.lock().take() {
                let _ = tx.send(Tunnel::Tls(
                    hyper::upgrade::on(&mut request),
                    config,
                    origin,
                    exchange,
                ));
            }
        } else {
            let upstream = tokio::time::timeout(
                Duration::from_secs(10),
                context.upstream.tunnel(host.as_str(), port),
            )
            .await;
            let Ok(Ok(upstream)) = upstream else {
                return empty(StatusCode::BAD_GATEWAY, "CONNECT failed");
            };
            let record = begin(&context, &request, origin);
            if let Some(r) = &record {
                let mut r = r.lock();
                r.data.summary.status = Some(200);
                r.data.summary.state = "tunnel".into();
                r.data.error =
                    Some("HTTPS 隧道未解密；安装调试证书并重新启动捕获后可查看内容".into());
                r.data.summary.server_address = upstream
                    .peer_addr()
                    .map(|a| a.to_string())
                    .unwrap_or_default();
            }
            if let Some(tx) = tunnel.lock().take() {
                let _ = tx.send(Tunnel::Plain(
                    hyper::upgrade::on(&mut request),
                    upstream,
                    record,
                    exchange,
                ));
            }
        }
        return empty(StatusCode::OK, "");
    }
    let url_text = if let Some(origin) = &context.origin {
        format!(
            "{}{}",
            origin,
            request
                .uri()
                .path_and_query()
                .map(|p| p.as_str())
                .unwrap_or("/")
        )
    } else {
        request.uri().to_string()
    };
    let Ok(url) = reqwest::Url::parse(&url_text) else {
        return empty(StatusCode::BAD_REQUEST, "An absolute proxy URL is required");
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str().is_none()
        || url_text.len() > 8192
        || url.port_or_known_default() == Some(context.address.port())
    {
        return empty(StatusCode::BAD_REQUEST, "Invalid proxy target");
    }
    let websocket = request
        .headers()
        .get("upgrade")
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"));
    let record = begin(&context, &request, url_text);
    let mut headers = request.headers().clone();
    strip_hop_headers(&mut headers, websocket);
    let upgrade = websocket.then(|| hyper::upgrade::on(&mut request));
    let method = request.method().clone();
    let no_body = request.body().is_end_stream();
    let inner = context.inner.clone();
    let request_record = record.clone();
    let request_guard = RequestPreview(record.clone());
    let expected_request_length = headers
        .get(http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let mut request_received = 0u64;
    let body = request
        .into_body()
        .into_data_stream()
        .inspect_ok(move |bytes| {
            let _guard = &request_guard;
            if let Some(r) = &request_record {
                request_received = request_received.saturating_add(bytes.len() as u64);
                {
                    let mut record = r.lock();
                    record.append(false, bytes);
                    // With a fixed Content-Length, Hyper may stop polling after
                    // the final byte instead of requesting a separate EOF.
                    if expected_request_length == Some(request_received) {
                        record.request_complete = true;
                    }
                }
                changed(&inner);
            }
        });
    let finished_request = record.clone();
    let body = body.chain(futures::stream::poll_fn(move |_| {
        if let Some(record) = &finished_request {
            record.lock().request_complete = true;
        }
        std::task::Poll::Ready(None)
    }));
    let mut completion = Completion::new(record.clone(), context.inner.clone());
    let Ok(client) = context
        .client
        .for_target(&url, websocket, &context.inner)
        .await
    else {
        return empty(StatusCode::SERVICE_UNAVAILABLE, "Proxy client unavailable");
    };
    let mut upstream_request = client
        .request(method, url)
        .headers(headers)
        .body(if no_body {
            reqwest::Body::from(Bytes::new())
        } else {
            reqwest::Body::wrap_stream(body)
        });
    if websocket {
        upstream_request = upstream_request.version(Version::HTTP_11);
    }
    let response = upstream_request.send().await;
    let Ok(upstream) = response else {
        if let Some(r) = &record {
            r.lock().data.error = Some("上游连接失败、超时或 TLS 验证失败".into());
        }
        return empty(StatusCode::BAD_GATEWAY, "Upstream connection failed");
    };
    completion.expected = upstream.content_length();
    completion.complete = completion.expected == Some(0);
    let status = upstream.status();
    let version = upstream.version();
    let mut headers = upstream.headers().clone();
    if headers.len() > 128
        || headers
            .iter()
            .map(|(k, v)| k.as_str().len() + v.as_bytes().len())
            .sum::<usize>()
            > HEADER_LIMIT
    {
        return empty(
            StatusCode::BAD_GATEWAY,
            "Upstream headers exceed capture limit",
        );
    }
    if let Some(r) = &record {
        let mut r = r.lock();
        r.data.response_headers = header_pairs(&headers);
        r.data.summary.status = Some(status.as_u16());
        r.data.summary.protocol = format_version(version).into();
        r.data.summary.server_address = upstream
            .remote_addr()
            .map(|a| a.to_string())
            .unwrap_or_default();
        r.data.summary.content_type = headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        if websocket {
            r.data.summary.protocol = "WebSocket".into();
        }
    }
    strip_hop_headers(
        &mut headers,
        websocket && status == StatusCode::SWITCHING_PROTOCOLS,
    );
    changed(&context.inner);
    if let Some(upgrade) = upgrade.filter(|_| status == StatusCode::SWITCHING_PROTOCOLS) {
        completion.complete = true;
        let mut response = empty(StatusCode::SWITCHING_PROTOCOLS, "");
        *response.headers_mut() = headers;
        if let Some(tx) = tunnel.lock().take()
            && let Some(exchange) = context.activity.enter()
        {
            let _ = tx.send(Tunnel::WebSocket(upgrade, upstream, record, exchange));
        }
        return response;
    }
    let stream = futures::stream::unfold(
        (upstream.bytes_stream(), completion),
        |(mut stream, mut guard)| async move {
            match stream.next().await {
                Some(Ok(bytes)) => {
                    guard.received = guard.received.saturating_add(bytes.len() as u64);
                    if guard.expected == Some(guard.received) {
                        guard.complete = true;
                    }
                    if let Some(r) = &guard.record {
                        r.lock().append(true, &bytes);
                        changed(&guard.inner);
                    }
                    Some((Ok::<_, BoxError>(Frame::data(bytes)), (stream, guard)))
                }
                Some(Err(error)) => {
                    guard.failed = true;
                    guard.complete = false;
                    if let Some(r) = &guard.record {
                        r.lock().data.error = Some("响应传输中断或超时".into());
                    }
                    Some((Err(Box::new(error) as BoxError), (stream, guard)))
                }
                None => {
                    guard.complete = !guard.failed;
                    drop(guard);
                    None
                }
            }
        },
    );
    let mut response = Response::new(StreamBody::new(Box::pin(stream)).boxed_unsync());
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}
fn format_version(version: Version) -> &'static str {
    match version {
        Version::HTTP_2 => "HTTP/2",
        Version::HTTP_10 => "HTTP/1.0",
        Version::HTTP_3 => "HTTP/3",
        _ => "HTTP/1.1",
    }
}
pub fn strip_hop_headers(headers: &mut HeaderMap, upgrade: bool) {
    let named: Vec<_> = headers
        .get_all("connection")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|v| v.trim().to_owned())
        .collect();
    for name in named {
        if !(upgrade && name.eq_ignore_ascii_case("upgrade")) {
            headers.remove(name);
        }
    }
    for name in [
        "proxy-authorization",
        "proxy-authenticate",
        "proxy-connection",
        "keep-alive",
        "transfer-encoding",
        "te",
        "trailer",
    ] {
        headers.remove(name);
    }
    if !upgrade {
        headers.remove("connection");
        headers.remove("upgrade");
    }
}
fn header_pairs(headers: &HeaderMap) -> Vec<CaptureHeader> {
    headers
        .iter()
        .map(|(k, v)| CaptureHeader {
            name: k.as_str().into(),
            value: String::from_utf8_lossy(v.as_bytes()).into_owned(),
        })
        .collect()
}
fn begin(context: &Context, request: &Request<Incoming>, url: String) -> Option<Record> {
    let mut store = context.inner.store.lock();
    if store.status.paused {
        return None;
    }
    let record = store.insert(CaptureRecord {
        summary: CaptureSummary {
            collection_source: context.follow.as_ref().map(|info| info.source.clone()),
            id: 0,
            method: request.method().to_string(),
            url,
            protocol: format_version(request.version()).into(),
            status: None,
            state: "pending".into(),
            server_address: String::new(),
            application: context.application.clone(),
            duration_ms: 0,
            size: 0,
            content_type: String::new(),
            started_at: chrono::Utc::now().to_rfc3339(),
            favorite: false,
            highlight: CaptureHighlight::None,
        },
        request_protocol: format_version(request.version()).into(),
        request_headers: header_pairs(request.headers()),
        response_headers: vec![],
        request_body: String::new(),
        response_body: String::new(),
        request_truncated: false,
        response_truncated: false,
        request_binary: false,
        response_binary: false,
        error: None,
    });
    {
        let mut stored = record.lock();
        stored.request_complete = request.body().is_end_stream();
        stored.redactor = context
            .follow
            .as_ref()
            .and_then(|info| info.redactor.clone());
    }
    context.inner.changed.notify_one();
    Some(record)
}
fn changed(inner: &Inner) {
    inner.store.lock().changed();
    inner.changed.notify_one();
}
struct RequestPreview(Option<Record>);
impl Drop for RequestPreview {
    fn drop(&mut self) {
        if let Some(record) = &self.0 {
            let mut record = record.lock();
            record.request_stream_closed = true;
            record.seal();
        }
    }
}
struct Completion {
    record: Option<Record>,
    inner: Arc<Inner>,
    complete: bool,
    failed: bool,
    expected: Option<u64>,
    received: u64,
}
impl Completion {
    fn new(record: Option<Record>, inner: Arc<Inner>) -> Self {
        Self {
            record,
            inner,
            complete: false,
            failed: false,
            expected: None,
            received: 0,
        }
    }
}
impl Drop for Completion {
    fn drop(&mut self) {
        if let Some(record) = &self.record {
            {
                let mut r = record.lock();
                r.data.summary.state = if self.complete { "completed" } else { "failed" }.into();
                r.data.summary.duration_ms =
                    r.started.elapsed().as_millis().min(u32::MAX as u128) as u32;
                r.response_stream_closed = true;
                if !self.complete && r.data.error.is_none() {
                    r.data.error = Some("连接已取消或中断".into());
                }
                r.seal();
            }
            changed(&self.inner);
        }
    }
}
