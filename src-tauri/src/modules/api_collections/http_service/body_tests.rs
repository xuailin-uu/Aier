use super::*;
use crate::modules::api_collections::body::*;
use std::io::Write;

#[tokio::test]
async fn malformed_compression_and_conflicting_content_types_fail_explicitly() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = BodyServer::new(b"not-gzip".to_vec(), Some("gzip")).await;
    let request = fixture.request(&server.url).await;
    fixture.service.start(request.clone()).await.unwrap();
    let execution = fixture.finish(&request.execution_id).await;
    assert_eq!(
        execution.error.unwrap().code,
        "collection.response_decode_failed"
    );
    server.next().await;
    let mut request = fixture.request(&server.url).await;
    request.configuration.headers = vec![
        row("Content-Type", "text/plain"),
        row("content-type", "application/json"),
    ];
    fixture.service.start(request.clone()).await.unwrap();
    assert_eq!(
        fixture
            .finish(&request.execution_id)
            .await
            .error
            .unwrap()
            .code,
        "collection.invalid_header"
    );
    assert!(server.wire.try_recv().is_err());
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn form_secrets_are_protected_node_bound_and_redacted_on_echo() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = BodyServer::new(b"form-private-fixture".to_vec(), None).await;
    let mut request = fixture.request(&server.url).await;
    request.method = CollectionHttpMethod::Post;
    let mut field = row("password", "");
    field.secret = true;
    field.secret_draft = Some(
        fixture
            .repo
            .stage_secret(StageCollectionSecretRequest {
                node_id: request.node_id.clone(),
                purpose: CollectionSecretPurpose::FormData {
                    row_id: field.id.clone(),
                },
                value: "form-private-fixture".into(),
            })
            .await
            .unwrap(),
    );
    field.has_secret = true;
    let mut http = CollectionHttpConfiguration::default();
    http.body.kind = CollectionBodyKind::FormData;
    http.body.form_data.push(field);
    request.http = Some(http);
    let response = fixture.send(request).await;
    let wire = server.next().await;
    assert!(
        String::from_utf8(wire.body)
            .unwrap()
            .contains("form-private-fixture")
    );
    assert!(response.redacted);
    assert_eq!(response.body, "<redacted>");
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn cancelling_a_backpressured_upload_waits_for_file_jobs_and_closes_the_socket() {
    let fixture = Fixture::new(Duration::from_secs(10), true).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (ready, started) = tokio::sync::oneshot::channel();
    let drain = CancellationToken::new();
    let draining = drain.clone();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut chunk = [0; 65536];
        let mut head = Vec::new();
        while !head.windows(4).any(|v| v == b"\r\n\r\n") {
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0);
            head.extend_from_slice(&chunk[..n]);
        }
        let _ = ready.send(());
        draining.cancelled().await;
        loop {
            if socket.read(&mut chunk).await.unwrap_or(0) == 0 {
                break;
            }
        }
    });
    let path = fixture._dir.path().join("cancel.bin");
    std::fs::File::create(&path)
        .unwrap()
        .set_len(MAX_UPLOAD_BYTES)
        .unwrap();
    let mut request = fixture.request(&url).await;
    request.method = CollectionHttpMethod::Post;
    let mut http = CollectionHttpConfiguration::default();
    http.body.kind = CollectionBodyKind::File;
    http.body.file = Some(
        fixture
            .repo
            .file_grants
            .stage(
                &fixture.owner,
                &request.node_id,
                crate::modules::api_collections::files::inspect_selected(&path).unwrap(),
            )
            .unwrap(),
    );
    request.http = Some(http);
    fixture.service.start(request.clone()).await.unwrap();
    started.await.unwrap();
    // Fill the socket send window before cancellation; an early cancellation
    // can pass even when a retained transport Body still owns its File.
    tokio::time::sleep(Duration::from_millis(250)).await;
    fixture
        .service
        .close_node(&fixture.owner, &request.node_id)
        .await
        .unwrap();
    assert_eq!(fixture.service.inner.blocking.available_permits(), 4);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(1)
        .unwrap();
    drain.cancel();
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    fixture.close().await;
}

pub(super) struct Wire {
    pub(super) head: String,
    pub(super) body: Vec<u8>,
    pub(super) total: usize,
    pub(super) hash: [u8; 32],
}
pub(super) struct BodyServer {
    pub(super) url: String,
    wire: mpsc::Receiver<Wire>,
    task: JoinHandle<()>,
}
impl BodyServer {
    pub(super) async fn new(response: Vec<u8>, encoding: Option<&str>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (sender, wire) = mpsc::channel(8);
        let encoding = encoding.map(str::to_owned);
        let task = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let mut chunk = [0u8; 65536];
                let end = loop {
                    let n = socket.read(&mut chunk).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    bytes.extend_from_slice(&chunk[..n]);
                    if let Some(end) = bytes.windows(4).position(|value| value == b"\r\n\r\n") {
                        break end + 4;
                    }
                    assert!(bytes.len() < 65536);
                };
                let head = String::from_utf8(bytes[..end].to_vec()).unwrap();
                let length = head
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length: ")
                            .map(str::to_owned)
                    })
                    .map(|v| v.parse::<usize>().unwrap())
                    .unwrap_or(0);
                assert!(length <= MAX_UPLOAD_BYTES as usize + 65536);
                let mut total = bytes.len() - end;
                let mut hash = Sha256::new();
                hash.update(&bytes[end..]);
                let mut body = bytes[end..].to_vec();
                while total < length {
                    let n = socket
                        .read(&mut chunk[..(length - total).min(65536)])
                        .await
                        .unwrap();
                    if n == 0 {
                        break;
                    }
                    total += n;
                    hash.update(&chunk[..n]);
                    let keep = n.min((128 * 1024usize).saturating_sub(body.len()));
                    body.extend_from_slice(&chunk[..keep]);
                }
                sender
                    .send(Wire {
                        head,
                        body,
                        total,
                        hash: hash.finalize().into(),
                    })
                    .await
                    .unwrap();
                let extra = encoding
                    .as_ref()
                    .map(|e| format!("Content-Encoding: {e}\r\n"))
                    .unwrap_or_default();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/plain\r\n{extra}Connection: close\r\n\r\n",
                    response.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&response).await;
            }
        });
        Self { url, wire, task }
    }
    pub(super) async fn next(&mut self) -> Wire {
        tokio::time::timeout(Duration::from_secs(5), self.wire.recv())
            .await
            .unwrap()
            .unwrap()
    }
    pub(super) async fn close(self) {
        self.task.abort();
        let _ = self.task.await;
    }
}

#[tokio::test]
async fn seven_body_kinds_preserve_bytes_and_derive_length_boundary_and_type() {
    let fixture = Fixture::new(Duration::from_secs(10), true).await;
    let mut server = BodyServer::new(b"ok".to_vec(), None).await;
    for kind in [
        CollectionBodyKind::None,
        CollectionBodyKind::Json,
        CollectionBodyKind::Text,
        CollectionBodyKind::Raw,
        CollectionBodyKind::Xml,
        CollectionBodyKind::FormData,
        CollectionBodyKind::File,
    ] {
        let mut request = fixture.request(&server.url).await;
        request.method = CollectionHttpMethod::Post;
        let mut http = CollectionHttpConfiguration::default();
        http.body.kind = kind;
        let expected = match kind {
            CollectionBodyKind::Json => {
                http.body.text.json = "{\r\n  \"汉字\": \"值\"\r\n}".into();
                http.body.text.json.as_bytes().to_vec()
            }
            CollectionBodyKind::Text => {
                http.body.text.text = "中文\r\nsecond\rthird\n".into();
                http.body.text.text.as_bytes().to_vec()
            }
            CollectionBodyKind::Raw => {
                http.body.text.raw = "raw\0数据\r\n".into();
                http.body.text.raw.as_bytes().to_vec()
            }
            CollectionBodyKind::Xml => {
                http.body.text.xml = "<x>汉字&amp;</x>\r\n".into();
                http.body.text.xml.as_bytes().to_vec()
            }
            CollectionBodyKind::FormData => {
                let mut disabled = row("ignored", "absent");
                disabled.enabled = false;
                http.body.form_data = vec![row("name", "中文"), row("name", "second"), disabled];
                Vec::new()
            }
            CollectionBodyKind::File => {
                let path = fixture._dir.path().join("data.bin");
                std::fs::write(&path, [0, 255, 1, 2, 3]).unwrap();
                let file = crate::modules::api_collections::files::inspect_selected(&path).unwrap();
                http.body.file = Some(
                    fixture
                        .repo
                        .file_grants
                        .stage(&fixture.owner, &request.node_id, file)
                        .unwrap(),
                );
                vec![0, 255, 1, 2, 3]
            }
            _ => Vec::new(),
        };
        request.http = Some(http);
        fixture.send(request).await;
        let wire = server.next().await;
        if kind != CollectionBodyKind::None {
            assert!(
                wire.head
                    .contains(&format!("content-length: {}\r\n", wire.total)),
                "{kind:?}: {}",
                wire.head
            );
        }
        if kind == CollectionBodyKind::FormData {
            let content_type = wire
                .head
                .lines()
                .find(|v| v.starts_with("content-type:"))
                .unwrap();
            let boundary = content_type.split("boundary=").nth(1).unwrap();
            let text = String::from_utf8(wire.body).unwrap();
            assert!(text.starts_with(&format!("--{boundary}\r\n")));
            assert!(text.ends_with(&format!("--{boundary}--\r\n")));
            assert_eq!(text.matches("name=\"name\"").count(), 2);
            assert!(text.contains("中文"));
            assert!(!text.contains("ignored"));
        } else {
            assert_eq!(wire.body, expected);
        }
    }
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn body_validation_fails_before_network_and_drafts_survive_type_changes() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let server = BodyServer::new(Vec::new(), None).await;
    for (kind, method, code) in [
        (
            CollectionBodyKind::Json,
            CollectionHttpMethod::Post,
            "collection.invalid_json",
        ),
        (
            CollectionBodyKind::File,
            CollectionHttpMethod::Post,
            "collection.file_required",
        ),
        (
            CollectionBodyKind::Text,
            CollectionHttpMethod::Trace,
            "collection.method_body",
        ),
        (
            CollectionBodyKind::Text,
            CollectionHttpMethod::Connect,
            "collection.method_body",
        ),
        (
            CollectionBodyKind::FormData,
            CollectionHttpMethod::Post,
            "collection.multipart_content_type",
        ),
    ] {
        let mut request = fixture.request(&server.url).await;
        request.method = method;
        let mut http = CollectionHttpConfiguration::default();
        http.body.kind = kind;
        http.body.text.json = "{bad json".into();
        http.body.text.text = "retained".into();
        if kind == CollectionBodyKind::FormData {
            request
                .configuration
                .headers
                .push(row("Content-Type", "multipart/form-data; boundary=wrong"));
        }
        request.http = Some(http.clone());
        let saved = fixture
            .repo
            .save(SaveCollectionDefinitionRequest {
                websocket: None,
                node_id: request.node_id.clone(),
                expected_revision: request.expected_revision,
                name: format!("draft-{}", request.node_id),
                method,
                url: server.url.clone(),
                configuration: request.configuration.clone(),
                http: Some(http),
            })
            .await
            .unwrap();
        assert_eq!(saved.http.as_ref().unwrap().body.text.json, "{bad json");
        assert_eq!(saved.http.as_ref().unwrap().body.text.text, "retained");
        request.expected_revision = saved.node.revision;
        fixture.service.start(request.clone()).await.unwrap();
        assert_eq!(
            fixture
                .finish(&request.execution_id)
                .await
                .error
                .unwrap()
                .code,
            code
        );
    }
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn defaults_can_be_disabled_or_overridden_without_automatic_encoding_reappearing() {
    let fixture = Fixture::new(Duration::from_secs(5), true).await;
    let mut server = BodyServer::new(b"ok".to_vec(), None).await;
    let mut ids = Vec::new();
    for disable in [false, true] {
        let mut request = fixture.request(&server.url).await;
        let mut http = CollectionHttpConfiguration::default();
        for header in &mut http.default_headers {
            if ![
                CollectionDefaultHeaderKind::Host,
                CollectionDefaultHeaderKind::ContentType,
                CollectionDefaultHeaderKind::ContentLength,
            ]
            .contains(&header.kind)
            {
                header.enabled = !disable;
            }
        }
        request.http = Some(http);
        fixture.send(request).await;
        let head = server.next().await.head;
        for name in [
            "user-agent:",
            "connection:",
            "accept:",
            "accept-encoding:",
            "request-id:",
        ] {
            assert_eq!(head.contains(name), !disable, "{head}");
        }
        if !disable {
            ids.push(
                head.lines()
                    .find(|v| v.starts_with("request-id:"))
                    .unwrap()
                    .to_owned(),
            );
        }
    }
    let mut request = fixture.request(&server.url).await;
    request
        .configuration
        .headers
        .push(row("User-Agent", "custom"));
    fixture.send(request).await;
    let head = server.next().await.head;
    assert!(head.contains("user-agent: custom\r\n"));
    assert!(
        !ids.contains(
            &head
                .lines()
                .find(|v| v.starts_with("request-id:"))
                .unwrap()
                .to_owned()
        )
    );
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn gzip_brotli_deflate_decode_and_inflated_limit_is_enforced() {
    for (encoding, bomb) in [
        ("gzip", false),
        ("br", false),
        ("deflate", false),
        ("gzip", true),
    ] {
        let input = if bomb {
            vec![b'x'; MAX_HTTP_READ_BYTES + 1]
        } else {
            "压缩内容\r\n".as_bytes().to_vec()
        };
        let mut compressed = Vec::new();
        match encoding {
            "br" => {
                let mut writer = brotli::CompressorWriter::new(&mut compressed, 4096, 5, 22);
                writer.write_all(&input).unwrap();
            }
            "gzip" => {
                let mut writer =
                    flate2::write::GzEncoder::new(&mut compressed, flate2::Compression::default());
                writer.write_all(&input).unwrap();
                writer.finish().unwrap();
            }
            _ => {
                let mut writer = flate2::write::ZlibEncoder::new(
                    &mut compressed,
                    flate2::Compression::default(),
                );
                writer.write_all(&input).unwrap();
                writer.finish().unwrap();
            }
        }
        let fixture = Fixture::new(Duration::from_secs(8), true).await;
        let mut server = BodyServer::new(compressed, Some(encoding)).await;
        let request = fixture.request(&server.url).await;
        fixture.service.start(request.clone()).await.unwrap();
        let meta = fixture.finish(&request.execution_id).await;
        if bomb {
            assert_eq!(meta.error.unwrap().code, "collection.response_limit");
        } else {
            assert_eq!(
                meta.state,
                CollectionHttpState::Completed,
                "{:?}",
                meta.error
            );
            assert_eq!(
                fixture
                    .service
                    .response(&fixture.owner, &request.execution_id)
                    .unwrap()
                    .body
                    .as_bytes(),
                input
            );
        }
        server.next().await;
        fixture.close().await;
        server.close().await;
    }
}

#[tokio::test]
async fn native_file_grants_are_scoped_saved_and_rechecked_with_a_bounded_stream() {
    let fixture = Fixture::new(Duration::from_secs(20), true).await;
    let mut server = BodyServer::new(b"ok".to_vec(), None).await;
    let path = fixture._dir.path().join("upload.bin");
    {
        let mut file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_UPLOAD_BYTES).unwrap();
        file.write_all(b"prefix").unwrap();
    }
    let mut request = fixture.request(&server.url).await;
    request.method = CollectionHttpMethod::Post;
    let private = crate::modules::api_collections::files::inspect_selected(&path).unwrap();
    let selection = fixture
        .repo
        .file_grants
        .stage(&fixture.owner, &request.node_id, private.clone())
        .unwrap();
    let other = uuid::Uuid::new_v4().to_string();
    assert!(
        fixture
            .repo
            .file_grants
            .resolve(&other, &selection, None)
            .is_err()
    );
    let mut http = CollectionHttpConfiguration::default();
    http.body.kind = CollectionBodyKind::File;
    http.body.file = Some(selection.clone());
    request.http = Some(http.clone());
    let saved = fixture
        .repo
        .save(SaveCollectionDefinitionRequest {
            websocket: None,
            node_id: request.node_id.clone(),
            expected_revision: request.expected_revision,
            name: "file".into(),
            method: request.method,
            url: server.url.clone(),
            configuration: request.configuration.clone(),
            http: Some(http),
        })
        .await
        .unwrap();
    let public = serde_json::to_string(&saved).unwrap();
    assert!(!public.contains(&path.to_string_lossy().to_string()));
    assert!(!public.contains("identity"));
    assert!(
        fixture
            .repo
            .file_grants
            .resolve(&request.node_id, &selection, None)
            .is_err()
    );
    request.expected_revision = saved.node.revision;
    request.http = None;
    fixture.send(request.clone()).await;
    let wire = server.next().await;
    assert_eq!(wire.total, MAX_UPLOAD_BYTES as usize);
    assert_eq!(&wire.body[..6], b"prefix");
    let mut expected = Sha256::new();
    expected.update(b"prefix");
    let zero = [0u8; 65536];
    let mut remaining = MAX_UPLOAD_BYTES as usize - 6;
    while remaining > 0 {
        let n = remaining.min(zero.len());
        expected.update(&zero[..n]);
        remaining -= n;
    }
    assert_eq!(wire.hash, <[u8; 32]>::from(expected.finalize()));
    std::fs::write(&path, b"changed").unwrap();
    request.execution_id = uuid::Uuid::new_v4().to_string();
    fixture.service.start(request.clone()).await.unwrap();
    assert_eq!(
        fixture
            .finish(&request.execution_id)
            .await
            .error
            .unwrap()
            .code,
        "collection.file_changed"
    );
    std::fs::remove_file(&path).unwrap();
    request.execution_id = uuid::Uuid::new_v4().to_string();
    fixture.service.start(request.clone()).await.unwrap();
    assert_eq!(
        fixture
            .finish(&request.execution_id)
            .await
            .error
            .unwrap()
            .code,
        "collection.file_not_found"
    );
    {
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_UPLOAD_BYTES + 1).unwrap();
    }
    assert_eq!(
        crate::modules::api_collections::files::inspect_selected(&path)
            .unwrap_err()
            .code,
        "collection.file_limit"
    );
    fixture.close().await;
    server.close().await;
}
