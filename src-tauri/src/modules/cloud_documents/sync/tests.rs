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
async fn sync_can_read_existing_collection_that_rejects_duplicate_creation() {
    let server = Server::start().await;
    let mut dav = server.dav();
    let directory = dav.base.clone();
    for _ in 0..2 {
        read_sync_collection(
            &mut dav,
            directory.clone(),
            "read test directory",
            "create test directory",
        )
        .await
        .expect("read collection");
    }
    server.close().await;
}

#[test]
fn sync_distinguishes_credentials_and_directory_permission() {
    let unauthorized =
        expected(StatusCode::UNAUTHORIZED, &[207], "read fixture directory").expect_err("401");
    let forbidden =
        expected(StatusCode::FORBIDDEN, &[207], "read fixture directory").expect_err("403");
    assert_eq!(unauthorized.code, "cloud_document.sync_auth");
    assert_eq!(forbidden.code, "cloud_document.sync_permission");
    assert!(forbidden.message.contains("read fixture directory"));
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
    throttle: Arc<std::sync::atomic::AtomicBool>,
    etag_mode: Arc<std::sync::atomic::AtomicU8>,
    race_validation: Arc<std::sync::atomic::AtomicU8>,
    fail_manifest_publish: Arc<std::sync::atomic::AtomicBool>,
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
        let throttle = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let throttled = throttle.clone();
        // 0: normal; 1: weak HTTP/strong DAV; 2: omitted HTTP/strong DAV;
        // 3: omitted everywhere; 4: weak everywhere; 5: GET only, no DAV property.
        let etag_mode = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let mode = etag_mode.clone();
        // 1 changes the version and honors If-Match; 2 ignores the read guard.
        let race_validation = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let race = race_validation.clone();
        let fail_manifest_publish = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fail_manifest = fail_manifest_publish.clone();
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
                let race_kind = if method == "GET"
                    && field("If-Match").is_some()
                    && race.load(Ordering::Acquire) != 3
                {
                    race.swap(0, Ordering::AcqRel)
                } else if method == "PUT"
                    && field("If-Match").is_some()
                    && race
                        .compare_exchange(3, 0, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                {
                    3
                } else {
                    0
                };
                if race_kind != 0 {
                    files.insert(path.into(), b"concurrent edit".to_vec());
                }
                let etag = files
                    .get(path)
                    .map(|bytes| format!("\"{:x}\"", Sha256::digest(bytes)));
                let mismatch =
                    race_kind != 2 && field("If-Match").is_some_and(|value| Some(value) != etag);
                let (status, body) = match method {
                    _ if throttled.swap(false, Ordering::AcqRel) => (429, Vec::new()),
                    "PUT" | "DELETE" | "MOVE" | "GET" | "HEAD" if mismatch => (412, Vec::new()),
                    "PUT"
                        if path.ends_with("/.developer-toolbox/files.json")
                            && fail_manifest.swap(false, Ordering::AcqRel) =>
                    {
                        (503, Vec::new())
                    }
                    "MKCOL" => {
                        let folder = format!("{}/", path.trim_end_matches('/'));
                        if folders.contains(&folder) {
                            (403, Vec::new())
                        } else if files.contains_key(folder.trim_end_matches('/')) {
                            (405, Vec::new())
                        } else {
                            folders.insert(folder);
                            (201, Vec::new())
                        }
                    }
                    "PROPFIND" if files.contains_key(path) => {
                        assert_eq!(field("Depth").as_deref(), Some("0"));
                        let value = match mode.load(Ordering::Acquire) {
                            3 | 5 => String::new(),
                            4 => format!("W/{}", etag.as_deref().expect("etag")),
                            _ => etag.clone().expect("etag"),
                        };
                        let body = format!(
                            "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{path}</d:href><d:propstat><d:prop><d:getetag>{value}</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"
                        );
                        (207, body.into_bytes())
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
                    etag.and_then(|value| match mode.load(Ordering::Acquire) {
                        0 => Some(format!("ETag: {value}\r\n")),
                        5 if method == "GET" => Some(format!("ETag: {value}\r\n")),
                        1 | 4 => Some(format!("ETag: W/{value}\r\n")),
                        _ => None,
                    })
                    .unwrap_or_default()
                } else {
                    String::new()
                };
                let retry = if status == 429 {
                    "Retry-After: 120\r\n"
                } else {
                    ""
                };
                socket.write_all(format!("HTTP/1.1 {status} Fixture\r\n{retry}Content-Length: {}\r\n{etag}Connection: close\r\n\r\n", body.len()).as_bytes()).await.expect("header");
                socket.write_all(&body).await.expect("response");
            }
        });
        Self {
            base,
            stop,
            task,
            fail_get,
            throttle,
            etag_mode,
            race_validation,
            fail_manifest_publish,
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
async fn cloud_sync_dav_property_validators_support_create_update_download_and_rename() {
    for mode in [1, 2, 5] {
        let dir = tempfile::tempdir().expect("fixture");
        let a = service(&dir.path().join("a"));
        let b = service(&dir.path().join("b"));
        let server = Server::start().await;
        server.etag_mode.store(mode, Ordering::Release);
        let document = create(&a, "兼容.txt", CloudDocumentKind::Text, None).await;
        let document = save(&a, &document, "first").await;
        exchange(&a, server.dav())
            .await
            .expect("create via guarded MOVE");
        exchange(&b, server.dav())
            .await
            .expect("second device download");
        assert_eq!(
            b.read(document.meta.id.clone())
                .await
                .expect("read")
                .content,
            "first"
        );
        let document = save(&a, &document, "second").await;
        exchange(&a, server.dav())
            .await
            .expect("guarded update and manifest");
        exchange(&b, server.dav()).await.expect("receive update");
        assert_eq!(
            b.read(document.meta.id.clone())
                .await
                .expect("read")
                .content,
            "second"
        );
        a.change(ChangeCloudDocumentRequest {
            id: document.meta.id.clone(),
            expected_revision: document.meta.revision.clone(),
            change: CloudDocumentChange::Rename("重命名.txt".into()),
        })
        .await
        .expect("rename");
        exchange(&a, server.dav())
            .await
            .expect("guarded old path deletion");
        let mut dav = server.dav();
        let old = dav.path_url(&["兼容.txt".into()], false).expect("old path");
        assert_eq!(
            dav.request(Method::GET, old, None, None, 65536)
                .await
                .expect("old deleted")
                .0,
            404
        );
        let new = dav
            .path_url(&["重命名.txt".into()], false)
            .expect("new path");
        assert_eq!(
            dav.request(Method::GET, new.clone(), None, None, 65536)
                .await
                .expect("renamed bytes")
                .1,
            b"second"
        );
        let (status, bytes, etag) = dav
            .request_details(
                Method::HEAD,
                new,
                None,
                65536,
                reqwest::header::HeaderMap::new(),
            )
            .await
            .expect("HEAD validator for expired-stage cleanup");
        assert_eq!(status, 200);
        assert!(bytes.is_empty());
        assert!(etag.is_some());
        a.shutdown();
        b.shutdown();
        a.wait_for_shutdown().await;
        b.wait_for_shutdown().await;
        server.close().await;
    }
}

#[tokio::test]
async fn cloud_sync_dav_property_validation_rejects_concurrent_content_changes() {
    for race_kind in [1, 2] {
        let server = Server::start().await;
        let mut dav = server.dav();
        let url = dav.path_url(&["race.txt".into()], false).expect("path");
        dav.request(
            Method::PUT,
            url.clone(),
            Some(b"original".to_vec()),
            None,
            65536,
        )
        .await
        .expect("fixture");
        server.etag_mode.store(2, Ordering::Release);
        let requests = dav.requests;
        dav.request(Method::GET, url.clone(), None, None, 65536)
            .await
            .expect("plain read needs no validator lookup");
        assert_eq!(dav.requests, requests + 1);
        server.race_validation.store(race_kind, Ordering::Release);
        let error = dav
            .request_details(
                Method::GET,
                url.clone(),
                None,
                65536,
                reqwest::header::HeaderMap::new(),
            )
            .await
            .expect_err("must reject stale observation");
        assert!(error.code.ends_with("sync_modified"));
        assert_eq!(
            dav.request(Method::GET, url, None, None, 65536)
                .await
                .expect("concurrent bytes preserved")
                .1,
            b"concurrent edit"
        );
        server.close().await;
    }
}

#[tokio::test]
async fn cloud_sync_without_strong_validators_still_preserves_existing_remote_content() {
    for mode in [3, 4] {
        let dir = tempfile::tempdir().expect("fixture");
        let service = service(dir.path());
        let server = Server::start().await;
        server.etag_mode.store(mode, Ordering::Release);
        let document = create(&service, "protected.txt", CloudDocumentKind::Text, None).await;
        let document = save(&service, &document, "published").await;
        exchange(&service, server.dav())
            .await
            .expect("initial publication");
        save(&service, &document, "local change").await;
        server.etag_mode.store(mode, Ordering::Release);
        let error = exchange(&service, server.dav())
            .await
            .err()
            .expect("no unconditional overwrite");
        assert!(error.code.ends_with("sync_protocol"));
        let mut dav = server.dav();
        let url = dav
            .path_url(&["protected.txt".into()], false)
            .expect("path");
        assert_eq!(
            dav.request(Method::GET, url, None, None, 65536)
                .await
                .expect("remote retained")
                .1,
            b"published"
        );
        assert_eq!(
            service
                .read(document.meta.id)
                .await
                .expect("local retained")
                .content,
            "local change"
        );
        let target = dav
            .path_url(&["not-published.txt".into()], false)
            .expect("target");
        projection::create_file(&mut dav, target.clone(), b"stage".to_vec())
            .await
            .expect("owned staging needs no validator to create a new target");
        assert_eq!(
            dav.request(Method::GET, target.clone(), None, None, 65536)
                .await
                .expect("created bytes")
                .1,
            b"stage"
        );
        let error =
            projection::create_file(&mut dav, target.clone(), b"must not overwrite".to_vec())
                .await
                .expect_err("Overwrite:F must preserve an existing destination");
        assert!(error.code.ends_with("sync_modified"));
        assert_eq!(
            dav.request(Method::GET, target, None, None, 65536)
                .await
                .expect("preserved")
                .1,
            b"stage"
        );
        assert_eq!(
            dav.staged, 0,
            "failed MOVE releases its owned staging resource"
        );
        service.shutdown();
        service.wait_for_shutdown().await;
        server.close().await;
    }
}

#[tokio::test]
async fn cloud_sync_partial_projection_retry_recovers_its_previous_revision() {
    use crate::modules::quick_drafts::domain::QuickDraftEncoding;
    for encoding in [QuickDraftEncoding::Utf8, QuickDraftEncoding::Utf8Bom] {
        for raced in [false, true] {
            let dir = tempfile::tempdir().expect("fixture");
            let service = service(dir.path());
            let server = Server::start().await;
            create(
                &service,
                "already-tracked.txt",
                CloudDocumentKind::Text,
                None,
            )
            .await;
            exchange(&service, server.dav())
                .await
                .expect("initial manifest");
            let document = service
                .run(None, move |files| {
                    files.create_payload(
                        CreateCloudDocumentRequest {
                            parent_id: None,
                            name: "interrupted.txt".into(),
                            kind: CloudDocumentKind::Text,
                        },
                        Some(("".into(), encoding)),
                    )
                })
                .await
                .expect("create encoded document");
            let document = save(&service, &document, "uploaded before manifest failure").await;
            server.fail_manifest_publish.store(true, Ordering::Release);
            assert!(exchange(&service, server.dav()).await.is_err());
            save(&service, &document, "edited after interrupted sync").await;
            if raced {
                server.race_validation.store(3, Ordering::Release);
            }
            let resumed = exchange(&service, server.dav()).await;
            if raced {
                assert!(
                    resumed
                        .err()
                        .expect("must retain write precondition")
                        .code
                        .ends_with("sync_modified")
                );
            } else {
                resumed.expect("resume own partially published file");
            }
            let mut dav = server.dav();
            let url = dav
                .path_url(&["interrupted.txt".into()], false)
                .expect("path");
            assert_eq!(
                dav.request(Method::GET, url, None, None, 65536)
                    .await
                    .expect("published")
                    .1,
                if raced {
                    b"concurrent edit".to_vec()
                } else {
                    crate::modules::quick_drafts::service::encode_text(
                        "edited after interrupted sync",
                        encoding,
                    )
                }
            );
            service.shutdown();
            service.wait_for_shutdown().await;
            server.close().await;
        }
    }
}

#[tokio::test]
async fn cloud_sync_does_not_adopt_an_unpublished_local_history_match() {
    let dir = tempfile::tempdir().expect("fixture");
    let service = service(dir.path());
    let server = Server::start().await;
    let document = create(&service, "foreign.txt", CloudDocumentKind::Text, None).await;
    let document = save(&service, &document, "matching local history only").await;
    save(&service, &document, "local current content").await;
    let mut dav = server.dav();
    let target = dav.path_url(&["foreign.txt".into()], false).expect("path");
    dav.request(
        Method::PUT,
        target.clone(),
        Some(b"matching local history only".to_vec()),
        None,
        65536,
    )
    .await
    .expect("external file");
    let error = exchange(&service, server.dav())
        .await
        .err()
        .expect("unverified history is not an ownership receipt");
    assert!(error.code.ends_with("sync_path_conflict"));
    assert_eq!(
        dav.request(Method::GET, target, None, None, 65536)
            .await
            .expect("preserved")
            .1,
        b"matching local history only"
    );
    service.shutdown();
    service.wait_for_shutdown().await;
    server.close().await;
}

#[tokio::test]
async fn cloud_sync_does_not_adopt_another_documents_verified_history() {
    let dir = tempfile::tempdir().expect("fixture");
    let service = service(dir.path());
    let server = Server::start().await;
    let first = create(&service, "tracked.txt", CloudDocumentKind::Text, None).await;
    save(&service, &first, "another document's bytes").await;
    exchange(&service, server.dav())
        .await
        .expect("verified other document");
    let candidate = create(&service, "foreign.txt", CloudDocumentKind::Text, None).await;
    save(&service, &candidate, "local content").await;
    let mut dav = server.dav();
    let target = dav.path_url(&["foreign.txt".into()], false).expect("path");
    dav.request(
        Method::PUT,
        target.clone(),
        Some(b"another document's bytes".to_vec()),
        None,
        65536,
    )
    .await
    .expect("external file");
    let error = exchange(&service, server.dav())
        .await
        .err()
        .expect("different document must remain protected");
    assert!(error.code.ends_with("sync_path_conflict"));
    assert_eq!(
        dav.request(Method::GET, target, None, None, 65536)
            .await
            .expect("preserved")
            .1,
        b"another document's bytes"
    );
    service.shutdown();
    service.wait_for_shutdown().await;
    server.close().await;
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
    for mode in [2, 3, 5] {
        let directory = tempfile::tempdir().expect("fixture");
        let service = service(directory.path());
        let server = Server::start().await;
        server.etag_mode.store(mode, Ordering::Release);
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

/// Explicitly authorized read-only inspection; never runs in the default suite.
/// Uses the existing client/pacer and DPAPI; prints no tokens, paths or bodies.
#[cfg(windows)]
#[tokio::test]
#[ignore = "requires explicit permission for read-only access to the configured account"]
async fn cloud_sync_readonly_live_diagnostic() {
    assert_eq!(
        std::env::var("TOOLBOX_CLOUD_READONLY_DIAGNOSTIC").as_deref(),
        Ok("1")
    );
    let root = std::path::PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA"))
        .join("com.toolsdesktop.app");
    assert!(
        root.join("cloud-sync.json").is_file(),
        "existing application configuration required"
    );
    let credential_root = root.clone();
    let (settings, password) = tokio::task::spawn_blocking(move || {
        crate::infrastructure::cloud_sync_settings::credentials(
            &credential_root,
            None,
            &crate::infrastructure::protection::UserDataProtector,
        )
    })
    .await
    .expect("credential worker")
    .expect("existing protected credentials");
    let owner = CloudDocumentService::new(
        &root,
        Arc::new(tokio::sync::Semaphore::new(4)),
        TaskRegistry::default(),
    );
    let mut dav = Dav::new(
        settings,
        password,
        CancellationToken::new(),
        CancellationToken::new(),
    )
    .expect("configured client")
    .paced(owner.clone());
    dav.operation_deadline = Instant::now() + Duration::from_secs(90);
    let metadata = dav
        .path_url(&[METADATA_FOLDER.into()], true)
        .expect("metadata path");
    let (status, bytes) = dav
        .request(
            Method::from_bytes(b"PROPFIND").expect("method"),
            metadata.clone(),
            None,
            Some("1"),
            2 * 1024 * 1024,
        )
        .await
        .expect("read-only metadata listing");
    assert_eq!(status, 207, "metadata status");
    let mut reader = quick_xml::Reader::from_reader(bytes.as_slice());
    let mut stage = None;
    let mut expired_stages = 0;
    let mut revision = None;
    loop {
        match reader.read_event().expect("listing XML") {
            quick_xml::events::Event::Start(event) if event.local_name().as_ref() == b"href" => {
                let text = reader.read_text(event.name()).expect("href");
                let text = text.decode().expect("encoding");
                let text = quick_xml::escape::unescape(&text).expect("XML encoding");
                let name = text.rsplit('/').next().unwrap_or_default();
                let expired = name
                    .strip_prefix("stage-")
                    .and_then(|name| name.split_once('-'))
                    .and_then(|(timestamp, _)| timestamp.parse::<i64>().ok())
                    .is_some_and(|timestamp| {
                        chrono::Utc::now().timestamp().saturating_sub(timestamp) >= 300
                    });
                if expired {
                    expired_stages += 1;
                }
                if name.starts_with("stage-")
                    && name.ends_with(".tmp")
                    && (stage.is_none() || expired_stages == 1 && expired)
                {
                    if let Ok(url) = dav.path_url(&[METADATA_FOLDER.into(), name.to_owned()], false)
                    {
                        stage = Some(url);
                    }
                }
                if RemoteRevision::parse(name).is_ok() && revision.is_none() {
                    revision = Some(dav.file_url(name).expect("revision path"));
                }
            }
            quick_xml::events::Event::DocType(_) => panic!("DTD rejected"),
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }
    eprintln!("CLOUD_READONLY_LIST expiredStages={expired_stages}");
    let manifest = dav
        .path_url(&[METADATA_FOLDER.into(), "files.json".into()], false)
        .expect("manifest path");
    let mut resources = std::collections::VecDeque::from([
        ("manifest", Some(manifest)),
        ("staging", stage),
        ("revision", revision),
    ]);
    while let Some((label, url)) = resources.pop_front() {
        if dav.requests > 11 {
            break;
        }
        let Some(url) = url else {
            eprintln!("CLOUD_READONLY_RESOURCE kind={label} exists=false");
            continue;
        };
        eprintln!("CLOUD_READONLY_RESOURCE kind={label}");
        let (status, _, etag) = dav
            .request_raw(
                Method::HEAD,
                url.clone(),
                None,
                MAX_ENVELOPE,
                reqwest::header::HeaderMap::new(),
            )
            .await
            .expect("read-only HEAD");
        eprintln!(
            "CLOUD_READONLY_HEAD kind={label} status={} usableValidator={}",
            status.as_u16(),
            etag.is_some()
        );
        let (status, bytes, _) = dav
            .request_details(
                Method::GET,
                url.clone(),
                None,
                MAX_ENVELOPE,
                reqwest::header::HeaderMap::new(),
            )
            .await
            .expect("read-only version inspection");
        eprintln!(
            "CLOUD_READONLY_RESOURCE kind={label} status={}",
            status.as_u16()
        );
        if label == "manifest" && status == StatusCode::OK {
            let manifest: serde_json::Value =
                serde_json::from_slice(&bytes).expect("existing manifest");
            if let Some(entry) = manifest
                .get("entries")
                .and_then(|entries| entries.as_array())
                .and_then(|entries| {
                    entries.iter().find(|entry| {
                        entry
                            .get("meta")
                            .and_then(|meta| meta.get("kind"))
                            .and_then(|kind| kind.as_str())
                            != Some("folder")
                    })
                })
                && let Some(path) = entry.get("path").and_then(|path| path.as_array())
                && path.len() <= MAX_DEPTH
                && let Some(path) = path
                    .iter()
                    .map(|part| part.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                && let Ok(url) = dav.path_url(&path, false)
            {
                resources.push_back(("published", Some(url)));
            }
        }
        if status == StatusCode::OK {
            let mut headers = reqwest::header::HeaderMap::new();
            headers.insert("Depth", reqwest::header::HeaderValue::from_static("0"));
            headers.insert(
                "Content-Type",
                reqwest::header::HeaderValue::from_static("application/xml; charset=utf-8"),
            );
            let (status, properties, _) = dav.request_raw(
                Method::from_bytes(b"PROPFIND").expect("method"), url, Some(br#"<d:propfind xmlns:d="DAV:"><d:prop><d:getetag/><d:supportedlock/></d:prop></d:propfind>"#.to_vec()), 64 * 1024, headers,
            ).await.expect("read-only properties");
            let mut properties_reader = quick_xml::Reader::from_reader(properties.as_slice());
            let mut marker_kind = "absent";
            let mut exclusive = false;
            let mut write = false;
            loop {
                match properties_reader.read_event().expect("properties XML") {
                    quick_xml::events::Event::Start(event)
                        if event.local_name().as_ref() == b"getetag" =>
                    {
                        let text = properties_reader.read_text(event.name()).expect("property");
                        let text = text.decode().expect("encoding");
                        let text = quick_xml::escape::unescape(&text).expect("entity");
                        marker_kind = if text.starts_with("W/") {
                            "weak"
                        } else if validators::strong_etag(&text).is_some() {
                            "strong"
                        } else {
                            "unsupported"
                        };
                    }
                    quick_xml::events::Event::Empty(event)
                    | quick_xml::events::Event::Start(event) => {
                        exclusive |= event.local_name().as_ref() == b"exclusive";
                        write |= event.local_name().as_ref() == b"write";
                    }
                    quick_xml::events::Event::DocType(_) => panic!("DTD rejected"),
                    quick_xml::events::Event::Eof => break,
                    _ => {}
                }
            }
            eprintln!(
                "CLOUD_READONLY_PROPERTY kind={label} status={} etagKind={marker_kind} exclusiveWriteLockAdvertised={}",
                status.as_u16(),
                exclusive && write
            );
        }
    }
    assert!(dav.requests <= 16);
    eprintln!("CLOUD_READONLY_DONE requests={}", dav.requests);
    owner.shutdown();
    owner.wait_for_shutdown().await;
}

/// The separate write fixture is never invoked by the read-only diagnostic.
#[cfg(windows)]
#[tokio::test]
#[ignore = "requires explicit permission for read-only access to the configured account"]
async fn cloud_sync_readonly_path_conflict_diagnostic() {
    assert_eq!(
        std::env::var("TOOLBOX_CLOUD_READONLY_DIAGNOSTIC").as_deref(),
        Ok("1")
    );
    let root = std::path::PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA"))
        .join("com.toolsdesktop.app");
    let credential_root = root.clone();
    let (settings, password) = tokio::task::spawn_blocking(move || {
        crate::infrastructure::cloud_sync_settings::credentials(
            &credential_root,
            None,
            &crate::infrastructure::protection::UserDataProtector,
        )
    })
    .await
    .expect("credential worker")
    .expect("existing protected credentials");
    let location = root.join("cloud-library.json");
    let library = if location.is_file() {
        let file = std::fs::File::open(location).expect("library location");
        use std::io::Read;
        let mut bytes = Vec::new();
        file.take(16385)
            .read_to_end(&mut bytes)
            .expect("read location");
        assert!(bytes.len() <= 16384);
        let value: serde_json::Value = serde_json::from_slice(&bytes).expect("location JSON");
        std::path::PathBuf::from(
            value
                .get("root")
                .and_then(|root| root.as_str())
                .expect("selected library"),
        )
    } else {
        root.join("cloud-documents")
    };
    let owner = CloudDocumentService::new(
        &root,
        Arc::new(tokio::sync::Semaphore::new(4)),
        TaskRegistry::default(),
    );
    let mut dav = Dav::new(
        settings,
        password,
        CancellationToken::new(),
        CancellationToken::new(),
    )
    .expect("client")
    .paced(owner.clone());
    dav.operation_deadline = Instant::now() + Duration::from_secs(90);
    projection::inspect_path_conflicts(&mut dav, &library)
        .await
        .expect("read-only conflict inspection");
    assert!(dav.requests <= 8);
    owner.shutdown();
    owner.wait_for_shutdown().await;
}

/// The separate write fixture is never invoked by the read-only diagnostic.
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
async fn cloud_resume_is_library_scoped_and_does_not_record_a_visit() {
    let dir = tempfile::tempdir().expect("fixture");
    let service = service(dir.path());
    let library = service.library().await.expect("library");
    let doc = create(&service, "resume.md", CloudDocumentKind::Markdown, None).await;
    let request = CloudListRequest {
        all_documents: true,
        kind: None,
        parent_id: None,
        search: String::new(),
        deleted: false,
        offset: 0,
        pinned_only: false,
        expanded_ids: None,
        reveal_id: None,
        folders_only: false,
    };
    let before = service.list(request.clone()).await.expect("before");
    assert!(
        service
            .resolve_view(uuid::Uuid::new_v4().to_string(), doc.meta.id.clone())
            .await
            .is_err()
    );
    let resumed = service
        .resolve_view(library.id, doc.meta.id.clone())
        .await
        .expect("resume");
    assert_eq!(resumed.meta.revision, doc.meta.revision);
    let after = service.list(request).await.expect("after");
    assert_eq!(
        before
            .activity
            .get(&doc.meta.id)
            .and_then(|row| row.last_accessed_at.as_ref()),
        after
            .activity
            .get(&doc.meta.id)
            .and_then(|row| row.last_accessed_at.as_ref())
    );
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

#[tokio::test]
async fn cloud_sync_continues_across_request_and_transfer_batches() {
    let server = Server::start().await;
    let mut dav = server.dav();
    let url = dav.base.clone();
    dav.batch_requests = BATCH_REQUESTS;
    dav.request(Method::GET, url.clone(), None, None, 65536)
        .await
        .expect("next request batch");
    assert_eq!(dav.batch, 2);
    assert_eq!(dav.batch_requests, 1);
    dav.transferred = BATCH_TRANSFER - 65535;
    dav.request(Method::GET, url, None, None, 65536)
        .await
        .expect("next byte batch");
    assert_eq!(dav.batch, 3);
    assert_eq!(dav.requests, 2);
    assert!(dav.transferred < BATCH_TRANSFER);
    server.close().await;
}

#[tokio::test]
async fn cloud_sync_rate_wait_is_cancelled_before_network_send() {
    let dir = tempfile::tempdir().expect("fixture");
    let service = service(dir.path());
    let server = Server::start().await;
    let mut dav = server.dav().paced(service.clone());
    let scope = dav.rate_scope();
    crate::infrastructure::cloud_sync_rate_limit::reserve(
        dir.path(),
        &scope,
        chrono::Utc::now().timestamp_millis(),
    )
    .expect("previous request");
    let cancel = dav.cancel.clone();
    let cancellation = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel.cancel();
    });
    let url = dav.base.clone();
    assert_eq!(
        dav.request(Method::GET, url, None, None, 65536)
            .await
            .expect_err("cancel wait")
            .code,
        "cloud_document.cancelled"
    );
    assert_eq!(dav.requests, 0);
    assert!(
        !dir.path().join("cloud-documents").exists(),
        "pacing must not open the document library"
    );
    cancellation.await.expect("cancelled");
    service.shutdown();
    service.wait_for_shutdown().await;
    server.close().await;
}

#[tokio::test]
async fn cloud_sync_remote_retry_after_blocks_following_jobs_without_sending() {
    let dir = tempfile::tempdir().expect("fixture");
    let service = service(dir.path());
    let server = Server::start().await;
    server.throttle.store(true, Ordering::Release);
    let mut dav = server.dav().paced(service.clone());
    let url = dav.base.clone();
    assert_eq!(
        dav.request(Method::GET, url, None, None, 65536)
            .await
            .expect_err("remote throttle")
            .code,
        "cloud_document.sync_rate_limit"
    );
    let state: serde_json::Value = serde_json::from_slice(
        &std::fs::read(dir.path().join("cloud-sync-rate-limit.json")).expect("persistent cooldown"),
    )
    .expect("json");
    assert!(
        state["cooldownUntilMs"].as_i64().expect("time")
            >= chrono::Utc::now().timestamp_millis() + 119_000
    );
    let mut next = server.dav().paced(service.clone());
    let url = next.base.clone();
    assert_eq!(
        next.request(Method::GET, url, None, None, 65536)
            .await
            .expect_err("next job cools")
            .code,
        "cloud_document.sync_rate_limit"
    );
    assert_eq!(next.requests, 0);
    assert_eq!(
        expected(StatusCode::INSUFFICIENT_STORAGE, &[200], "quota")
            .expect_err("monthly quota")
            .code,
        "cloud_document.sync_quota"
    );
    service.shutdown();
    service.wait_for_shutdown().await;
    server.close().await;
}
