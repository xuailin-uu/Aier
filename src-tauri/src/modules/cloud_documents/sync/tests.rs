use super::*;
use crate::infrastructure::protection::TestDataProtector;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn service(root: &std::path::Path) -> CloudDocumentService {
    let mut service = CloudDocumentService::new(
        root,
        Arc::new(tokio::sync::Semaphore::new(4)),
        TaskRegistry::default(),
    );
    service.protector = Arc::new(TestDataProtector);
    service
}
fn request(password: Option<&str>) -> SaveCloudSyncSettingsRequest {
    SaveCloudSyncSettingsRequest {
        server_url: "https://dav.jianguoyun.com/dav/".into(),
        account: "fixture@example.com".into(),
        remote_folder: "probe".into(),
        password: password.map(str::to_owned),
        auto_sync_enabled: false,
        auto_sync_interval_minutes: 30,
    }
}

#[test]
fn automatic_sync_starts_outside_tokio_and_drains_on_shutdown() {
    // Match Tauri's synchronous Ready callback, rather than a #[tokio::test].
    assert!(tokio::runtime::Handle::try_current().is_err());
    let dir = tempfile::tempdir().expect("fixture");
    let service = service(dir.path());
    service.start_auto_sync();
    service.start_auto_sync();
    assert!(service.auto_sync_started.load(Ordering::Acquire));
    service.shutdown();
    tauri::async_runtime::block_on(async {
        tokio::time::timeout(Duration::from_secs(5), service.wait_for_shutdown())
            .await
            .expect("automatic sync must release tracked work");
    });
    assert!(service.tracker.is_empty());
}

#[test]
fn automatic_sync_does_not_start_after_shutdown() {
    let dir = tempfile::tempdir().expect("fixture");
    let service = service(dir.path());
    service.shutdown();
    service.start_auto_sync();
    assert!(!service.auto_sync_started.load(Ordering::Acquire));
    assert!(service.tracker.is_empty());
}

#[tokio::test]
async fn cloud_sync_settings_encrypt_secret_and_retain_it_when_password_is_blank() {
    let dir = tempfile::tempdir().expect("fixture");
    let service = service(dir.path());
    assert!(
        !service
            .sync_settings()
            .await
            .expect("defaults")
            .has_password
    );
    let saved = service
        .save_sync_settings(request(Some("fixture-password")))
        .await
        .expect("save");
    assert!(saved.has_password);
    assert!(!saved.auto_sync_enabled);
    assert_eq!(saved.auto_sync_interval_minutes, 30);
    let config = std::fs::read(dir.path().join("cloud-sync.json")).expect("config");
    assert!(!String::from_utf8_lossy(&config).contains("fixture-password"));
    let mut automatic = request(None);
    automatic.auto_sync_enabled = true;
    automatic.auto_sync_interval_minutes = 15;
    let automatic = service.save_sync_settings(automatic).await.expect("retain");
    assert!(automatic.auto_sync_enabled);
    assert_eq!(
        service
            .sync_settings()
            .await
            .expect("reload")
            .auto_sync_interval_minutes,
        15
    );
    let (_, secret) = service.sync_credentials(None).await.expect("credentials");
    assert_eq!(secret.as_str(), "fixture-password");
    let mut invalid = request(None);
    invalid.account = "other@example.com".into();
    assert!(service.save_sync_settings(invalid).await.is_err());
    service.shutdown();
    service.wait_for_shutdown().await;
}

#[test]
fn cloud_sync_settings_default_old_config_and_reject_unbounded_interval() {
    let old: CloudSyncSettings = serde_json::from_value(serde_json::json!({
        "serverUrl": "https://dav.jianguoyun.com/dav/",
        "account": "fixture@example.com",
        "remoteFolder": "probe",
        "hasPassword": true
    }))
    .expect("previous config");
    assert!(!old.auto_sync_enabled);
    assert_eq!(old.auto_sync_interval_minutes, 30);
    let mut invalid = request(None);
    invalid.auto_sync_interval_minutes = 1;
    assert!(invalid.validate().is_err());
}

#[test]
fn cloud_sync_rejects_unsafe_endpoints_paths_and_xml() {
    for url in [
        "http://dav.jianguoyun.com/dav/",
        "https://evil.example/dav/",
        "https://user:secret@dav.jianguoyun.com/dav/",
        "https://dav.jianguoyun.com/dav/?secret=1",
    ] {
        let mut req = request(Some("password"));
        req.server_url = url.into();
        assert!(req.validate().is_err());
    }
    for folder in ["../x", "a/b", "", "CON"] {
        let mut req = request(Some("password"));
        req.remote_folder = folder.into();
        assert!(req.validate().is_err());
    }
    assert!(listing(b"<!DOCTYPE bad><xml/>").is_err());
    assert!(RemoteRevision::parse("../../outside.dtb.json").is_err());
}

struct Server {
    base: Url,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
    fail_get: Arc<std::sync::atomic::AtomicBool>,
}
impl Server {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let base = Url::parse(&format!(
            "http://{}/dav/probe/",
            listener.local_addr().expect("addr")
        ))
        .expect("url");
        let stop = CancellationToken::new();
        let cancellation = stop.clone();
        let fail_get = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fail = fail_get.clone();
        let task = tokio::spawn(async move {
            let mut files: HashMap<String, Vec<u8>> = HashMap::new();
            let mut folders = HashSet::<String>::new();
            loop {
                let (mut socket, _) = tokio::select! { result = listener.accept() => result.expect("accept"), () = cancellation.cancelled() => break };
                let mut input = Vec::new();
                let header_end;
                loop {
                    let mut chunk = [0; 4096];
                    let size = socket.read(&mut chunk).await.expect("read");
                    if size == 0 {
                        return;
                    }
                    input.extend_from_slice(&chunk[..size]);
                    if let Some(index) = input.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                        header_end = index + 4;
                        break;
                    }
                    assert!(input.len() < 16384);
                }
                let header = String::from_utf8_lossy(&input[..header_end]).to_string();
                let length = header
                    .lines()
                    .find_map(|line| {
                        line.to_lowercase()
                            .strip_prefix("content-length:")
                            .map(|n| n.trim().parse::<usize>().expect("length"))
                    })
                    .unwrap_or(0);
                assert!(length < MAX_ENVELOPE);
                while input.len() < header_end + length {
                    let mut chunk = [0; 8192];
                    let size = socket.read(&mut chunk).await.expect("body");
                    assert!(size > 0);
                    input.extend_from_slice(&chunk[..size]);
                }
                let mut first = header.lines().next().expect("request").split_whitespace();
                let method = first.next().expect("method");
                let path = first.next().expect("path");
                let field = |name: &str| {
                    header.lines().find_map(|line| {
                        line.split_once(':')
                            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
                            .map(|(_, value)| value.trim().to_owned())
                    })
                };
                let etag = files
                    .get(path)
                    .map(|bytes| format!("\"{:x}\"", Sha256::digest(bytes)));
                let mismatch = field("If-Match").is_some_and(|value| Some(value) != etag);
                let (status, body) = match method {
                    "PUT" | "DELETE" | "MOVE" if mismatch => (412, Vec::new()),
                    "MKCOL" => {
                        let folder = format!("{}/", path.trim_end_matches('/'));
                        if files.contains_key(folder.trim_end_matches('/')) {
                            (405, Vec::new())
                        } else {
                            (if folders.insert(folder) { 201 } else { 405 }, Vec::new())
                        }
                    }
                    "PROPFIND" if !folders.contains(path) => (404, Vec::new()),
                    "PROPFIND" => {
                        let mut body = format!(
                            "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{path}</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>"
                        );
                        for name in files.keys().chain(folders.iter()).filter(|name| {
                            name.as_str() != path
                                && name.strip_prefix(path).is_some_and(|suffix| {
                                    !suffix.trim_end_matches('/').contains('/')
                                })
                        }) {
                            body.push_str(&format!(
                                "<d:response><d:href>{name}</d:href></d:response>"
                            ));
                        }
                        body.push_str("</d:multistatus>");
                        (207, body.into_bytes())
                    }
                    "PUT" => {
                        let old = files
                            .insert(path.into(), input[header_end..header_end + length].to_vec());
                        (if old.is_some() { 204 } else { 201 }, Vec::new())
                    }
                    "GET"
                        if path.ends_with(".dtb.json")
                            && fail.swap(false, std::sync::atomic::Ordering::SeqCst) =>
                    {
                        (503, Vec::new())
                    }
                    "GET" => files
                        .get(path)
                        .map(|body| (200, body.clone()))
                        .unwrap_or((404, Vec::new())),
                    "HEAD" => (if files.contains_key(path) { 200 } else { 404 }, Vec::new()),
                    "MOVE" => {
                        let destination = Url::parse(&field("Destination").expect("destination"))
                            .expect("url")
                            .path()
                            .to_owned();
                        if files.contains_key(&destination)
                            && field("Overwrite").as_deref() == Some("F")
                        {
                            (412, Vec::new())
                        } else if let Some(bytes) = files.remove(path) {
                            files.insert(destination, bytes);
                            (201, Vec::new())
                        } else {
                            (404, Vec::new())
                        }
                    }
                    "DELETE" => (
                        if files.remove(path).is_some() {
                            204
                        } else {
                            404
                        },
                        Vec::new(),
                    ),
                    _ => (405, Vec::new()),
                };
                let etag = if matches!(method, "GET" | "HEAD") && status == 200 {
                    etag.map(|value| format!("ETag: {value}\r\n"))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                socket.write_all(format!("HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\n{etag}Connection: close\r\n\r\n", body.len()).as_bytes()).await.expect("header");
                socket.write_all(&body).await.expect("response");
            }
        });
        Self {
            base,
            stop,
            task,
            fail_get,
        }
    }
    fn dav(&self) -> Dav {
        let mut dav = Dav::new(
            request(Some("password")).validate().expect("settings"),
            Zeroizing::new("password".into()),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .expect("client");
        dav.client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .expect("test client");
        dav.base = self.base.clone();
        dav
    }
    async fn close(self) {
        self.stop.cancel();
        self.task.await.expect("server stopped");
    }
}

async fn create(
    service: &CloudDocumentService,
    name: &str,
    kind: CloudDocumentKind,
    parent: Option<String>,
) -> CloudDocument {
    service
        .create(CreateCloudDocumentRequest {
            parent_id: parent,
            name: name.into(),
            kind,
        })
        .await
        .expect("create")
}
async fn save(
    service: &CloudDocumentService,
    document: &CloudDocument,
    content: &str,
) -> CloudDocument {
    service
        .save(SaveCloudDocumentRequest {
            id: document.meta.id.clone(),
            expected_revision: document.meta.revision.clone(),
            content: content.into(),
        })
        .await
        .expect("save")
}

#[tokio::test]
async fn cloud_sync_binary_upload_download_and_external_edit_preserve_exact_bytes() {
    let dir = tempfile::tempdir().expect("fixture");
    let a = service(&dir.path().join("a"));
    let b = service(&dir.path().join("b"));
    let server = Server::start().await;
    let source = dir.path().join("合同 #%.docx");
    let bytes = (0..=255).collect::<Vec<u8>>();
    std::fs::write(&source, &bytes).expect("source");
    let original = a
        .run(None, move |files| {
            let report = crate::infrastructure::cloud_document_upload::upload_paths(
                files,
                vec![source],
                UploadCloudDocumentsRequest {
                    parent_id: None,
                    directory: false,
                },
                |_| Ok(()),
            )?;
            files.read(&report.items[0].document.as_ref().expect("metadata").id)
        })
        .await
        .expect("upload");
    assert_eq!(original.meta.kind, CloudDocumentKind::Binary);
    exchange(&a, server.dav()).await.expect("publish original");
    exchange(&b, server.dav()).await.expect("download original");
    let received = b.read(original.meta.id.clone()).await.expect("read");
    assert_eq!(transfer_content_bytes(&received).expect("bytes"), bytes);
    let mut dav = server.dav();
    let url = dav
        .path_url(std::slice::from_ref(&original.meta.name), false)
        .expect("url");
    let (status, remote) = dav
        .request(Method::GET, url.clone(), None, None, MAX_SNAPSHOT_BYTES)
        .await
        .expect("raw GET");
    assert_eq!(status, 200);
    assert_eq!(remote, bytes);
    let modified = vec![0, 0xff, 0xfe, 0x80, 0, 42];
    let (status, _) = dav
        .request(Method::PUT, url, Some(modified.clone()), None, 1024)
        .await
        .expect("external edit");
    assert!(matches!(status.as_u16(), 200 | 201 | 204));
    exchange(&a, server.dav())
        .await
        .expect("receive binary edit");
    exchange(&b, server.dav())
        .await
        .expect("receive binary revision");
    for service in [&a, &b] {
        let current = service
            .read(original.meta.id.clone())
            .await
            .expect("modified");
        assert_eq!(
            transfer_content_bytes(&current).expect("modified bytes"),
            modified
        );
        assert_eq!(current.meta.content_bytes as usize, modified.len());
        service.shutdown();
        service.wait_for_shutdown().await;
    }
    server.close().await;
}

#[tokio::test]
async fn cloud_sync_two_devices_roundtrip_conflicts_retries_and_tombstones() {
    let dir = tempfile::tempdir().expect("fixture");
    let a = service(&dir.path().join("a"));
    let b = service(&dir.path().join("b"));
    let server = Server::start().await;
    let folder = create(&a, "目录", CloudDocumentKind::Folder, None).await;
    let text = create(
        &a,
        "note.custom",
        CloudDocumentKind::Text,
        Some(folder.meta.id.clone()),
    )
    .await;
    let text = save(&a, &text, "原始\r\n文本\n").await;
    create(&a, "board.drawnix", CloudDocumentKind::Board, None).await;
    create(&a, "book.univer.json", CloudDocumentKind::Sheet, None).await;
    assert_eq!(
        exchange(&a, server.dav()).await.expect("upload").uploaded,
        4
    );
    assert_eq!(
        exchange(&b, server.dav())
            .await
            .expect("download")
            .downloaded,
        4
    );
    assert_eq!(
        b.read(text.meta.id.clone()).await.expect("read").content,
        text.content
    );
    let remote = b.read(text.meta.id.clone()).await.expect("remote");
    save(&a, &text, "device A").await;
    save(&b, &remote, "device B").await;
    exchange(&a, server.dav()).await.expect("A upload");
    assert!(exchange(&b, server.dav()).await.expect("B merge").conflicts > 0);
    exchange(&a, server.dav()).await.expect("A merge");
    exchange(&b, server.dav()).await.expect("B converge");
    for service in [&a, &b] {
        let values = service
            .run(None, |files| {
                files
                    .catalog()?
                    .iter()
                    .filter(|meta| meta.kind == CloudDocumentKind::Text)
                    .map(|meta| files.read(&meta.id).map(|doc| doc.content))
                    .collect::<AppResult<Vec<_>>>()
            })
            .await
            .expect("contents");
        assert_eq!(values.len(), 2);
        assert!(values.iter().any(|value| value == "device A"));
        assert!(values.iter().any(|value| value == "device B"));
    }
    let current = a.read(text.meta.id.clone()).await.expect("current");
    a.change(ChangeCloudDocumentRequest {
        id: current.meta.id.clone(),
        expected_revision: current.meta.revision.clone(),
        change: CloudDocumentChange::Trash,
    })
    .await
    .expect("trash");
    exchange(&a, server.dav()).await.expect("upload tombstone");
    exchange(&b, server.dav()).await.expect("receive tombstone");
    assert!(b.read(current.meta.id).await.expect("deleted").meta.deleted);
    a.shutdown();
    b.shutdown();
    a.wait_for_shutdown().await;
    b.wait_for_shutdown().await;
    server.close().await;
}

#[tokio::test]
async fn cloud_sync_cancel_and_missing_configuration_preserve_local_content() {
    let dir = tempfile::tempdir().expect("fixture");
    let service = service(dir.path());
    assert!(service.sync_documents().await.is_err());
    let server = Server::start().await;
    let dav = server.dav();
    dav.cancel.cancel();
    assert!(exchange(&service, dav).await.is_err());
    assert!(
        service
            .run(None, |files| files.catalog())
            .await
            .expect("catalog")
            .is_empty()
    );
    service.shutdown();
    service.wait_for_shutdown().await;
    server.close().await;
}

#[tokio::test]
async fn cloud_sync_rejects_oversized_manifest_without_changing_the_head() {
    let dir = tempfile::tempdir().expect("fixture");
    let service = service(dir.path());
    let original = create(&service, "safe.txt", CloudDocumentKind::Text, None).await;
    let mut incoming = original.clone();
    incoming.meta.base_revision = Some(original.meta.revision.clone());
    incoming.meta.revision = uuid::Uuid::new_v4().to_string();
    incoming.meta.created_at = "a".repeat(8192);
    assert!(
        service
            .run(None, move |files| files.receive_sync(incoming, false))
            .await
            .is_err()
    );
    assert_eq!(
        service
            .read(original.meta.id)
            .await
            .expect("retained")
            .meta
            .revision,
        original.meta.revision
    );
    service.shutdown();
    service.wait_for_shutdown().await;
}

#[tokio::test]
async fn cloud_sync_lost_upload_confirmation_is_idempotent_on_retry() {
    let directory = tempfile::tempdir().expect("fixture");
    let service = service(directory.path());
    let server = Server::start().await;
    let text = create(&service, "retry.txt", CloudDocumentKind::Text, None).await;
    let text = save(&service, &text, "must survive interrupted verification").await;
    server
        .fail_get
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(exchange(&service, server.dav()).await.is_err());
    let retried = exchange(&service, server.dav()).await.expect("retry");
    assert_eq!(retried.uploaded, 0);
    assert_eq!(retried.conflicts, 0);
    assert_eq!(
        service
            .read(text.meta.id)
            .await
            .expect("local retained")
            .content,
        text.content
    );
    service.shutdown();
    service.wait_for_shutdown().await;
    server.close().await;
}

#[tokio::test]
async fn cloud_sync_publishes_chinese_paths_raw_content_and_native_snapshots() {
    use crate::modules::quick_drafts::{domain::QuickDraftEncoding, service::encode_text};
    let directory = tempfile::tempdir().expect("fixture");
    let service = service(directory.path());
    let server = Server::start().await;
    let folder = create(&service, "目录 #%", CloudDocumentKind::Folder, None).await;
    let mut documents = Vec::new();
    for (index, encoding) in [
        QuickDraftEncoding::Utf8,
        QuickDraftEncoding::Utf8Bom,
        QuickDraftEncoding::Utf16Le,
        QuickDraftEncoding::Utf16Be,
    ]
    .into_iter()
    .enumerate()
    {
        let parent = folder.meta.id.clone();
        let document = service
            .run(None, move |files| {
                files.create_payload(
                    CreateCloudDocumentRequest {
                        parent_id: Some(parent),
                        name: format!("新草稿 {index}.csv"),
                        kind: CloudDocumentKind::Text,
                    },
                    Some(("122\r\n中文\n末尾\r".into(), encoding)),
                )
            })
            .await
            .expect("encoded text");
        documents.push(document);
    }
    documents.push(
        create(
            &service,
            "画板.drawnix",
            CloudDocumentKind::Board,
            Some(folder.meta.id.clone()),
        )
        .await,
    );
    documents.push(
        create(
            &service,
            "表格.univer.json",
            CloudDocumentKind::Sheet,
            Some(folder.meta.id.clone()),
        )
        .await,
    );
    assert_eq!(
        exchange(&service, server.dav())
            .await
            .expect("publish")
            .uploaded,
        7
    );
    let mut dav = server.dav();
    for document in &documents {
        let url = dav
            .path_url(
                &[folder.meta.name.clone(), document.meta.name.clone()],
                false,
            )
            .expect("path");
        assert!(url.as_str().contains("%25"));
        assert!(url.as_str().contains("%23"));
        let (status, bytes) = dav
            .request(Method::GET, url, None, None, MAX_SNAPSHOT_BYTES)
            .await
            .expect("raw get");
        assert_eq!(status, 200);
        assert_eq!(
            bytes,
            encode_text(&document.content, document.meta.encoding)
        );
    }
    let (_, root) = dav
        .request(
            Method::from_bytes(b"PROPFIND").expect("method"),
            dav.base.clone(),
            None,
            Some("1"),
            MAX_MANIFEST_TEST,
        )
        .await
        .expect("root");
    assert!(!String::from_utf8_lossy(&root).contains(".dtb.json"));
    assert_eq!(
        exchange(&service, server.dav())
            .await
            .expect("idempotent")
            .uploaded,
        0
    );
    service.shutdown();
    service.wait_for_shutdown().await;
    server.close().await;
}

const MAX_MANIFEST_TEST: usize = 512 * 1024;

#[tokio::test]
async fn cloud_sync_atomic_create_preserves_raced_files_and_recovers_only_expired_staging() {
    let directory = tempfile::tempdir().expect("fixture");
    let service = service(directory.path());
    let server = Server::start().await;
    let mut dav = server.dav();
    let metadata = dav
        .path_url(&[METADATA_FOLDER.into()], true)
        .expect("metadata");
    dav.request(
        Method::from_bytes(b"MKCOL").expect("method"),
        metadata.clone(),
        None,
        None,
        65536,
    )
    .await
    .expect("mkdir");
    let target = dav.path_url(&["race.csv".into()], false).expect("path");
    dav.request(
        Method::PUT,
        target.clone(),
        Some(b"another writer".to_vec()),
        None,
        65536,
    )
    .await
    .expect("raced creation");
    assert!(
        projection::create_file(&mut dav, target.clone(), b"must not replace".to_vec())
            .await
            .is_err()
    );
    assert_eq!(
        dav.request(Method::GET, target, None, None, 65536)
            .await
            .expect("preserved")
            .1,
        b"another writer"
    );
    let now = chrono::Utc::now().timestamp();
    let stale = dav
        .path_url(
            &[
                METADATA_FOLDER.into(),
                format!("stage-{}-{}.tmp", now - 301, uuid::Uuid::new_v4()),
            ],
            false,
        )
        .expect("old staging");
    let young = dav
        .path_url(
            &[
                METADATA_FOLDER.into(),
                format!("stage-{now}-{}.tmp", uuid::Uuid::new_v4()),
            ],
            false,
        )
        .expect("active staging");
    for url in [&stale, &young] {
        dav.request(
            Method::PUT,
            url.clone(),
            Some(b"staged body".to_vec()),
            None,
            65536,
        )
        .await
        .expect("stage fixture");
    }
    let (_, listing) = dav
        .request(
            Method::from_bytes(b"PROPFIND").expect("method"),
            metadata,
            None,
            Some("1"),
            MAX_MANIFEST_TEST,
        )
        .await
        .expect("list staging");
    projection::recover_stages(&service, &mut dav, listing)
        .await
        .expect("recover");
    assert_eq!(dav.staged, 1);
    assert_eq!(
        dav.request(Method::GET, stale, None, None, 65536)
            .await
            .expect("expired")
            .0,
        404
    );
    assert_eq!(
        dav.request(Method::GET, young, None, None, 65536)
            .await
            .expect("active")
            .1,
        b"staged body"
    );
    dav.staged = 16;
    let target = dav.path_url(&["budget.csv".into()], false).expect("path");
    assert!(
        projection::create_file(&mut dav, target.clone(), b"budget".to_vec())
            .await
            .is_err()
    );
    assert_eq!(
        dav.request(Method::GET, target, None, None, 65536)
            .await
            .expect("no unbounded stages")
            .0,
        404
    );
    service.shutdown();
    service.wait_for_shutdown().await;
    server.close().await;
}

#[tokio::test]
async fn cloud_sync_recovers_legacy_envelopes_into_original_folders_and_files() {
    let directory = tempfile::tempdir().expect("fixture");
    let a = service(&directory.path().join("a"));
    let b = service(&directory.path().join("b"));
    let server = Server::start().await;
    let folder = create(&a, "新建文件夹", CloudDocumentKind::Folder, None).await;
    let text = create(
        &a,
        "新草稿 1.csv",
        CloudDocumentKind::Text,
        Some(folder.meta.id.clone()),
    )
    .await;
    let text = save(&a, &text, "122").await;
    let mut dav = server.dav();
    dav.request(
        Method::from_bytes(b"MKCOL").expect("method"),
        dav.base.clone(),
        None,
        None,
        65536,
    )
    .await
    .expect("root");
    for document in [&folder, &text] {
        let name = RemoteRevision::from_meta(&document.meta).name;
        let url = dav
            .path_url(std::slice::from_ref(&name), false)
            .expect("old path");
        let body = serde_json::to_vec(&SyncEnvelope {
            schema_version: 1,
            document: document.clone(),
        })
        .expect("envelope");
        let (status, _) = dav
            .request(Method::PUT, url, Some(body), None, 65536)
            .await
            .expect("legacy fixture");
        assert_eq!(status, 201);
    }
    assert_eq!(
        exchange(&b, server.dav())
            .await
            .expect("legacy migration")
            .downloaded,
        2
    );
    for document in [&folder, &text] {
        let name = RemoteRevision::from_meta(&document.meta).name;
        let (status, _) = dav
            .request(
                Method::GET,
                dav.path_url(std::slice::from_ref(&name), false)
                    .expect("path"),
                None,
                None,
                MAX_ENVELOPE,
            )
            .await
            .expect("old removed");
        assert_eq!(status, 404);
        let (status, _) = dav
            .request(
                Method::GET,
                dav.file_url(&name).expect("metadata path"),
                None,
                None,
                MAX_ENVELOPE,
            )
            .await
            .expect("metadata retained");
        assert_eq!(status, 200);
    }
    let (status, body) = dav
        .request(
            Method::GET,
            dav.path_url(&[folder.meta.name, text.meta.name], false)
                .expect("real name"),
            None,
            None,
            65536,
        )
        .await
        .expect("raw file");
    assert_eq!(status, 200);
    assert_eq!(body, b"122");
    assert_eq!(b.read(text.meta.id).await.expect("restored").content, "122");
    a.shutdown();
    b.shutdown();
    a.wait_for_shutdown().await;
    b.wait_for_shutdown().await;
    server.close().await;
}

#[tokio::test]
async fn cloud_sync_receives_external_file_edits_and_cleans_old_names_without_overwriting_foreign_files()
 {
    let directory = tempfile::tempdir().expect("fixture");
    let service = service(directory.path());
    let server = Server::start().await;
    let text = create(&service, "原名.csv", CloudDocumentKind::Text, None).await;
    let text = save(&service, &text, "before").await;
    exchange(&service, server.dav()).await.expect("publish");
    let mut dav = server.dav();
    let old = dav
        .path_url(std::slice::from_ref(&text.meta.name), false)
        .expect("path");
    dav.request(
        Method::PUT,
        old.clone(),
        Some("坚果云直接修改\r\n".as_bytes().to_vec()),
        None,
        65536,
    )
    .await
    .expect("external edit");
    assert_eq!(
        exchange(&service, server.dav())
            .await
            .expect("receive external edit")
            .downloaded,
        1
    );
    let current = service.read(text.meta.id.clone()).await.expect("read");
    assert_eq!(current.content, "坚果云直接修改\r\n");
    service
        .change(ChangeCloudDocumentRequest {
            id: current.meta.id.clone(),
            expected_revision: current.meta.revision.clone(),
            change: CloudDocumentChange::Rename("新名字.csv".into()),
        })
        .await
        .expect("rename");
    exchange(&service, server.dav())
        .await
        .expect("publish rename");
    let (status, _) = dav
        .request(Method::GET, old, None, None, 65536)
        .await
        .expect("old path");
    assert_eq!(status, 404);
    let new = dav
        .path_url(&["新名字.csv".into()], false)
        .expect("new path");
    let (status, body) = dav
        .request(Method::GET, new, None, None, 65536)
        .await
        .expect("new file");
    assert_eq!(status, 200);
    assert_eq!(body, "坚果云直接修改\r\n".as_bytes());
    let foreign = dav
        .path_url(&["已有文件.csv".into()], false)
        .expect("foreign path");
    dav.request(
        Method::PUT,
        foreign.clone(),
        Some(b"foreign bytes".to_vec()),
        None,
        65536,
    )
    .await
    .expect("foreign fixture");
    create(&service, "已有文件.csv", CloudDocumentKind::Text, None).await;
    let error = exchange(&service, server.dav())
        .await
        .err()
        .expect("must preserve foreign file");
    assert!(error.code.ends_with("sync_path_conflict"));
    assert_eq!(
        dav.request(Method::GET, foreign, None, None, 65536)
            .await
            .expect("preserved")
            .1,
        b"foreign bytes"
    );
    service.shutdown();
    service.wait_for_shutdown().await;
    server.close().await;
}

/// Explicitly invoked live test, never part of the default suite. Only the owned
/// UUID subcollection is changed; account/password are neither printed nor stored.
#[tokio::test]
#[ignore]
async fn cloud_sync_live_nutstore_two_devices() {
    let source =
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.env"))
            .expect("authorized test configuration");
    let mut fields = HashMap::new();
    let mut active = false;
    for line in source.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            if line.contains("坚果云连接授权配置") {
                active = true;
            } else if active && line != "#" {
                break;
            }
        } else if active && let Some((key, value)) = line.split_once('=') {
            fields.insert(
                key.trim().to_owned(),
                value.trim().trim_matches(['\'', '"']).to_owned(),
            );
        }
    }
    let settings = SaveCloudSyncSettingsRequest {
        server_url: fields.remove("server_url").expect("endpoint"),
        account: fields.remove("account").expect("account"),
        remote_folder: format!("run-{}", &uuid::Uuid::new_v4().to_string()[..8]),
        password: None,
        auto_sync_enabled: false,
        auto_sync_interval_minutes: 30,
    }
    .validate()
    .expect("official endpoint");
    let password = Zeroizing::new(fields.remove("app_password").expect("application password"));
    let base = Url::parse(&format!(
        "https://dav.jianguoyun.com/dav/dtb-probe-ffe284a1a1de/{}/",
        settings.remote_folder
    ))
    .expect("owned fixture path");
    let client = || {
        let mut dav = Dav::new(
            settings.clone(),
            password.clone(),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .expect("client");
        dav.base = base.clone();
        dav
    };
    let directory = tempfile::tempdir().expect("fixture");
    let a = service(&directory.path().join("a"));
    let b = service(&directory.path().join("b"));
    let result = async {
        let folder = create(&a, "新建文件夹 #%", CloudDocumentKind::Folder, None).await;
        let text = create(
            &a,
            "新草稿 1.csv",
            CloudDocumentKind::Text,
            Some(folder.meta.id.clone()),
        )
        .await;
        let text = save(&a, &text, "122").await;
        create(&a, "board.drawnix", CloudDocumentKind::Board, None).await;
        create(&a, "workbook.univer.json", CloudDocumentKind::Sheet, None).await;
        // Reproduce the old release's root-level JSON records in the owned
        // fixture, then exercise the real migration and native file projection.
        let mut probe = client();
        let (status, _) = probe
            .request(
                Method::from_bytes(b"MKCOL")
                    .map_err(|_| cloud_error("fixture_failed", "测试协议错误"))?,
                base.clone(),
                None,
                None,
                65536,
            )
            .await?;
        expected(status, &[201], "无法创建隔离测试目录")?;
        for document in [&folder, &text] {
            let name = RemoteRevision::from_meta(&document.meta).name;
            let body = serde_json::to_vec(&SyncEnvelope {
                schema_version: 1,
                document: document.clone(),
            })
            .map_err(|_| cloud_error("fixture_failed", "测试记录无效"))?;
            let (status, _) = probe
                .request(
                    Method::PUT,
                    probe.path_url(&[name], false)?,
                    Some(body),
                    None,
                    65536,
                )
                .await?;
            expected(status, &[201], "无法建立旧格式测试记录")?;
        }
        let uploaded = exchange(&a, client()).await?;
        let downloaded = exchange(&b, client()).await?;
        if uploaded.uploaded != 2 || downloaded.downloaded != 4 {
            return Err(cloud_error("fixture_failed", "真实双设备同步数量不匹配"));
        }
        let path = probe.path_url(&[folder.meta.name.clone(), text.meta.name.clone()], false)?;
        let (status, body) = probe
            .request(Method::GET, path.clone(), None, None, 65536)
            .await?;
        expected(status, &[200], "真实中文文件路径无法读取")?;
        if body != b"122" {
            return Err(cloud_error("fixture_failed", "真实 CSV 未按原名上传正文"));
        }
        if projection::create_file(
            &mut probe,
            path.clone(),
            b"must not overwrite raced file".to_vec(),
        )
        .await
        .is_ok()
        {
            return Err(cloud_error(
                "fixture_failed",
                "真实服务未保护 MOVE 创建的同名目标",
            ));
        }
        let (status, body) = probe
            .request(Method::GET, path.clone(), None, None, 65536)
            .await?;
        expected(status, &[200], "无法校验同名目标保护")?;
        if body != b"122" {
            return Err(cloud_error("fixture_failed", "真实同名目标保护失败"));
        }
        let (status, root) = probe
            .request(
                Method::from_bytes(b"PROPFIND")
                    .map_err(|_| cloud_error("fixture_failed", "测试协议错误"))?,
                base.clone(),
                None,
                Some("1"),
                MAX_MANIFEST_TEST,
            )
            .await?;
        expected(status, &[207], "真实根目录无法读取")?;
        if String::from_utf8_lossy(&root).contains(".dtb.json") {
            return Err(cloud_error("fixture_failed", "旧修订记录仍出现在根目录"));
        }
        let received = b.read(text.meta.id.clone()).await?;
        if received.content != text.content {
            return Err(cloud_error("fixture_failed", "真实同步正文不一致"));
        }
        save(&a, &text, "device A offline").await;
        save(&b, &received, "device B offline").await;
        exchange(&a, client()).await?;
        exchange(&b, client()).await?;
        exchange(&a, client()).await?;
        exchange(&b, client()).await?;
        for service in [&a, &b] {
            let documents = service
                .run(None, |files| {
                    files
                        .catalog()?
                        .iter()
                        .filter(|meta| meta.kind == CloudDocumentKind::Text)
                        .map(|meta| files.read(&meta.id).map(|document| document.content))
                        .collect::<AppResult<Vec<_>>>()
                })
                .await?;
            if documents.len() != 2
                || !documents.iter().any(|text| text == "device A offline")
                || !documents.iter().any(|text| text == "device B offline")
            {
                return Err(cloud_error(
                    "fixture_failed",
                    "真实同步冲突副本未保留双方内容",
                ));
            }
        }
        let (status, _) = probe
            .request(
                Method::PUT,
                path,
                Some("外部修改\r\n".as_bytes().to_vec()),
                None,
                65536,
            )
            .await?;
        expected(status, &[204], "无法建立远端编辑测试")?;
        exchange(&a, client()).await?;
        exchange(&b, client()).await?;
        for service in [&a, &b] {
            let current = service.read(text.meta.id.clone()).await?;
            if current.content != "外部修改\r\n" {
                return Err(cloud_error("fixture_failed", "远端正文编辑未回传"));
            }
        }
        Ok(())
    }
    .await;
    a.shutdown();
    b.shutdown();
    a.wait_for_shutdown().await;
    b.wait_for_shutdown().await;
    let mut cleanup = client();
    let (status, _) = cleanup
        .request(Method::DELETE, base.clone(), None, None, 64 * 1024)
        .await
        .expect("owned child cleanup request");
    expected(status, &[204, 200, 404], "无法清理本任务测试子目录").expect("cleanup");
    let (status, _) = cleanup
        .request(
            Method::from_bytes(b"PROPFIND").expect("method"),
            base,
            None,
            Some("0"),
            64 * 1024,
        )
        .await
        .expect("cleanup check");
    assert_eq!(status, StatusCode::NOT_FOUND, "owned subcollection removed");
    result.expect("live sync validation");
}

#[tokio::test]
async fn cloud_home_activity_filters_and_progress_are_real_and_persistent() {
    let dir = tempfile::tempdir().expect("fixture");
    let service = service(dir.path());
    let server = Server::start().await;
    let folder = create(&service, "folder", CloudDocumentKind::Folder, None).await;
    let doc = create(
        &service,
        "nested.md",
        CloudDocumentKind::Markdown,
        Some(folder.meta.id.clone()),
    )
    .await;
    let frames = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let output = frames.clone();
    let sink: SyncProgressSink = Arc::new(move |frame| {
        output.lock().push(frame);
        Ok(())
    });
    exchange_with_progress(&service, server.dav(), Some(sink))
        .await
        .expect("local sync server");
    {
        let values = frames.lock();
        assert_eq!(values.first().expect("start").percent, 0);
        assert_eq!(values.last().expect("end").percent, 100);
        assert!(values.len() <= 405);
        assert!(
            values
                .windows(2)
                .all(|pair| pair[0].percent <= pair[1].percent)
        );
    }
    service
        .open_document(doc.meta.id.clone())
        .await
        .expect("visit");
    let request = CloudListRequest {
        all_documents: true,
        kind: Some(CloudDocumentKind::Markdown),
        parent_id: None,
        search: String::new(),
        deleted: false,
        offset: 0,
        pinned_only: false,
        expanded_ids: None,
        reveal_id: None,
        folders_only: false,
    };
    let page = service.list(request.clone()).await.expect("home");
    assert_eq!(page.entries.len(), 1);
    assert!(page.activity[&doc.meta.id].last_accessed_at.is_some());
    assert_eq!(
        page.activity[&doc.meta.id].synced_revision.as_deref(),
        Some(doc.meta.revision.as_str())
    );
    let updated = save(&service, &doc, "changed").await;
    let page = service.list(request).await.expect("changed home");
    assert_ne!(
        page.activity[&doc.meta.id].synced_revision.as_deref(),
        Some(updated.meta.revision.as_str())
    );
    let library = service.library().await.expect("library");
    let persisted = crate::infrastructure::cloud_document_activity::load(dir.path(), &library.id)
        .expect("persistent activity");
    assert!(persisted[&doc.meta.id].last_accessed_at.is_some());
    let sink: SyncProgressSink =
        Arc::new(|_| Err(cloud_error("sync_disconnected", "fixture closed")));
    assert!(
        exchange_with_progress(&service, server.dav(), Some(sink))
            .await
            .is_err()
    );
    service.shutdown();
    service.wait_for_shutdown().await;
}
