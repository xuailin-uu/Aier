use super::{
    domain::error,
    http_connection::{self, Options},
    http_service::RunContext,
    protocol::CollectionProtocol,
};
use crate::error::AppResult;
use bytes::{Buf, Bytes};
use futures::Future;
use http_body_util::BodyExt;
use quinn::Runtime;
use std::{
    io,
    net::UdpSocket,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Debug)]
struct OwnedRuntime {
    drivers: super::http_drivers::Drivers,
}
impl Runtime for OwnedRuntime {
    fn new_timer(&self, t: Instant) -> Pin<Box<dyn quinn::AsyncTimer>> {
        quinn::TokioRuntime.new_timer(t)
    }
    fn spawn(&self, future: Pin<Box<dyn Future<Output = ()> + Send>>) {
        self.drivers.spawn(future);
    }

    fn wrap_udp_socket(&self, socket: UdpSocket) -> io::Result<Arc<dyn quinn::AsyncUdpSocket>> {
        quinn::TokioRuntime.wrap_udp_socket(socket)
    }
    fn now(&self) -> Instant {
        quinn::TokioRuntime.now()
    }
}
/// Stored before the first QUIC handshake await, so dropping a request future
/// cannot leave a UDP endpoint, handshake or library driver alive.
pub(super) struct QuicOwner {
    endpoint: Option<quinn::Endpoint>,
    runtime: Arc<OwnedRuntime>,
}
impl QuicOwner {
    pub(super) async fn close(mut self) {
        if let Some(endpoint) = self.endpoint.as_ref() {
            endpoint.close(0u32.into(), b"request finished");
            let _ = tokio::time::timeout(Duration::from_millis(250), endpoint.wait_idle()).await;
        }
        self.runtime.drivers.close().await;
        drop(self.endpoint.take());
    }
}
impl Drop for QuicOwner {
    fn drop(&mut self) {
        if let Some(endpoint) = self.endpoint.take() {
            endpoint.close(0u32.into(), b"request closed");
        }
        self.runtime.drivers.abort();
    }
}

pub(super) async fn send(
    mut request: hyper::Request<reqwest::Body>,
    url: &reqwest::Url,
    context: &Arc<RunContext>,
    options: Options,
    decode: bool,
    bodyless: bool,
    redactor: Option<&aho_corasick::AhoCorasick>,
) -> AppResult<reqwest::Response> {
    if url.scheme() != "https" {
        return Err(error("protocol_requires_https", "HTTP/3 需要 HTTPS 地址"));
    }
    http_connection::protocol_headers(&mut request, hyper::Version::HTTP_3)?;
    http_connection::record_headers(context, &request, redactor);
    let (host, addresses) = http_connection::resolve(url, context).await?;
    // Keep one UDP socket per request; prefer a reachable-family IPv4 result,
    // while literal IPv6 and IPv6-only hosts retain IPv6 transport.
    let address = addresses
        .iter()
        .find(|address| address.is_ipv4())
        .or_else(|| addresses.first())
        .copied()
        .ok_or_else(|| error("dns_failed", "目标主机没有地址"))?;
    let tls =
        super::http_tls::configuration(context, options.verify_ssl, CollectionProtocol::Http3)
            .await?;
    let crypto = quinn::crypto::rustls::QuicClientConfig::try_from((*tls).clone())
        .map_err(|_| error("tls_unavailable", "无法初始化 QUIC TLS"))?;
    let mut transport = quinn::TransportConfig::default();
    transport
        .max_concurrent_bidi_streams(0u32.into())
        .max_concurrent_uni_streams(8u32.into())
        .stream_receive_window((256 * 1024u32).into())
        .receive_window((2 * 1024 * 1024u32).into())
        .send_window(1024 * 1024)
        .max_idle_timeout(Some(
            Duration::from_secs(10)
                .try_into()
                .map_err(|_| error("protocol_failed", "QUIC 超时配置无效"))?,
        ));
    let mut config = quinn::ClientConfig::new(Arc::new(crypto));
    config.transport_config(Arc::new(transport));
    let drivers = context.auxiliary.clone();
    let owner = context
        .blocking(move || {
            let socket = UdpSocket::bind(if address.is_ipv4() {
                "0.0.0.0:0"
            } else {
                "[::]:0"
            })
            .map_err(|_| error("connection_failed", "无法创建 QUIC 套接字"))?;
            socket
                .set_nonblocking(true)
                .map_err(|_| error("connection_failed", "无法配置 QUIC 套接字"))?;
            let runtime = Arc::new(OwnedRuntime { drivers });
            let mut endpoint_config = quinn::EndpointConfig::default();
            endpoint_config
                .max_udp_payload_size(1472)
                .map_err(|_| error("protocol_failed", "QUIC 数据报上限无效"))?;
            let mut endpoint = quinn::Endpoint::new(endpoint_config, None, socket, runtime.clone())
                .map_err(|_| error("connection_failed", "无法初始化 QUIC 端点"))?;
            endpoint.set_default_client_config(config);
            Ok(QuicOwner {
                endpoint: Some(endpoint),
                runtime,
            })
        })
        .await?;
    let connecting = owner
        .endpoint
        .as_ref()
        .ok_or_else(|| error("connection_failed", "QUIC 端点已关闭"))?
        .connect(address, &host)
        .map_err(|_| error("connection_failed", "无法启动 QUIC 连接"))?;
    *context.quic.lock() = Some(owner);
    let connection = tokio::time::timeout(
        Duration::from_secs(10).min(context.timeout.saturating_sub(context.started.elapsed())),
        connecting,
    )
    .await
    .map_err(|_| error("request_timeout", "QUIC 握手超时").retryable())?
    .map_err(|_| error("quic_failed", "QUIC/TLS 握手失败，请确认服务器支持 HTTP/3"))?;
    let (mut driver, mut sender) = h3::client::builder()
        .max_field_section_size(32 * 1024)
        .build::<_, _, Bytes>(h3_quinn::Connection::new(connection))
        .await
        .map_err(|_| error("protocol_failed", "无法初始化 HTTP/3 连接"))?;
    *context.connection.lock() = Some(context.setup_jobs.spawn(async move {
        let _ = futures::future::poll_fn(|cx| driver.poll_close(cx)).await;
    }));
    let (parts, mut body) = request.into_parts();
    let stream = sender
        .send_request(hyper::Request::from_parts(parts, ()))
        .await
        .map_err(|_| error("protocol_failed", "HTTP/3 请求头发送失败"))?;
    let (mut send, mut receive) = stream.split();
    let upload: Pin<Box<dyn Future<Output = AppResult<()>> + Send>> = Box::pin(async move {
        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|_| error("file_read_failed", "请求正文读取失败"))?;
            if let Ok(data) = frame.into_data() {
                send.send_data(data)
                    .await
                    .map_err(|_| error("request_failed", "HTTP/3 正文发送失败"))?;
            }
        }
        send.finish()
            .await
            .map_err(|_| error("request_failed", "HTTP/3 请求结束失败"))
    });
    let mut upload = Some(upload);
    let response = tokio::select! {
        response=receive.recv_response()=>response.map_err(|_|error("protocol_failed","HTTP/3 响应头读取失败"))?,
        result=upload.as_mut().ok_or_else(||error("request_failed","正文任务不存在"))?=>{result?;upload=None;receive.recv_response().await.map_err(|_|error("protocol_failed","HTTP/3 响应头读取失败"))?}
    };
    // Drive upload and download together, with transport flow control and no
    // intermediate queue. The sender stays owned until the response is dropped.
    let stream = futures::stream::try_unfold(
        (receive, sender, upload),
        |(mut receive, sender, mut upload)| async move {
            loop {
                let data = if let Some(job) = upload.as_mut() {
                    tokio::select! {
                        result=job=>{result?;upload=None;continue;},
                        data=receive.recv_data()=>data,
                    }
                } else {
                    receive.recv_data().await
                };
                match data.map_err(|_| error("response_read_failed", "HTTP/3 响应正文读取失败"))?
                {
                    Some(mut data) => {
                        let size = data.remaining();
                        if size > super::http_domain::MAX_HTTP_READ_BYTES {
                            return Err(error("response_limit", "HTTP/3 响应分块超过预算"));
                        }
                        let bytes = data.copy_to_bytes(size);
                        return Ok(Some((bytes, (receive, sender, upload))));
                    }
                    None => {
                        if let Some(job) = upload {
                            job.await?;
                        }
                        return Ok(None);
                    }
                }
            }
        },
    );
    let (mut parts, ()) = response.into_parts();
    parts.version = hyper::Version::HTTP_3;
    http_connection::decoded(
        hyper::Response::from_parts(parts, reqwest::Body::wrap_stream(stream)),
        decode,
        bodyless,
    )
}
