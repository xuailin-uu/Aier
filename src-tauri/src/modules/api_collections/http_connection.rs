//! Each execution owns its TCP/QUIC connection and all driver tasks.
use super::{domain::error, http_service::RunContext, protocol::CollectionProtocol};
use crate::error::AppResult;
use futures::TryStreamExt;
use http_body_util::BodyExt;
use hyper::{
    Request, Uri, Version,
    header::{CONTENT_ENCODING, CONTENT_LENGTH, HOST},
};
use hyper_util::rt::TokioIo;
use std::{
    io,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};

pub(super) trait Transport: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Transport for T {}

#[derive(Clone, Copy)]
pub(super) struct Options {
    pub protocol: CollectionProtocol,
    pub verify_ssl: bool,
    pub manual_http1: bool,
}

pub(super) async fn resolve(
    url: &reqwest::Url,
    context: &Arc<RunContext>,
) -> AppResult<(String, Vec<SocketAddr>)> {
    let host = url
        .host_str()
        .ok_or_else(|| error("invalid_url", "请求地址缺少主机"))?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let port = url
        .port_or_known_default()
        .ok_or_else(|| error("invalid_url", "请求端口无效"))?;
    let addresses = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        let host = host.clone();
        context
            .blocking(move || {
                (host.as_str(), port)
                    .to_socket_addrs()
                    .map(|items| items.take(32).collect::<Vec<_>>())
                    .map_err(|_| error("dns_failed", "无法解析目标主机"))
            })
            .await?
    };
    if addresses.is_empty() {
        return Err(error("dns_failed", "目标主机没有可用地址"));
    }
    Ok((host, addresses))
}
pub(super) async fn connect(
    url: &reqwest::Url,
    context: &Arc<RunContext>,
    mut options: Options,
    is_connect: bool,
) -> AppResult<(Box<dyn Transport>, Version, bool)> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let route = context.route.lock().clone();
    let proxy = route.as_ref().and_then(|route| route.proxy.as_ref());
    let following = route.as_ref().is_some_and(|route| route.following());
    if following {
        options.protocol = CollectionProtocol::Http11;
    }
    let (host, _) = resolve_host(url)?;
    let (_, addresses) = resolve(proxy.unwrap_or(url), context).await?;
    let connecting = async {
        let mut connected = None;
        for address in addresses {
            let result = if following {
                let socket = if address.is_ipv4() {
                    tokio::net::TcpSocket::new_v4()
                } else {
                    tokio::net::TcpSocket::new_v6()
                }
                .map_err(|_| error("connection_failed", "无法创建调试连接"))?;
                socket
                    .bind(SocketAddr::new(address.ip(), 0))
                    .map_err(|_| error("connection_failed", "无法绑定调试连接"))?;
                let peer = socket
                    .local_addr()
                    .map_err(|_| error("connection_failed", "无法识别调试连接"))?;
                if let Some(route) = &route
                    && let Some(registration) = route.register(peer)?
                {
                    context.follow_registrations.lock().push(registration);
                }
                socket.connect(address).await
            } else {
                TcpStream::connect(address).await
            };
            if let Ok(stream) = result {
                connected = Some(stream);
                break;
            }
        }
        let mut stream = connected
            .ok_or_else(|| error("connection_failed", "无法连接服务器或代理").retryable())?;
        let _ = stream.set_nodelay(true);
        let tls = url.scheme() == "https" && !(following && is_connect);
        if proxy.is_some() && tls {
            let authority = format!(
                "{}:{}",
                url.host_str().unwrap_or(""),
                url.port_or_known_default().unwrap_or(443)
            );
            stream
                .write_all(
                    format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes(),
                )
                .await
                .map_err(|_| error("proxy_connect_failed", "无法建立 HTTPS 代理隧道"))?;
            let mut headers = Vec::with_capacity(1024);
            loop {
                if headers.len() >= 16 * 1024 {
                    return Err(error("proxy_header_limit", "代理响应头超过 16 KiB"));
                }
                headers.push(
                    stream
                        .read_u8()
                        .await
                        .map_err(|_| error("proxy_connect_failed", "代理隧道响应中断"))?,
                );
                if headers.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let status = headers.split(|b| *b == b' ').nth(1);
            if status != Some(b"200") {
                return Err(error("proxy_connect_failed", "代理拒绝 HTTPS 隧道"));
            }
        }
        if !tls {
            return Ok((
                Box::new(stream) as Box<dyn Transport>,
                if options.protocol == CollectionProtocol::Http2 {
                    Version::HTTP_2
                } else {
                    Version::HTTP_11
                },
                proxy.is_some() && !is_connect,
            ));
        }
        // The local interception certificate is always verified. The request's
        // SSL choice is applied to this connection's upstream client instead.
        let config = super::http_tls::configuration(
            context,
            options.verify_ssl || following,
            options.protocol,
        )
        .await?;
        let name = rustls::pki_types::ServerName::try_from(host)
            .map_err(|_| error("invalid_url", "TLS 主机名无效"))?;
        let tls = tokio_rustls::TlsConnector::from(config)
            .connect(name, stream)
            .await
            .map_err(|_| error("tls_failed", "TLS 握手或服务器证书校验失败"))?;
        let h2 = tls.get_ref().1.alpn_protocol() == Some(b"h2");
        if options.protocol == CollectionProtocol::Http2 && !h2 {
            return Err(error(
                "protocol_mismatch",
                "服务器未协商 HTTP/2，请检查协议设置",
            ));
        }
        Ok((
            Box::new(tls) as Box<dyn Transport>,
            if h2 {
                Version::HTTP_2
            } else {
                Version::HTTP_11
            },
            false,
        ))
    };
    tokio::time::timeout(
        Duration::from_secs(10).min(context.timeout.saturating_sub(context.started.elapsed())),
        connecting,
    )
    .await
    .map_err(|_| error("request_timeout", "连接或 TLS 握手超时").retryable())?
}

fn resolve_host(url: &reqwest::Url) -> AppResult<(String, u16)> {
    Ok((
        url.host_str()
            .ok_or_else(|| error("invalid_url", "请求地址缺少主机"))?
            .trim_matches(['[', ']'])
            .to_owned(),
        url.port_or_known_default()
            .ok_or_else(|| error("invalid_url", "请求端口无效"))?,
    ))
}

pub(super) fn protocol_headers(
    request: &mut Request<reqwest::Body>,
    version: Version,
) -> AppResult<()> {
    if matches!(version, Version::HTTP_2 | Version::HTTP_3) {
        for name in [
            "connection",
            "keep-alive",
            "proxy-connection",
            "transfer-encoding",
            "upgrade",
        ] {
            request.headers_mut().remove(name);
        }
        if request
            .headers()
            .get_all("te")
            .iter()
            .any(|value| value.as_bytes() != b"trailers")
        {
            return Err(error(
                "protocol_header",
                "HTTP/2 与 HTTP/3 的 TE 仅允许 trailers",
            ));
        }
        request.headers_mut().remove(HOST);
    }
    let pseudo = if version == Version::HTTP_11 { 0 } else { 4 };
    let bytes = request
        .headers()
        .iter()
        .map(|(name, value)| name.as_str().len() + value.as_bytes().len())
        .sum::<usize>();
    let pseudo_bytes = if version == Version::HTTP_11 {
        0
    } else {
        request.uri().to_string().len() + 128
    };
    if request.headers().len() + pseudo > super::http_domain::MAX_HTTP_HEADERS
        || bytes + pseudo_bytes > super::http_domain::MAX_HTTP_HEADER_BYTES
    {
        return Err(error("header_limit", "含协议派生字段的请求头超过预算"));
    }
    *request.version_mut() = version;
    Ok(())
}
pub(super) fn record_headers(
    context: &Arc<RunContext>,
    request: &Request<reqwest::Body>,
    redactor: Option<&aho_corasick::AhoCorasick>,
) {
    if let Some(history) = context.history.lock().as_mut() {
        history.payload.request_headers = request
            .headers()
            .iter()
            .map(|(name, value)| super::history::StoredHistoryHeader {
                name: name.as_str().to_owned(),
                value: String::from_utf8_lossy(
                    &super::http_transport::redact(
                        value.as_bytes(),
                        redactor,
                        super::http_domain::MAX_HTTP_HEADER_BYTES,
                    )
                    .0,
                )
                .into_owned(),
                secret: value.is_sensitive() || super::configuration::sensitive_key(name.as_str()),
            })
            .collect();
        if request.version() != Version::HTTP_11
            && let Some(authority) = request.uri().authority()
        {
            history
                .payload
                .request_headers
                .push(super::history::StoredHistoryHeader {
                    name: ":authority".into(),
                    value: authority.to_string(),
                    secret: false,
                });
        }
    }
}

pub(super) async fn send(
    request: reqwest::Request,
    context: &Arc<RunContext>,
    mut options: Options,
    decode: bool,
    redactor: Option<&aho_corasick::AhoCorasick>,
) -> AppResult<reqwest::Response> {
    if options.manual_http1 {
        if options.protocol == CollectionProtocol::Auto {
            options.protocol = CollectionProtocol::Http11;
        } else if options.protocol != CollectionProtocol::Http11 {
            return Err(error(
                "protocol_header",
                "自定义 Connection 等字段仅支持 HTTP/1.1，请移除该字段或调整协议",
            ));
        }
    }
    let url = request.url().clone();
    let bodyless = matches!(
        *request.method(),
        reqwest::Method::HEAD | reqwest::Method::CONNECT
    );
    let host = url
        .host_str()
        .ok_or_else(|| error("invalid_url", "请求地址缺少主机"))?;
    let authority = url
        .port()
        .map(|port| format!("{host}:{port}"))
        .unwrap_or_else(|| host.to_owned());
    let connect_target = format!(
        "{host}:{}",
        url.port_or_known_default()
            .ok_or_else(|| error("invalid_url", "请求端口无效"))?
    );
    let is_connect = request.method() == reqwest::Method::CONNECT;
    let mut request: Request<reqwest::Body> = request
        .try_into()
        .map_err(|_| error("invalid_request", "无法编码请求"))?;
    if is_connect {
        *request.uri_mut() = connect_target
            .parse()
            .map_err(|_| error("invalid_url", "CONNECT 目标无效"))?;
    }
    request.headers_mut().insert(
        HOST,
        if is_connect {
            &connect_target
        } else {
            &authority
        }
        .parse()
        .map_err(|_| error("invalid_header", "无法生成 Host"))?,
    );
    record_headers(context, &request, redactor);
    context
        .network_started
        .store(true, std::sync::atomic::Ordering::Release);
    if options.protocol == CollectionProtocol::Http3 {
        return super::http3::send(request, &url, context, options, decode, bodyless, redactor)
            .await;
    }
    let (io, version, absolute_proxy) = connect(&url, context, options, is_connect).await?;
    if version == Version::HTTP_11 && !is_connect && !absolute_proxy {
        let target = match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_owned(),
        };
        *request.uri_mut() = target
            .parse::<Uri>()
            .map_err(|_| error("invalid_url", "请求目标无效"))?;
    }
    protocol_headers(&mut request, version)?;
    record_headers(context, &request, redactor);
    let response = if version == Version::HTTP_2 {
        let (mut sender, connection) =
            hyper::client::conn::http2::Builder::new(context.auxiliary.clone())
                .initial_stream_window_size(256 * 1024)
                .initial_connection_window_size(2 * 1024 * 1024)
                .initial_max_send_streams(1)
                .max_concurrent_streams(1)
                .max_concurrent_reset_streams(16)
                .max_pending_accept_reset_streams(16)
                .max_local_error_reset_streams(16)
                .max_send_buf_size(64 * 1024)
                .max_header_list_size(32 * 1024)
                .handshake(TokioIo::new(io))
                .await
                .map_err(|_| error("protocol_failed", "无法初始化 HTTP/2 连接"))?;
        *context.connection.lock() = Some(context.setup_jobs.spawn(async move {
            let _ = connection.await;
        }));
        sender
            .send_request(request)
            .await
            .map_err(|_| error("protocol_failed", "HTTP/2 请求或响应失败，请确认服务端协议"))?
    } else {
        let (mut sender, connection) = hyper::client::conn::http1::Builder::new()
            .max_headers(128)
            .max_buf_size(64 * 1024)
            .handshake(TokioIo::new(io))
            .await
            .map_err(|_| error("connection_failed", "无法初始化 HTTP 连接"))?;
        *context.connection.lock() = Some(context.setup_jobs.spawn(async move {
            let _ = connection.await;
        }));
        sender.send_request(request).await.map_err(|cause| {
            if cause.is_parse_too_large() {
                error("response_header_limit", "响应头超过允许大小")
            } else {
                error("request_failed", "请求发送或响应读取失败").retryable()
            }
        })?
    };
    decoded(
        response.map(|body| {
            reqwest::Body::wrap_stream(
                body.into_data_stream()
                    .map_err(|_| io::Error::other("response_read_failed")),
            )
        }),
        decode,
        bodyless,
    )
}

pub(super) fn decoded(
    response: hyper::Response<reqwest::Body>,
    decode: bool,
    bodyless: bool,
) -> AppResult<reqwest::Response> {
    let (mut parts, body) = response.into_parts();
    if parts.headers.len() > super::http_domain::MAX_HTTP_HEADERS
        || parts
            .headers
            .iter()
            .map(|(key, value)| key.as_str().len() + value.as_bytes().len())
            .sum::<usize>()
            > super::http_domain::MAX_HTTP_HEADER_BYTES
    {
        return Err(error(
            "response_header_limit",
            "响应头超过 128 项或 32 KiB 上限",
        ));
    }
    let encoding = parts
        .headers
        .get(CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let decompress = decode && !bodyless && matches!(encoding.as_str(), "gzip" | "br" | "deflate");
    if decompress {
        parts.headers.remove(CONTENT_ENCODING);
        parts.headers.remove(CONTENT_LENGTH);
    }
    let input = body
        .into_data_stream()
        .map_err(|_| io::Error::other("response_read_failed"));
    let reader = tokio_util::io::StreamReader::new(input);
    let reader: Pin<Box<dyn AsyncRead + Send>> = if decompress {
        match encoding.as_str() {
            "gzip" => Box::pin(async_compression::tokio::bufread::GzipDecoder::new(reader)),
            "br" => Box::pin(async_compression::tokio::bufread::BrotliDecoder::new(
                reader,
            )),
            _ => Box::pin(async_compression::tokio::bufread::ZlibDecoder::new(reader)),
        }
    } else {
        Box::pin(reader)
    };
    Ok(reqwest::Response::from(hyper::Response::from_parts(
        parts,
        reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::with_capacity(
            reader,
            64 * 1024,
        )),
    )))
}
