//! Explicit Windows-only diagnostics for the same service and DTOs called by Tauri commands.
//! No mock transport, test protector, alternative HTTP stack or response cache is used.
use super::*;
use tracing::Instrument;

struct Matrix {
    service: McpMarketService,
    records: Vec<serde_json::Value>,
    failures: usize,
    consecutive_failures: usize,
}

impl Matrix {
    async fn search(
        &mut self,
        name: &str,
        category: Option<&str>,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> Option<McpMarketPage> {
        let request = McpMarketSearchRequest {
            owner_id: uuid::Uuid::new_v4().to_string(),
            category: category.map(str::to_owned),
            q: keyword.map(str::to_owned),
            page,
            page_size,
            sort: Some(McpMarketSort::InstallCount),
            order: Some(McpMarketSortOrder::Desc),
        };
        let started = std::time::Instant::now();
        let result = self
            .service
            .search(request)
            .instrument(tracing::info_span!("market_case", name))
            .await;
        let mut record = json!({
            "name": name,
            "command": "search_mcp_market",
            "request": {"category": category, "q": keyword, "page": page, "pageSize": page_size},
            "elapsedMs": started.elapsed().as_millis() as u64,
        });
        let page = match result {
            Ok(page) => {
                record["status"] = json!("passed");
                record["items"] = json!(page.items.len());
                record["totalCount"] = json!(page.total_count);
                record["totalPages"] = json!(page.total_pages);
                self.consecutive_failures = 0;
                Some(page)
            }
            Err(error) => {
                record["status"] = json!("failed");
                record["errorCode"] = json!(error.code);
                self.failures += 1;
                self.consecutive_failures += 1;
                None
            }
        };
        eprintln!("MCP_MATRIX_CASE {record}");
        self.records.push(record);
        page
    }

    async fn detail(&mut self, name: &str, identifier: &str) {
        let started = std::time::Instant::now();
        let result = self
            .service
            .detail(McpMarketDetailRequest {
                owner_id: uuid::Uuid::new_v4().to_string(),
                identifier: identifier.to_owned(),
            })
            .instrument(tracing::info_span!("market_case", name))
            .await;
        let mut record = json!({
            "name": name,
            "command": "view_mcp_market_service",
            "identifier": identifier,
            "elapsedMs": started.elapsed().as_millis() as u64,
        });
        match result {
            Ok(_) => record["status"] = json!("passed"),
            Err(error) => {
                record["status"] = json!("failed");
                record["errorCode"] = json!(error.code);
                self.failures += 1;
            }
        }
        eprintln!("MCP_MATRIX_CASE {record}");
        self.records.push(record);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Windows live marketplace matrix; run only when explicitly requested"]
async fn live_market_interface_matrix() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("mcp_market::performance=info")
        .with_ansi(false)
        .with_writer(std::io::stderr)
        .try_init();
    let baseline_page_size = std::env::var("MCP_MARKET_MATRIX_PAGE_SIZE")
        .ok()
        .map(|value| value.parse::<u32>().expect("integer page size"))
        .unwrap_or(20);
    assert!((1..=MAX_PAGE_SIZE).contains(&baseline_page_size));
    let started_at = chrono::Utc::now().to_rfc3339();
    let cache_directory = tempfile::tempdir().expect("isolated market cache");
    let mut suite = Matrix {
        service: McpMarketService::new(
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
            cache_directory.path(),
        )
        .expect("production Windows service"),
        records: Vec::new(),
        failures: 0,
        consecutive_failures: 0,
    };
    let first = suite
        .search("entry-cold-with-auth", None, None, 1, baseline_page_size)
        .await;
    suite
        .search(
            "entry-next-page-prefetch",
            None,
            None,
            2,
            baseline_page_size,
        )
        .await;
    suite
        .search("entry-repeat", None, None, 1, baseline_page_size)
        .await;

    // Do not continue dozens of requests if this environment cannot reach the market at all.
    let reachable = suite.consecutive_failures < 3;
    if reachable {
        let categories = first
            .as_ref()
            .map(|page| page.categories.as_slice())
            .unwrap_or_default();
        for category in ["developer", "accessibility", "Health & Wellness"] {
            if !categories.iter().any(|value| value == category) {
                continue;
            }
            for round in 1..=2 {
                let page = suite
                    .search(
                        &format!("category-{category}-round-{round}"),
                        Some(category),
                        None,
                        1,
                        baseline_page_size,
                    )
                    .await;
                if round == 1 && page.is_some_and(|page| page.total_pages > 1) {
                    suite
                        .search(
                            &format!("category-{category}-prefetch"),
                            Some(category),
                            None,
                            2,
                            baseline_page_size,
                        )
                        .await;
                }
            }
        }
        for keyword in [
            "microsoft-playwright-mcp",
            "Playwright MCP",
            "playwright",
            "github",
            "数据库",
            "google maps",
        ] {
            for round in 1..=2 {
                let page = suite
                    .search(
                        &format!("search-{keyword}-round-{round}"),
                        None,
                        Some(keyword),
                        1,
                        baseline_page_size,
                    )
                    .await;
                if round == 1 && page.is_some_and(|page| page.total_pages > 1) {
                    suite
                        .search(
                            &format!("search-{keyword}-prefetch"),
                            None,
                            Some(keyword),
                            2,
                            baseline_page_size,
                        )
                        .await;
                }
            }
            if suite.consecutive_failures >= 3 {
                break;
            }
        }
        for round in 1..=2 {
            suite
                .search(
                    &format!("category-keyword-round-{round}"),
                    Some("developer"),
                    Some("github"),
                    1,
                    baseline_page_size,
                )
                .await;
        }
        for page_size in [1, MAX_PAGE_SIZE] {
            suite
                .search(
                    &format!("page-size-{page_size}"),
                    None,
                    Some("playwright"),
                    1,
                    page_size,
                )
                .await;
        }
        // Refresh exactly as a long-running desktop process does when its token expires.
        if let Some(token) = suite.service.inner.access_token.lock().as_mut() {
            token.refresh_at = tokio::time::Instant::now();
        }
        suite
            .search(
                "expired-token-refresh",
                None,
                Some("github"),
                1,
                baseline_page_size,
            )
            .await;
        suite
            .search(
                "refreshed-token-reuse",
                None,
                Some("github"),
                1,
                baseline_page_size,
            )
            .await;
        if let Some(first) = first {
            for (index, item) in first.items.iter().take(3).enumerate() {
                suite
                    .detail(&format!("detail-{index}-first"), &item.identifier)
                    .await;
                suite
                    .detail(&format!("detail-{index}-repeat"), &item.identifier)
                    .await;
            }
        }
        // A visible page causes one speculative request. Search may overlap that prefetch.
        let old = McpMarketSearchRequest {
            page: 2,
            page_size: baseline_page_size,
            ..request()
        };
        let old_owner = old.owner_id.clone();
        let service = suite.service.clone();
        let prefetch = tokio::spawn(async move { service.search(old).await });
        tokio::task::yield_now().await;
        let started = std::time::Instant::now();
        let cancellation = suite.service.cancel(&old_owner).await;
        let old_result = prefetch.await.expect("prefetch task");
        let ok = cancellation.is_ok()
            && (old_result.is_ok()
                || old_result
                    .as_ref()
                    .is_err_and(|error| error.code == "mcp_market.cancelled"));
        if !ok {
            suite.failures += 1;
        }
        suite.records.push(json!({"name":"cancel-old-prefetch", "status": if ok {"passed"} else {"failed"}, "elapsedMs":started.elapsed().as_millis() as u64}));
        suite
            .search(
                "search-after-prefetch-cancel",
                None,
                Some("github"),
                1,
                baseline_page_size,
            )
            .await;
    }
    suite.service.shutdown();
    suite.service.wait_for_shutdown().await;
    assert!(suite.service.inner.operations.lock().active.is_empty());
    eprintln!(
        "MCP_MATRIX_REPORT {}",
        json!({
            "startedAt": started_at,
            "finishedAt": chrono::Utc::now().to_rfc3339(),
            "environment": "Windows native Rust + production DPAPI + McpMarketService",
            "baselinePageSize": baseline_page_size,
            "frontendCache": false,
            "webviewIpcRenderingMeasured": false,
            "stoppedAfterUnreachable": !reachable,
            "failures": suite.failures,
            "records": suite.records,
        })
    );
    assert_eq!(
        suite.failures, 0,
        "inspect MCP_MATRIX_REPORT for failed requests"
    );
}
