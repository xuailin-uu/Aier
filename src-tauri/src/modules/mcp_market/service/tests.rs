use super::*;
use crate::infrastructure::protection::TestDataProtector;
use serde_json::json;
use std::collections::VecDeque;

#[cfg(windows)]
mod live;

enum Step {
    Credentials(MarketCredentials),
    Token(MarketAccessToken),
    Reply(serde_json::Value),
    Failure(AppErrorDto),
    WaitForCancel,
}

#[derive(Debug, PartialEq)]
enum Call {
    Register,
    AccessToken,
    Get {
        path: Vec<String>,
        query: Vec<(String, String)>,
    },
}

struct FakeTransport {
    cache_directory: tempfile::TempDir,
    steps: Mutex<VecDeque<Step>>,
    calls: Mutex<Vec<Call>>,
    started: tokio::sync::Notify,
}

impl FakeTransport {
    fn next(&self, call: Call) -> Step {
        self.calls.lock().push(call);
        let step = self.steps.lock().pop_front().expect("expected HTTP call");
        self.started.notify_one();
        step
    }
}

impl MarketTransport for FakeTransport {
    fn register<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> TransportFuture<'a, MarketCredentials> {
        Box::pin(async move {
            match self.next(Call::Register) {
                Step::Credentials(credentials) => Ok(credentials),
                Step::Failure(error) => Err(error),
                Step::WaitForCancel => {
                    cancellation.cancelled().await;
                    Err(cancelled())
                }
                _ => panic!("expected registration step"),
            }
        })
    }

    fn access_token<'a>(
        &'a self,
        _credentials: &'a MarketCredentials,
        cancellation: &'a CancellationToken,
    ) -> TransportFuture<'a, MarketAccessToken> {
        Box::pin(async move {
            match self.next(Call::AccessToken) {
                Step::Token(token) => Ok(token),
                Step::Failure(error) => Err(error),
                Step::WaitForCancel => {
                    cancellation.cancelled().await;
                    Err(cancelled())
                }
                _ => panic!("expected token step"),
            }
        })
    }

    fn get_json<'a>(
        &'a self,
        path_segments: &'a [&'a str],
        query: &'a [(String, String)],
        access_token: Option<&'a str>,
        cancellation: &'a CancellationToken,
    ) -> TransportFuture<'a, serde_json::Value> {
        Box::pin(async move {
            assert_eq!(access_token.is_some(), path_segments.len() == 2);
            match self.next(Call::Get {
                path: path_segments
                    .iter()
                    .map(|value| (*value).to_owned())
                    .collect(),
                query: query.to_vec(),
            }) {
                Step::Reply(value) => Ok(value),
                Step::Failure(error) => Err(error),
                Step::WaitForCancel => {
                    cancellation.cancelled().await;
                    Err(cancelled())
                }
                _ => panic!("expected JSON step"),
            }
        })
    }
}

fn reply(data: serde_json::Value) -> Step {
    Step::Reply(data)
}

fn registration() -> Step {
    Step::Credentials(MarketCredentials {
        client_id: "test-id".into(),
        client_secret: "test-only-secret".into(),
    })
}

fn token() -> Step {
    Step::Token(MarketAccessToken {
        access_token: "test-access-token".into(),
        expires_in: 3600,
    })
}

fn failure(kind: &str) -> Step {
    Step::Failure(market_error(kind))
}
fn service(steps: Vec<Step>) -> (McpMarketService, Arc<FakeTransport>) {
    let fake = Arc::new(FakeTransport {
        cache_directory: tempfile::tempdir().expect("cache directory"),
        steps: Mutex::new(steps.into()),
        calls: Mutex::new(vec![]),
        started: tokio::sync::Notify::new(),
    });
    let service = McpMarketService {
        inner: Arc::new(Inner {
            operations: Mutex::new(Operations {
                closing: false,
                active: HashMap::new(),
                cancelled_owners: HashMap::new(),
            }),
            registry: TaskRegistry::default(),
            authentication: tokio::sync::Mutex::new(()),
            transport: fake.clone(),
            protector: Arc::new(TestDataProtector),
            encrypted_credentials: Mutex::new(None),
            access_token: Mutex::new(None),
            blocking_slots: Arc::new(Semaphore::new(4)),
            category_cache: McpMarketCacheRepository::new(fake.cache_directory.path()),
            icons: Mutex::default(),
            icon_slots: Semaphore::new(2),
            category_counts: tokio::sync::Mutex::default(),
        }),
    };
    (service, fake)
}
fn request() -> McpMarketSearchRequest {
    McpMarketSearchRequest {
        owner_id: uuid::Uuid::new_v4().to_string(),
        category: None,
        q: None,
        page: 1,
        page_size: 20,
        sort: Some(McpMarketSort::InstallCount),
        order: Some(McpMarketSortOrder::Desc),
    }
}
fn item(id: &str) -> serde_json::Value {
    json!({"identifier":id,"name":id,"description":"Description","category":"developer","connectionType":"hybrid","ratingAverage":4.5,"installCount":12})
}
fn page(number: u32, items: Vec<serde_json::Value>) -> serde_json::Value {
    json!({"items":items,"categories":["developer", "Health & Wellness"],"currentPage":number,"pageSize":40,"totalPages":2,"totalCount":41})
}

fn search_page(number: u32) -> serde_json::Value {
    json!({"items":[item(&format!("item-{number}"))],"categories":["developer"],"currentPage":number,"pageSize":20,"totalPages":2,"totalCount":21})
}

fn category_counts_request() -> McpMarketCategoryCountsRequest {
    McpMarketCategoryCountsRequest {
        owner_id: uuid::Uuid::new_v4().to_string(),
        source_total_count: 12,
        categories: vec!["developer".into()],
    }
}

#[tokio::test]
async fn preauthentication_reuses_credentials_and_token_for_later_searches() {
    let (service, http) = service(vec![registration(), token(), reply(search_page(1))]);
    service
        .authenticate(&uuid::Uuid::new_v4().to_string())
        .await
        .expect("preauthenticate");
    service
        .authenticate(&uuid::Uuid::new_v4().to_string())
        .await
        .expect("reuse authentication");
    service.search(request()).await.expect("warm search");
    assert_eq!(
        http.calls.lock().len(),
        3,
        "one registration and one token, then the list request"
    );
    assert!(service.inner.operations.lock().active.is_empty());
}

#[tokio::test]
async fn preauthentication_and_search_share_single_flight_registration() {
    let (service, http) = service(vec![registration(), token(), reply(search_page(1))]);
    let owner = uuid::Uuid::new_v4().to_string();
    let (authentication, search) =
        tokio::join!(service.authenticate(&owner), service.search(request()));
    authentication.expect("preauthenticate");
    search.expect("search");
    assert_eq!(http.calls.lock().len(), 3);
}

fn category_count_page() -> serde_json::Value {
    json!({"items": [item("one")], "categories": ["developer"],
        "currentPage": 1, "pageSize": 1, "totalCount": 12, "totalPages": 12})
}

#[tokio::test]
async fn category_counts_reuse_disk_after_restart_and_ignore_catalog_drift() {
    let (first, first_http) = service(vec![registration(), token(), reply(category_count_page())]);
    let counts = first
        .category_counts(category_counts_request())
        .await
        .expect("fill cache");
    assert_eq!(counts.counts[0].count, 12);
    assert_eq!(first_http.calls.lock().len(), 3);
    let (mut reopened, second_http) = service(vec![]);
    Arc::get_mut(&mut reopened.inner)
        .expect("unique service")
        .category_cache = first.inner.category_cache.clone();
    let mut changed = category_counts_request();
    changed.source_total_count = 999;
    changed.categories = vec!["weather".into()];
    let cached = reopened
        .category_counts(changed)
        .await
        .expect("read persisted snapshot");
    assert_eq!(cached.source_total_count, 12);
    assert_eq!(cached.counts[0].category, "developer");
    assert!(
        second_http.calls.lock().is_empty(),
        "cache hit must not authenticate or query HTTP"
    );
}

#[tokio::test]
async fn simultaneous_category_requests_fill_once() {
    let (service, http) = service(vec![registration(), token(), reply(category_count_page())]);
    let (first, second) = tokio::join!(
        service.category_counts(category_counts_request()),
        service.category_counts(category_counts_request()),
    );
    assert_eq!(first.expect("first count").counts[0].count, 12);
    assert_eq!(second.expect("second count").counts[0].count, 12);
    assert_eq!(
        http.calls.lock().len(),
        3,
        "single registration, token and list request"
    );
    assert!(service.inner.operations.lock().active.is_empty());
}

#[tokio::test]
async fn cancelling_category_fill_does_not_persist_partial_counts() {
    let (service, http) = service(vec![
        registration(),
        token(),
        reply(category_count_page()),
        Step::WaitForCancel,
    ]);
    let mut request = category_counts_request();
    request.categories.push("weather".into());
    let owner = request.owner_id.clone();
    let (result, ()) = tokio::join!(service.category_counts(request), async {
        loop {
            let notified = http.started.notified();
            if http.calls.lock().len() == 4 {
                break;
            }
            notified.await;
        }
        service.cancel(&owner).await.expect("cancel cache fill");
    });
    assert_eq!(result.expect_err("cancelled").code, "mcp_market.cancelled");
    assert!(
        service
            .inner
            .category_cache
            .load()
            .expect("cache read")
            .is_none()
    );
    assert!(service.inner.operations.lock().active.is_empty());
}

#[tokio::test]
async fn category_counts_resume_after_rate_limit_without_repeating_completed_requests() {
    let mut weather = category_count_page();
    weather["items"][0]["category"] = json!("weather");
    let (service, http) = service(vec![
        registration(),
        token(),
        reply(category_count_page()),
        failure("rate_limited"),
        reply(weather),
    ]);
    let mut request = category_counts_request();
    request.categories.push("weather".into());
    assert_eq!(
        service
            .category_counts(request.clone())
            .await
            .expect_err("429")
            .code,
        "mcp_market.rate_limited"
    );
    assert_eq!(http.calls.lock().len(), 4, "429 stops immediate retries");
    assert!(
        service
            .inner
            .category_cache
            .load()
            .expect("read cache")
            .is_none()
    );

    request.owner_id = uuid::Uuid::new_v4().to_string();
    let counts = service.category_counts(request).await.expect("resumed");
    assert_eq!(counts.counts.len(), 2);
    assert_eq!(counts.counts[1].category, "weather");
    assert_eq!(
        http.calls.lock().len(),
        5,
        "only the remaining category was requested"
    );
    assert_eq!(
        service
            .inner
            .category_cache
            .load()
            .expect("read cache")
            .expect("complete cache")
            .counts
            .len(),
        2
    );
}

#[tokio::test]
async fn invalid_category_count_requests_do_not_reach_http() {
    let (service, http) = service(vec![]);
    for categories in [
        vec![],
        vec!["developer".into(), "developer".into()],
        vec!["bad\nname".into()],
        (0..=MAX_CATEGORIES)
            .map(|index| format!("category-{index}"))
            .collect(),
    ] {
        let mut request = category_counts_request();
        request.categories = categories;
        assert!(service.category_counts(request).await.is_err());
    }
    assert!(http.calls.lock().is_empty());
}

// Explicitly opt in: exercises the production HTTP client, token cache and DTO validation.
// Only DPAPI is replaced on non-Windows hosts; no credentials or result bodies are printed.
#[tokio::test]
#[ignore = "requires live marketplace access"]
async fn live_market_search_through_rust_service() {
    let (mut service, _) = service(vec![]);
    let inner = Arc::get_mut(&mut service.inner).expect("unique service");
    inner.transport = Arc::new(McpMarketHttp::new().expect("HTTP client"));
    #[cfg(windows)]
    {
        inner.protector = Arc::new(UserDataProtector);
    }
    for keyword in [None, Some("playwright"), Some("github"), Some("数据库")] {
        let mut request = request();
        request.q = keyword.map(str::to_owned);
        let started = std::time::Instant::now();
        let result = service.search(request).await;
        match result {
            Ok(page) => eprintln!(
                "market query={keyword:?} elapsed_ms={} items={} total={}",
                started.elapsed().as_millis(),
                page.items.len(),
                page.total_count
            ),
            Err(error) => panic!(
                "market query={keyword:?} elapsed_ms={} code={}",
                started.elapsed().as_millis(),
                error.code
            ),
        }
    }
    service.shutdown();
    service.wait_for_shutdown().await;
}

#[tokio::test]
async fn full_fetch_reads_pages_sequentially_and_deduplicates_identifiers() {
    let (service, fake) = service(vec![
        registration(),
        token(),
        reply(page(1, vec![item("one"), item("duplicate")])),
        reply(page(2, vec![item("duplicate"), item("two")])),
    ]);
    let result = service.fetch_all(request()).await.expect("full collection");
    assert_eq!(
        result
            .items
            .iter()
            .map(|i| i.identifier.as_str())
            .collect::<Vec<_>>(),
        ["one", "duplicate", "two"]
    );
    assert_eq!(result.fetched_pages, 2);
    assert_eq!(result.source_total_count, 41);
    assert_eq!(result.categories, ["developer", "Health & Wellness"]);
    let calls = fake.calls.lock();
    assert_eq!(
        calls[2],
        Call::Get {
            path: vec!["v1".into(), "plugins".into()],
            query: vec![
                ("page".into(), "1".into()),
                ("pageSize".into(), "40".into()),
                ("locale".into(), "zh-CN".into()),
                ("sort".into(), "installCount".into()),
                ("order".into(), "desc".into()),
            ],
        }
    );
    assert_eq!(
        calls[3],
        Call::Get {
            path: vec!["v1".into(), "plugins".into()],
            query: vec![
                ("page".into(), "2".into()),
                ("pageSize".into(), "40".into()),
                ("locale".into(), "zh-CN".into()),
                ("sort".into(), "installCount".into()),
                ("order".into(), "desc".into()),
            ],
        }
    );
    assert!(service.inner.operations.lock().active.is_empty());
    let protected = service.inner.encrypted_credentials.lock();
    assert!(
        !protected
            .as_ref()
            .expect("protected credentials")
            .windows(16)
            .any(|s| s == b"test-only-secret")
    );
}

#[tokio::test]
async fn persistent_401_refreshes_once_and_never_becomes_empty_success() {
    let (service, fake) = service(vec![
        registration(),
        token(),
        failure("auth_required"),
        token(),
        failure("auth_required"),
    ]);
    let error = service.search(request()).await.expect_err("401 must fail");
    assert_eq!(error.code, "mcp_market.auth_required");
    assert!(error.retryable);
    assert_eq!(
        fake.calls
            .lock()
            .iter()
            .filter(|call| matches!(call, Call::AccessToken))
            .count(),
        2
    );
    assert_eq!(fake.calls.lock().len(), 5);
    assert!(service.inner.operations.lock().active.is_empty());
}

#[tokio::test]
async fn successful_pages_reuse_one_access_token() {
    let (service, fake) = service(vec![
        registration(),
        token(),
        reply(search_page(1)),
        reply(search_page(2)),
    ]);
    let mut first = request();
    service.search(first.clone()).await.expect("first page");
    first.owner_id = uuid::Uuid::new_v4().to_string();
    first.page = 2;
    service.search(first).await.expect("second page");

    let calls = fake.calls.lock();
    assert_eq!(
        calls
            .iter()
            .filter(|call| matches!(call, Call::Register))
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| matches!(call, Call::AccessToken))
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| matches!(call, Call::Get { .. }))
            .count(),
        2
    );
}

#[tokio::test]
async fn transient_failure_has_three_attempt_limit() {
    let (service, fake) = service(vec![
        registration(),
        token(),
        failure("unavailable"),
        failure("unavailable"),
        failure("unavailable"),
    ]);
    let error = service
        .search(request())
        .await
        .expect_err("network failure");
    assert_eq!(error.code, "mcp_market.unavailable");
    assert_eq!(fake.calls.lock().len(), 5);
}

#[tokio::test]
async fn stalled_search_returns_a_timeout_and_releases_ownership() {
    let (service, _) = service(vec![registration(), token(), Step::WaitForCancel]);
    let result = tokio::time::timeout(Duration::from_secs(25), service.search(request()))
        .await
        .expect("interactive deadline must finish the stalled search");
    assert_eq!(
        result.expect_err("timeout").code,
        "mcp_market.request_timeout"
    );
    assert!(service.inner.operations.lock().active.is_empty());
}

#[tokio::test]
async fn failed_later_page_discards_partial_collection() {
    let (service, _) = service(vec![
        registration(),
        token(),
        reply(page(1, vec![item("one")])),
        failure("forbidden"),
    ]);
    assert_eq!(
        service
            .fetch_all(request())
            .await
            .expect_err("partial collection is not success")
            .code,
        "mcp_market.forbidden"
    );
}

#[tokio::test]
async fn cancel_waits_for_operation_end_and_shutdown_rejects_new_work() {
    let (service, fake) = service(vec![registration(), token(), Step::WaitForCancel]);
    let req = request();
    let owner = req.owner_id.clone();
    let worker_service = service.clone();
    let worker = tokio::spawn(async move { worker_service.fetch_all(req).await });
    while fake.calls.lock().len() < 3 {
        fake.started.notified().await;
    }
    service.cancel(&owner).await.expect("wait for cancel");
    assert_eq!(
        worker.await.expect("worker").expect_err("cancelled").code,
        "mcp_market.cancelled"
    );
    assert!(service.inner.operations.lock().active.is_empty());
    service.cancel(&owner).await.expect("idempotent cancel");
    service.shutdown();
    service.wait_for_shutdown().await;
    assert_eq!(
        service.search(request()).await.expect_err("closed").code,
        "mcp_market.cancelled"
    );
}

#[test]
fn owner_uniqueness_and_admission_budget_are_enforced() {
    let (service, _) = service(vec![]);
    let owner = uuid::Uuid::new_v4().to_string();
    let first = service.start(&owner).expect("start");
    assert!(service.start(&owner).is_err());
    let others: Vec<_> = (0..3)
        .map(|_| {
            service
                .start(&uuid::Uuid::new_v4().to_string())
                .expect("slot")
        })
        .collect();
    assert!(service.start(&uuid::Uuid::new_v4().to_string()).is_err());
    assert!(service.start("untrusted-owner").is_err());
    drop(first);
    drop(others);
    assert!(service.inner.operations.lock().active.is_empty());
}

#[test]
fn collector_rejects_catalog_drift_and_budget_overflow() {
    let mut collector = Collector::default();
    let first: McpMarketPage = serde_json::from_value(page(1, vec![item("one")])).expect("page");
    collector.push(first.clone()).expect("first page");
    let mut changed = first.clone();
    changed.total_count += 1;
    assert_eq!(
        collector.push(changed).expect_err("drift").code,
        "mcp_market.catalog_changed"
    );
    let mut collector = Collector::default();
    let mut oversized = first;
    oversized.total_count = MAX_ITEMS as u32 + 1;
    assert_eq!(
        collector.push(oversized).expect_err("budget").code,
        "mcp_market.collection_limit"
    );
}

#[tokio::test]
async fn detail_uses_identifier_and_exports_bounded_capability_details() {
    let mut detail = item("one");
    detail["version"] = json!("1.0");
    detail["isClaimed"] = json!(false);
    detail["toolsCount"] = json!(1);
    detail["promptsCount"] = json!(1);
    detail["resourcesCount"] = json!(1);
    detail["deploymentOptions"] = json!([{
        "installationMethod": "npm",
        "connection": {"command": "untrusted"}
    }]);
    detail["versions"] = json!([{
        "version": "1.0",
        "isLatest": true,
        "isValidated": true,
        "createdAt": "2026-09-09T01:02:03Z",
        "releaseNotes": "unknown metadata stays outside IPC"
    }]);
    detail["tools"] = json!([{
        "name": "search",
        "description": "Search the web",
        "annotations": {"destructiveHint": false},
        "inputSchema": {
            "type": "object",
            "properties": {"query": {"type": "string"}},
            "required": ["query"]
        }
    }]);
    detail["prompts"] = json!([{
        "name": "research",
        "description": "Start a research task",
        "arguments": [{"name": "topic", "description": "Research topic", "required": true}]
    }]);
    detail["resources"] = json!([{
        "uri": "docs://getting-started",
        "name": "Getting started",
        "description": "Setup documentation",
        "mimeType": "text/markdown"
    }]);
    let (service, fake) = service(vec![reply(detail)]);
    let result = service
        .detail(McpMarketDetailRequest {
            owner_id: uuid::Uuid::new_v4().to_string(),
            identifier: "one".into(),
        })
        .await
        .expect("detail");
    assert_eq!(result.service.tools_count, Some(1));
    assert_eq!(result.service.prompts_count, Some(1));
    assert_eq!(result.service.resources_count, Some(1));
    assert_eq!(result.versions[0].version, "1.0");
    assert!(result.versions[0].is_latest);
    assert_eq!(result.tools[0].name, "search");
    assert_eq!(result.prompts[0].arguments[0].name, "topic");
    assert_eq!(result.resources[0].uri, "docs://getting-started");
    let serialized = serde_json::to_value(&result).expect("serialize detail");
    assert!(serialized.get("deploymentOptions").is_none());
    assert_eq!(serialized["versions"][0]["isLatest"], true);
    assert!(serialized["versions"][0].get("releaseNotes").is_none());
    assert_eq!(serialized["tools"][0]["inputSchema"]["type"], "object");
    assert!(serialized["tools"][0].get("annotations").is_none());
    assert_eq!(serialized["prompts"][0]["arguments"][0]["required"], true);
    assert_eq!(serialized["resources"][0]["mimeType"], "text/markdown");
    assert_eq!(
        fake.calls.lock()[0],
        Call::Get {
            path: vec!["v1".into(), "plugins".into(), "one".into()],
            query: vec![("locale".into(), "zh-CN".into())],
        }
    );
}

#[tokio::test]
async fn cancel_before_start_prevents_late_dispatch_and_tombstones_are_bounded() {
    let (service, fake) = service(vec![]);
    let req = request();
    service
        .cancel(&req.owner_id)
        .await
        .expect("cancel pending dispatch");
    assert_eq!(
        service
            .search(req)
            .await
            .expect_err("late request rejected")
            .code,
        "mcp_market.cancelled"
    );
    assert!(fake.calls.lock().is_empty());
    for _ in 0..100 {
        service
            .cancel(&uuid::Uuid::new_v4().to_string())
            .await
            .expect("bounded cancel");
    }
    assert_eq!(service.inner.operations.lock().cancelled_owners.len(), 64);
}

#[tokio::test]
async fn public_directory_roundtrips_without_auth_and_rejects_corrupt_versions() {
    let (first, transport) = service(vec![registration(), token(), reply(search_page(1))]);
    first.search(request()).await.expect("initial page");
    let (mut next, offline) = service(vec![]);
    Arc::get_mut(&mut next.inner).unwrap().category_cache = first.inner.category_cache.clone();
    let loaded = next.cached_page().await.unwrap().unwrap().0;
    assert_eq!(loaded.items[0].identifier, "item-1");
    assert!(offline.calls.lock().is_empty());
    let file = transport
        .cache_directory
        .path()
        .join("mcp-market/public-v1.json");
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    json["version"] = json!(2);
    std::fs::write(&file, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(next.cached_page().await.unwrap().is_none());
    json["version"] = json!(1);
    json["saved"] = json!(0);
    std::fs::write(&file, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(next.cached_page().await.unwrap().is_none());
    std::fs::write(&file, b"no JSON").unwrap();
    assert!(next.cached_page().await.unwrap().is_none());
}

#[tokio::test]
async fn searches_remain_private_and_icons_check_the_full_cache_key() {
    let (market, _transport) = service(vec![registration(), token(), reply(search_page(1))]);
    let mut filtered = request();
    filtered.q = Some("private-search".to_owned());
    market.search(filtered).await.expect("keyword page");
    assert!(market.cached_page().await.unwrap().is_none());
    let repository = &market.inner.category_cache;
    repository.save_icon(&[1; 32], b"local");
    assert_eq!(repository.read_icon(&[1; 32]).unwrap(), b"local");
    assert!(repository.read_icon(&[65; 32]).is_none());
    repository.save_icon(&[65; 32], &vec![0; 262145]);
    assert_eq!(repository.read_icon(&[1; 32]).unwrap(), b"local");
}
