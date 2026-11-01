//! Bounded loopback fixture, shared by Rust tests and the development-only
//! Windows fixture binary. It never changes a system certificate store.
#![allow(dead_code)]
use bytes::{Buf, Bytes};
use http_body_util::{BodyExt, Full};
use hyper::{Request, Response, body::Incoming, service::service_fn};
use hyper_util::rt::{TokioExecutor, TokioIo};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{convert::Infallible, sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::mpsc,
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

type AnyError = Box<dyn std::error::Error + Send + Sync>;
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Wire {
    pub protocol: String,
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub size: usize,
    pub sha256: String,
    pub preview: String,
}
fn head(
    protocol: &str,
    method: &hyper::Method,
    uri: &hyper::Uri,
    headers: &hyper::HeaderMap,
) -> Wire {
    Wire {
        protocol: protocol.into(),
        method: method.to_string(),
        target: uri.to_string(),
        headers: headers
            .iter()
            .take(128)
            .map(|(key, value)| {
                (
                    key.to_string(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect(),
        size: 0,
        sha256: String::new(),
        preview: String::new(),
    }
}
fn response(wire: &Wire) -> Vec<u8> {
    serde_json::to_vec(wire).unwrap_or_default()
}
async fn http(
    request: Request<Incoming>,
    tx: mpsc::Sender<Wire>,
    stop: CancellationToken,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let (parts, mut body) = request.into_parts();
    let mut wire = head(
        &format!("{:?}", parts.version),
        &parts.method,
        &parts.uri,
        &parts.headers,
    );
    if parts.uri.path() == "/backpressure" {
        let _ = tx.try_send(wire.clone());
        stop.cancelled().await;
        return Ok(Response::new(Full::new(Bytes::new())));
    }
    let mut hash = Sha256::new();
    let mut preview = Vec::new();
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else {
            return Ok(Response::builder()
                .status(400)
                .body(Full::new(Bytes::new()))
                .unwrap());
        };
        if let Ok(bytes) = frame.into_data() {
            wire.size += bytes.len();
            if wire.size > 64 * 1024 * 1024 {
                return Ok(Response::builder()
                    .status(413)
                    .body(Full::new(Bytes::new()))
                    .unwrap());
            }
            hash.update(&bytes);
            let count = bytes
                .len()
                .min((128 * 1024usize).saturating_sub(preview.len()));
            preview.extend_from_slice(&bytes[..count]);
        }
    }
    wire.sha256 = format!("{:x}", hash.finalize());
    wire.preview = String::from_utf8_lossy(&preview).into_owned();
    let _ = tx.try_send(wire.clone());
    if parts.uri.path() == "/stall" {
        stop.cancelled().await;
    }
    let bytes = if parts.method == hyper::Method::HEAD || parts.method == hyper::Method::CONNECT {
        Vec::new()
    } else {
        response(&wire)
    };
    Ok(Response::builder()
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(bytes)))
        .unwrap())
}

pub struct ProtocolFixture {
    pub http_port: u16,
    pub http2_port: u16,
    pub https_port: u16,
    pub http3_port: u16,
    pub root: rustls::pki_types::CertificateDer<'static>,
    pub server_pem: String,
    pub key_pem: String,
    pub received: mpsc::Receiver<Wire>,
    stop: CancellationToken,
    task: JoinHandle<()>,
    quic: quinn::Endpoint,
}
impl ProtocolFixture {
    pub async fn new() -> Result<Self, AnyError> {
        let mut ca = rcgen::CertificateParams::new(Vec::<String>::new())?;
        ca.distinguished_name
            .push(rcgen::DnType::CommonName, "Toolbox protocol fixture root");
        ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca.key_usages = vec![
            rcgen::KeyUsagePurpose::KeyCertSign,
            rcgen::KeyUsagePurpose::CrlSign,
        ];
        let issuer = rcgen::CertifiedIssuer::self_signed(ca, rcgen::KeyPair::generate()?)?;
        let root = issuer.as_ref().der().clone();
        let key = rcgen::KeyPair::generate()?;
        let mut leaf = rcgen::CertificateParams::new(vec!["localhost".into()])?;
        leaf.distinguished_name
            .push(rcgen::DnType::CommonName, "localhost");
        leaf.key_usages = vec![rcgen::KeyUsagePurpose::DigitalSignature];
        leaf.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        let cert = leaf.signed_by(&key, &issuer)?;
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let server = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone(), root.clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            )?;
        let mut tls = server.clone();
        tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let mut h3 = server;
        h3.alpn_protocols = vec![b"h3".to_vec()];
        h3.max_early_data_size = 0;
        let quic_config = quinn::crypto::rustls::QuicServerConfig::try_from(h3)?;
        let mut quic_config = quinn::ServerConfig::with_crypto(Arc::new(quic_config));
        let mut transport = quinn::TransportConfig::default();
        transport
            .max_concurrent_bidi_streams(2u32.into())
            .max_concurrent_uni_streams(8u32.into())
            .stream_receive_window((256 * 1024u32).into())
            .receive_window((2 * 1024 * 1024u32).into())
            .send_window(1024 * 1024)
            .max_idle_timeout(Some(Duration::from_secs(15).try_into()?));
        quic_config.transport_config(Arc::new(transport));
        let quic = quinn::Endpoint::server(quic_config, "127.0.0.1:0".parse()?)?;
        let plain = TcpListener::bind("127.0.0.1:0").await?;
        let prior = TcpListener::bind("127.0.0.1:0").await?;
        let secure = TcpListener::bind("127.0.0.1:0").await?;
        let http_port = plain.local_addr()?.port();
        let http2_port = prior.local_addr()?.port();
        let https_port = secure.local_addr()?.port();
        let http3_port = quic.local_addr()?.port();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
        let endpoint = quic.clone();
        let stop = CancellationToken::new();
        let stopping = stop.clone();
        let (tx, received) = mpsc::channel(64);
        let task = tokio::spawn(async move {
            let mut clients = JoinSet::new();
            loop {
                tokio::select! {biased;
                    _=stopping.cancelled()=>break,
                    Some(_)=clients.join_next(),if !clients.is_empty()=>{},
                    accepted=plain.accept(),if clients.len()<8=>{let Ok((socket,_))=accepted else{break};let tx=tx.clone();let stop=stopping.clone();clients.spawn(async move{let service=service_fn(move|request|http(request,tx.clone(),stop.clone()));let _=hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(socket),service).await;});},
                    accepted=prior.accept(),if clients.len()<8=>{let Ok((socket,_))=accepted else{break};let tx=tx.clone();let stop=stopping.clone();clients.spawn(async move{let service=service_fn(move|request|http(request,tx.clone(),stop.clone()));let _=hyper::server::conn::http2::Builder::new(TokioExecutor::new()).max_concurrent_streams(1).max_header_list_size(32*1024).serve_connection(TokioIo::new(socket),service).await;});},
                    accepted=secure.accept(),if clients.len()<8=>{let Ok((socket,_))=accepted else{break};let tx=tx.clone();let stop=stopping.clone();let acceptor=acceptor.clone();clients.spawn(async move{let Ok(tls)=acceptor.accept(socket).await else{return};let h2=tls.get_ref().1.alpn_protocol()==Some(b"h2");let service=service_fn(move|request|http(request,tx.clone(),stop.clone()));if h2{let _=hyper::server::conn::http2::Builder::new(TokioExecutor::new()).max_concurrent_streams(1).max_header_list_size(32*1024).serve_connection(TokioIo::new(tls),service).await;}else{let _=hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(tls),service).await;}});},
                    incoming=endpoint.accept(),if clients.len()<8=>{let Some(incoming)=incoming else{break};let tx=tx.clone();let stop=stopping.clone();clients.spawn(async move{
                        let Ok(connection)=incoming.await else{return};let Ok(mut connection)=h3::server::builder().max_field_section_size(32*1024).build::<_,Bytes>(h3_quinn::Connection::new(connection)).await else{return};
                        let mut streams=JoinSet::new();loop{tokio::select!{biased;
                            _=stop.cancelled()=>break,
                            Some(_)=streams.join_next(),if !streams.is_empty()=>{},
                            resolved=connection.accept(),if streams.len()<2=>{let Ok(Some(resolver))=resolved else{break};let tx=tx.clone();let stop=stop.clone();streams.spawn(async move{
                                let Ok((request,mut stream))=resolver.resolve_request().await else{return};let mut wire=head("HTTP/3.0",request.method(),request.uri(),request.headers());if request.uri().path()=="/backpressure"{let _=tx.try_send(wire);stop.cancelled().await;return;}let mut hash=Sha256::new();let mut preview=Vec::new();
                                while let Ok(Some(mut data))=stream.recv_data().await{wire.size+=data.remaining();if wire.size>64*1024*1024{return;}let bytes=data.copy_to_bytes(data.remaining());hash.update(&bytes);let count=bytes.len().min((128*1024usize).saturating_sub(preview.len()));preview.extend_from_slice(&bytes[..count]);}
                                wire.sha256=format!("{:x}",hash.finalize());wire.preview=String::from_utf8_lossy(&preview).into_owned();let _=tx.try_send(wire.clone());if request.uri().path()=="/stall"{stop.cancelled().await;}
                                let bytes=if request.method()==hyper::Method::HEAD||request.method()==hyper::Method::CONNECT{Vec::new()}else{response(&wire)};
                                let Ok(response)=Response::builder().header("content-type","application/json").body(())else{return};if stream.send_response(response).await.is_err(){return;}if !bytes.is_empty(){let _=stream.send_data(Bytes::from(bytes)).await;}let _=stream.finish().await;
                            });}
                        }}streams.abort_all();while streams.join_next().await.is_some(){}
                    });}
                }
            }
            clients.abort_all();
            while clients.join_next().await.is_some() {}
        });
        Ok(Self {
            http_port,
            http2_port,
            https_port,
            http3_port,
            root,
            server_pem: cert.pem(),
            key_pem: key.serialize_pem(),
            received,
            stop,
            task,
            quic,
        })
    }
    pub async fn next(&mut self) -> Wire {
        tokio::time::timeout(Duration::from_secs(5), self.received.recv())
            .await
            .unwrap()
            .unwrap()
    }
    pub async fn close(self) {
        self.stop.cancel();
        self.quic.close(0u32.into(), b"fixture done");
        let _ = self.task.await;
        let _ = tokio::time::timeout(Duration::from_secs(2), self.quic.wait_idle()).await;
    }
}
