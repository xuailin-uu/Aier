//! One execution owns one HTTP/1.1 connection driver. No pool or detached socket.
use super::{domain::error, http_service::RunContext};
use crate::error::AppResult;
use futures::TryStreamExt;
use http_body_util::BodyExt;
use hyper::{
    Request, Uri,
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

trait Transport: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Transport for T {}

async fn connect(
    url: &reqwest::Url,
    context: &Arc<RunContext>,
    verify_ssl: bool,
) -> AppResult<Box<dyn Transport>> {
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
    let connecting = async {
        let mut connected = None;
        for address in addresses {
            if let Ok(stream) = TcpStream::connect(address).await {
                connected = Some(stream);
                break;
            }
        }
        let stream = connected
            .ok_or_else(|| error("connection_failed", "无法连接目标服务器").retryable())?;
        let _ = stream.set_nodelay(true);
        if url.scheme() != "https" {
            return Ok(Box::new(stream) as Box<dyn Transport>);
        }
        let config = context
            .blocking(move || {
                let provider = Arc::new(rustls::crypto::ring::default_provider());
                let verifier: Arc<dyn rustls::client::danger::ServerCertVerifier> = if verify_ssl {
                    Arc::new(
                        rustls_platform_verifier::Verifier::new(provider.clone())
                            .map_err(|_| error("tls_unavailable", "无法初始化系统证书校验"))?,
                    )
                } else {
                    Arc::new(UnverifiedCertificate {
                        provider: provider.clone(),
                    })
                };
                let mut config = rustls::ClientConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()
                    .map_err(|_| error("tls_unavailable", "TLS 协议不可用"))?
                    .dangerous()
                    .with_custom_certificate_verifier(verifier)
                    .with_no_client_auth();
                config.alpn_protocols = vec![b"http/1.1".to_vec()];
                Ok(config)
            })
            .await?;
        let name = rustls::pki_types::ServerName::try_from(host)
            .map_err(|_| error("invalid_url", "TLS 主机名无效"))?;
        let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(name, stream)
            .await
            .map_err(|_| error("tls_failed", "TLS 握手或服务器证书校验失败"))?;
        Ok(Box::new(tls) as Box<dyn Transport>)
    };
    tokio::time::timeout(
        Duration::from_secs(10).min(context.timeout.saturating_sub(context.started.elapsed())),
        connecting,
    )
    .await
    .map_err(|_| error("request_timeout", "连接或 TLS 握手超时").retryable())?
}

pub(super) async fn send(
    request: reqwest::Request,
    context: &Arc<RunContext>,
    decode: bool,
    verify_ssl: bool,
    redactor: Option<&aho_corasick::AhoCorasick>,
) -> AppResult<reqwest::Response> {
    let url = request.url().clone();
    let host = url
        .host_str()
        .ok_or_else(|| error("invalid_url", "请求地址缺少主机"))?;
    let authority = url
        .port()
        .map(|port| format!("{host}:{port}"))
        .unwrap_or_else(|| host.to_owned());
    let target = if request.method() == reqwest::Method::CONNECT {
        format!(
            "{host}:{}",
            url.port_or_known_default()
                .ok_or_else(|| error("invalid_url", "CONNECT 端口无效"))?
        )
    } else {
        match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_owned(),
        }
    };
    let bodyless = matches!(
        *request.method(),
        reqwest::Method::HEAD | reqwest::Method::CONNECT
    );
    let mut request: Request<reqwest::Body> = request
        .try_into()
        .map_err(|_| error("invalid_request", "无法编码请求"))?;
    *request.uri_mut() = target
        .parse::<Uri>()
        .map_err(|_| error("invalid_url", "请求目标无效"))?;
    let wire_host = if request.method() == reqwest::Method::CONNECT {
        target.as_str()
    } else {
        authority.as_str()
    };
    let host_value = wire_host
        .parse()
        .map_err(|_| error("invalid_header", "无法生成 Host"))?;
    request.headers_mut().insert(HOST, host_value);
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
    }
    context
        .network_started
        .store(true, std::sync::atomic::Ordering::Release);
    let io = connect(&url, context, verify_ssl).await?;
    let (mut sender, connection) = hyper::client::conn::http1::Builder::new()
        .max_headers(128)
        .max_buf_size(64 * 1024)
        .handshake(TokioIo::new(io))
        .await
        .map_err(|_| error("connection_failed", "无法初始化 HTTP 连接"))?;
    let driver = context.setup_jobs.spawn(async move {
        let _ = connection.await;
    });
    *context.connection.lock() = Some(driver);
    let response = sender.send_request(request).await.map_err(|cause| {
        if cause.is_parse_too_large() {
            error("response_header_limit", "响应头超过允许的大小")
        } else {
            error("request_failed", "请求发送或响应读取失败").retryable()
        }
    })?;
    drop(sender);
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
        .and_then(|value| value.to_str().ok())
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
    let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::with_capacity(
        reader,
        64 * 1024,
    ));
    Ok(reqwest::Response::from(hyper::Response::from_parts(
        parts, body,
    )))
}

/// Certificate validation can be disabled for this execution only. Handshake
/// signatures still prove possession of the supplied certificate's key.
#[derive(Debug)]
struct UnverifiedCertificate {
    provider: Arc<rustls::crypto::CryptoProvider>,
}
impl rustls::client::danger::ServerCertVerifier for UnverifiedCertificate {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}
