//! Local-only repeatable browser-style load. No system proxy or trust-store writes.
use super::*;
use http_body_util::Full;
use hyper::{body::Incoming, service::service_fn};
use hyper_util::rt::TokioIo;
use std::{convert::Infallible, net::SocketAddr, sync::atomic::AtomicUsize, time::Instant};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinSet,
};

struct Origin {
    address: SocketAddr,
    accepted: Arc<AtomicUsize>,
    cancel: CancellationToken,
    task: JoinHandle<()>,
}
impl Origin {
    async fn start(delay: Duration) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let count = accepted.clone();
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let task = tokio::spawn(async move {
            let mut jobs = JoinSet::new();
            loop {
                tokio::select! {
                    _ = stop.cancelled() => break,
                    Some(_) = jobs.join_next(), if !jobs.is_empty() => {},
                    next = listener.accept() => {
                        let (socket, _) = next.unwrap();
                        count.fetch_add(1, Ordering::Relaxed);
                        socket.set_nodelay(true).unwrap();
                        jobs.spawn(async move {
                            let service = service_fn(move |_: http::Request<Incoming>| async move {
                                tokio::time::sleep(delay).await;
                                Ok::<_, Infallible>(http::Response::new(Full::new(bytes::Bytes::from_static(b"ok"))))
                            });
                            let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(socket), service).await;
                        });
                    }
                }
            }
            jobs.abort_all();
            while jobs.join_next().await.is_some() {}
        });
        Self {
            address,
            accepted,
            cancel,
            task,
        }
    }
    async fn close(self) {
        self.cancel.cancel();
        self.task.await.unwrap();
        TcpListener::bind(self.address).await.unwrap();
    }
}
async fn request(socket: &mut TcpStream, origin: SocketAddr) {
    socket
        .write_all(
            format!("GET http://{origin}/fixture HTTP/1.1\r\nHost: {origin}\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") {
        headers.push(socket.read_u8().await.unwrap());
        assert!(headers.len() < 8192);
    }
    assert!(headers.starts_with(b"HTTP/1.1 200"));
    let mut body = [0; 2];
    socket.read_exact(&mut body).await.unwrap();
    assert_eq!(&body, b"ok");
}
fn production_client() -> connection::ClientFactory {
    connection::ClientFactory::default()
}

#[tokio::test]
#[ignore = "repeatable local latency profile; run explicitly before/after changes"]
async fn capture_latency_profile() {
    let mut measurements = Vec::new();
    for round in 0..3 {
        let origin = Origin::start(Duration::from_millis(100)).await;
        let (address, _, cancel, worker) = super::tests::capture(None, production_client()).await;
        let mut direct = TcpStream::connect(origin.address).await.unwrap();
        let start = Instant::now();
        request(&mut direct, origin.address).await;
        let direct_ms = start.elapsed().as_secs_f64() * 1000.0;
        drop(direct);
        let before = origin.accepted.load(Ordering::Relaxed);
        let mut socket = TcpStream::connect(address).await.unwrap();
        let start = Instant::now();
        for _ in 0..4 {
            request(&mut socket, origin.address).await;
        }
        let serial_ms = start.elapsed().as_secs_f64() * 1000.0;
        let serial_upstream_connections = origin.accepted.load(Ordering::Relaxed) - before;
        drop(socket);
        // Wait for that connection to leave before filling all 16 browser slots.
        cancel.cancel();
        worker.await.unwrap();
        let (address, _, cancel, worker) = super::tests::capture(None, production_client()).await;
        let mut parked = Vec::new();
        for _ in 0..16 {
            let mut socket = TcpStream::connect(address).await.unwrap();
            request(&mut socket, origin.address).await;
            parked.push(socket);
        }
        let mut next = TcpStream::connect(address).await.unwrap();
        let start = Instant::now();
        let completed = tokio::time::timeout(
            Duration::from_millis(1500),
            request(&mut next, origin.address),
        )
        .await
        .is_ok();
        let after_idle_ms = start.elapsed().as_secs_f64() * 1000.0;
        cancel.cancel();
        worker.await.unwrap();
        drop(parked);
        drop(next);
        TcpListener::bind(address).await.unwrap();
        origin.close().await;
        measurements.push(serde_json::json!({"round":round+1,"direct_ms":direct_ms,"serial_4_ms":serial_ms,"serial_upstream_connections":serial_upstream_connections,"after_16_idle_completed":completed,"after_16_idle_ms":after_idle_ms}));
    }
    println!(
        "CAPTURE_LATENCY_PROFILE={}",
        serde_json::json!({"os":std::env::consts::OS,"arch":std::env::consts::ARCH,"profile":"debug","origin_delay_ms":100,"rounds":measurements})
    );
}

#[tokio::test]
async fn idle_browser_connections_do_not_block_a_new_request() {
    let origin = Origin::start(Duration::ZERO).await;
    let (address, _, cancel, worker) = super::tests::capture(None, production_client()).await;
    let mut parked = Vec::new();
    for _ in 0..super::proxy::MAX_CONNECTIONS {
        let mut socket = TcpStream::connect(address).await.unwrap();
        request(&mut socket, origin.address).await;
        parked.push(socket);
    }
    let mut next = TcpStream::connect(address).await.unwrap();
    let result =
        tokio::time::timeout(Duration::from_secs(1), request(&mut next, origin.address)).await;
    if result.is_ok() {
        // One waiting request should retire only the oldest idle connection.
        for socket in parked.iter_mut().skip(1) {
            request(socket, origin.address).await;
        }
    }
    cancel.cancel();
    worker.await.unwrap();
    drop(parked);
    drop(next);
    origin.close().await;
    assert!(
        result.is_ok(),
        "idle browser keep-alives must yield their slots"
    );
}

#[tokio::test]
async fn consecutive_requests_reuse_one_upstream_connection() {
    let origin = Origin::start(Duration::ZERO).await;
    let (address, _, cancel, worker) = super::tests::capture(None, production_client()).await;
    let mut socket = TcpStream::connect(address).await.unwrap();
    for _ in 0..4 {
        request(&mut socket, origin.address).await;
    }
    let accepted = origin.accepted.load(Ordering::Relaxed);
    cancel.cancel();
    worker.await.unwrap();
    drop(socket);
    origin.close().await;
    assert_eq!(
        accepted, 1,
        "same-origin keep-alive must avoid repeated handshakes"
    );
}

#[tokio::test]
async fn idle_reclamation_does_not_interrupt_a_streaming_response() {
    let slow = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let slow_address = slow.local_addr().unwrap();
    let release = Arc::new(Notify::new());
    let finish = release.clone();
    let source = tokio::spawn(async move {
        let (mut socket, _) = slow.accept().await.unwrap();
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            headers.push(socket.read_u8().await.unwrap());
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nab")
            .await
            .unwrap();
        finish.notified().await;
        socket.write_all(b"cd").await.unwrap();
    });
    let origin = Origin::start(Duration::ZERO).await;
    let (address, _, cancel, worker) = super::tests::capture(None, production_client()).await;
    let mut streaming = TcpStream::connect(address).await.unwrap();
    streaming
        .write_all(
            format!("GET http://{slow_address}/stream HTTP/1.1\r\nHost: {slow_address}\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") {
        headers.push(streaming.read_u8().await.unwrap());
    }
    let mut first = [0; 2];
    streaming.read_exact(&mut first).await.unwrap();
    assert_eq!(&first, b"ab");
    let mut parked = Vec::new();
    for _ in 1..super::proxy::MAX_CONNECTIONS {
        let mut socket = TcpStream::connect(address).await.unwrap();
        request(&mut socket, origin.address).await;
        parked.push(socket);
    }
    let mut next = TcpStream::connect(address).await.unwrap();
    let admitted =
        tokio::time::timeout(Duration::from_secs(1), request(&mut next, origin.address)).await;
    release.notify_one();
    let mut last = [0; 2];
    let completed =
        tokio::time::timeout(Duration::from_secs(1), streaming.read_exact(&mut last)).await;
    source.await.unwrap();
    cancel.cancel();
    worker.await.unwrap();
    drop(parked);
    drop(next);
    drop(streaming);
    origin.close().await;
    assert!(admitted.is_ok());
    assert!(matches!(completed, Ok(Ok(_))));
    assert_eq!(&last, b"cd");
}

#[tokio::test]
async fn switching_origin_retires_the_previous_pool() {
    let first = Origin::start(Duration::ZERO).await;
    let second = Origin::start(Duration::ZERO).await;
    let (address, _, cancel, worker) = super::tests::capture(None, production_client()).await;
    let mut socket = TcpStream::connect(address).await.unwrap();
    for target in [first.address, second.address, first.address] {
        request(&mut socket, target).await;
    }
    let counts = (
        first.accepted.load(Ordering::Relaxed),
        second.accepted.load(Ordering::Relaxed),
    );
    cancel.cancel();
    worker.await.unwrap();
    drop(socket);
    first.close().await;
    second.close().await;
    assert_eq!(
        counts,
        (2, 1),
        "a browser connection must retain only its current origin pool"
    );
}

#[tokio::test]
async fn stopping_capture_closes_the_cached_upstream_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let source_address = listener.local_addr().unwrap();
    let source = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            headers.push(socket.read_u8().await.unwrap());
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            .await
            .unwrap();
        let mut byte = [0];
        socket.read(&mut byte).await.unwrap()
    });
    let (address, _, cancel, worker) = super::tests::capture(None, production_client()).await;
    let mut socket = TcpStream::connect(address).await.unwrap();
    request(&mut socket, source_address).await;
    cancel.cancel();
    worker.await.unwrap();
    drop(socket);
    let closed = tokio::time::timeout(Duration::from_secs(1), source).await;
    assert!(
        matches!(closed, Ok(Ok(0))),
        "stopping must release idle upstream keep-alives"
    );
}
