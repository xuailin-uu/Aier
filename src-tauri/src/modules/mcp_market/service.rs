use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::Path,
    pin::Pin,
    sync::Arc,
    time::Duration,
};

use parking_lot::Mutex;
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::domain::*;
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::{
        mcp_market_cache::McpMarketCacheRepository,
        mcp_market_http::{
            MarketAccessToken, MarketCredentials, McpMarketHttp, cancelled, market_error,
        },
        protection::{DataProtector, UserDataProtector},
    },
    tasks::{TaskRegistry, TaskState},
};

const MAX_OPERATIONS: usize = 4;
const MAX_ATTEMPTS: u32 = 3;
const INTERACTIVE_TIMEOUT: Duration = Duration::from_secs(20);
const COLLECTION_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const AUTH_QUEUE_TIMEOUT: Duration = Duration::from_secs(30);

mod category_counts;
mod public_cache;

type TransportFuture<'a, T> = Pin<Box<dyn Future<Output = AppResult<T>> + Send + 'a>>;
trait MarketTransport: Send + Sync {
    fn register<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> TransportFuture<'a, MarketCredentials>;

    fn access_token<'a>(
        &'a self,
        credentials: &'a MarketCredentials,
        cancellation: &'a CancellationToken,
    ) -> TransportFuture<'a, MarketAccessToken>;

    fn get_json<'a>(
        &'a self,
        path_segments: &'a [&'a str],
        query: &'a [(String, String)],
        access_token: Option<&'a str>,
        cancellation: &'a CancellationToken,
    ) -> TransportFuture<'a, serde_json::Value>;
}

impl MarketTransport for McpMarketHttp {
    fn register<'a>(
        &'a self,
        cancellation: &'a CancellationToken,
    ) -> TransportFuture<'a, MarketCredentials> {
        Box::pin(McpMarketHttp::register(self, cancellation))
    }

    fn access_token<'a>(
        &'a self,
        credentials: &'a MarketCredentials,
        cancellation: &'a CancellationToken,
    ) -> TransportFuture<'a, MarketAccessToken> {
        Box::pin(McpMarketHttp::access_token(self, credentials, cancellation))
    }

    fn get_json<'a>(
        &'a self,
        path_segments: &'a [&'a str],
        query: &'a [(String, String)],
        access_token: Option<&'a str>,
        cancellation: &'a CancellationToken,
    ) -> TransportFuture<'a, serde_json::Value> {
        Box::pin(McpMarketHttp::get_json(
            self,
            path_segments,
            query,
            access_token,
            cancellation,
        ))
    }
}

struct CachedAccessToken {
    value: Zeroizing<String>,
    refresh_at: tokio::time::Instant,
}

struct ActiveOperation {
    cancellation: CancellationToken,
    completed: watch::Receiver<Option<AppResult<()>>>,
}
struct Operations {
    closing: bool,
    active: HashMap<String, ActiveOperation>,
    cancelled_owners: HashMap<String, std::time::Instant>,
}
struct Inner {
    operations: Mutex<Operations>,
    registry: TaskRegistry,
    // Registration and token refresh are single-flight; normal HTTP queries stay concurrent.
    authentication: tokio::sync::Mutex<()>,
    transport: Arc<dyn MarketTransport>,
    protector: Arc<dyn DataProtector>,
    encrypted_credentials: Mutex<Option<Zeroizing<Vec<u8>>>>,
    access_token: Mutex<Option<CachedAccessToken>>,
    blocking_slots: Arc<Semaphore>,
    icons: Mutex<HashMap<String, String>>,
    icon_slots: Semaphore,
    category_cache: McpMarketCacheRepository,
    category_counts: tokio::sync::Mutex<category_counts::CategoryCountCache>,
}

#[derive(Clone)]
pub struct McpMarketService {
    inner: Arc<Inner>,
}

struct Operation {
    inner: Arc<Inner>,
    owner: String,
    task_id: String,
    cancellation: CancellationToken,
    completed: watch::Sender<Option<AppResult<()>>>,
    completion: Option<AppResult<()>>,
    state: TaskState,
}
impl Operation {
    fn finish<T>(mut self, result: AppResult<T>) -> AppResult<T> {
        self.state = match &result {
            Ok(_) => TaskState::Completed,
            Err(error) if error.code == "mcp_market.cancelled" => TaskState::Cancelled,
            Err(_) => TaskState::Failed,
        };
        self.completion = Some(match &result {
            Err(error) if error.code.contains("cleanup") => Err(error.clone()),
            _ => Ok(()),
        });
        result
    }
}

struct CollectionDeadline(tokio::task::JoinHandle<()>);
impl Drop for CollectionDeadline {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct InteractiveDeadline {
    at: tokio::time::Instant,
    cancellation: CancellationToken,
    task: tokio::task::JoinHandle<()>,
    timeout: Duration,
}
impl InteractiveDeadline {
    fn new(parent: &CancellationToken) -> Self {
        Self::with_timeout(parent, INTERACTIVE_TIMEOUT)
    }

    fn with_timeout(parent: &CancellationToken, timeout: Duration) -> Self {
        let at = tokio::time::Instant::now() + timeout;
        let cancellation = parent.child_token();
        let timeout_token = cancellation.clone();
        let task = tokio::spawn(async move {
            tokio::time::sleep_until(at).await;
            timeout_token.cancel();
        });
        Self {
            at,
            cancellation,
            task,
            timeout,
        }
    }

    fn finish<T>(&self, parent: &CancellationToken, result: AppResult<T>) -> AppResult<T> {
        if !parent.is_cancelled() && tokio::time::Instant::now() >= self.at {
            return Err(AppErrorDto::new(
                "mcp_market.request_timeout",
                format!(
                    "市场请求超过 {} 秒，已停止等待。请检查网络或代理后重试",
                    self.timeout.as_secs()
                ),
            )
            .retryable());
        }
        result
    }
}
impl Drop for InteractiveDeadline {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        self.inner.registry.set_state(&self.task_id, self.state);
        self.inner.registry.remove(&self.task_id);
        self.inner.operations.lock().active.remove(&self.owner);
        let _ = self
            .completed
            .send(Some(self.completion.take().unwrap_or_else(|| {
                Err(AppErrorDto::new(
                    "mcp_market.cleanup_unconfirmed",
                    "市场请求中断，资源释放状态未确认",
                ))
            })));
    }
}

impl McpMarketService {
    pub fn new(
        registry: TaskRegistry,
        blocking_slots: Arc<Semaphore>,
        app_data: &Path,
    ) -> AppResult<Self> {
        Ok(Self {
            inner: Arc::new(Inner {
                operations: Mutex::new(Operations {
                    closing: false,
                    active: HashMap::new(),
                    cancelled_owners: HashMap::new(),
                }),
                registry,
                authentication: tokio::sync::Mutex::new(()),
                transport: Arc::new(McpMarketHttp::new()?),
                protector: Arc::new(UserDataProtector),
                encrypted_credentials: Mutex::new(None),
                access_token: Mutex::new(None),
                blocking_slots,
                category_cache: McpMarketCacheRepository::new(app_data),
                icons: Mutex::default(),
                icon_slots: Semaphore::new(2),
                category_counts: tokio::sync::Mutex::default(),
            }),
        })
    }

    fn start(&self, owner: &str) -> AppResult<Operation> {
        validate_owner(owner)?;
        let mut operations = self.inner.operations.lock();
        operations
            .cancelled_owners
            .retain(|_, at| at.elapsed() < Duration::from_secs(120));
        if operations.closing || operations.cancelled_owners.contains_key(owner) {
            return Err(cancelled());
        }
        if operations.active.contains_key(owner) {
            return Err(AppErrorDto::new(
                "mcp_market.duplicate_request",
                "该市场请求仍在执行或释放资源",
            ));
        }
        if operations.active.len() >= MAX_OPERATIONS {
            return Err(AppErrorDto::new(
                "mcp_market.busy",
                "市场请求已达并发上限，请等待当前操作结束",
            ));
        }
        let task = self.inner.registry.register(owner, "mcp-market");
        self.inner.registry.set_state(&task.id, TaskState::Running);
        let (completed, receiver) = watch::channel(None);
        operations.active.insert(
            owner.to_owned(),
            ActiveOperation {
                cancellation: task.cancellation.clone(),
                completed: receiver,
            },
        );
        Ok(Operation {
            inner: self.inner.clone(),
            owner: owner.to_owned(),
            task_id: task.id,
            cancellation: task.cancellation,
            completed,
            completion: None,
            state: TaskState::Failed,
        })
    }

    pub async fn authenticate(&self, owner: &str) -> AppResult<()> {
        let operation = self.start(owner)?;
        let deadline = InteractiveDeadline::new(&operation.cancellation);
        // Settings-entry prewarming shares the list path's single-flight token cache.
        // A click must not discard valid credentials or force a new registration.
        let result = self
            .access_token(false, &deadline.cancellation)
            .await
            .map(|_| ());
        let result = deadline.finish(&operation.cancellation, result);
        operation.finish(result)
    }

    pub async fn search(&self, request: McpMarketSearchRequest) -> AppResult<McpMarketPage> {
        request.validate()?;
        let operation = self.start(&request.owner_id)?;
        let started = std::time::Instant::now();
        tracing::info!(target: "mcp_market::performance", owner_id = %request.owner_id, page = request.page, page_size = request.page_size, has_keyword = request.q.is_some(), "MCP market search started");
        let deadline = InteractiveDeadline::new(&operation.cancellation);
        let result = self.page(&request, &deadline.cancellation).await;
        if let Ok(page) = &result {
            self.remember_icons(page);
            if request.page == 1
                && request.page_size == 20
                && request.category.is_none()
                && request.q.is_none()
                && matches!(request.sort, Some(McpMarketSort::InstallCount))
                && matches!(request.order, Some(McpMarketSortOrder::Desc))
            {
                let page = page.clone();
                let _ = self
                    .category_cache_io(&deadline.cancellation, move |cache| {
                        cache.save_public(page);
                        Ok(())
                    })
                    .await;
            }
        }
        let result = deadline.finish(&operation.cancellation, result);
        tracing::info!(target: "mcp_market::performance", owner_id = %request.owner_id, elapsed_ms = started.elapsed().as_millis() as u64, error_code = result.as_ref().err().map(|error| error.code.as_str()), "MCP market search finished");
        operation.finish(result)
    }

    pub async fn detail(&self, request: McpMarketDetailRequest) -> AppResult<McpMarketDetail> {
        request.validate()?;
        let operation = self.start(&request.owner_id)?;
        let deadline = InteractiveDeadline::new(&operation.cancellation);
        let result = async {
            let path = ["v1", "plugins", request.identifier.as_str()];
            let query = [("locale".into(), "zh-CN".into())];
            // Public detail endpoints reject M2M bearer tokens; list endpoints require them.
            let value = self
                .query(&path, &query, false, &deadline.cancellation)
                .await?;
            let detail: McpMarketDetail =
                serde_json::from_value(value).map_err(|_| invalid_response())?;
            detail.validate()?;
            if detail.service.identifier != request.identifier {
                return Err(invalid_response());
            }
            // Market capability metadata is discovery-only. Runtime execution still uses the
            // connected server's authoritative tools/list, prompts/list and resources/list.
            Ok(detail)
        }
        .await;
        let result = deadline.finish(&operation.cancellation, result);
        operation.finish(result)
    }

    pub async fn fetch_all(
        &self,
        mut request: McpMarketSearchRequest,
    ) -> AppResult<McpMarketCollection> {
        request.validate()?;
        let operation = self.start(&request.owner_id)?;
        request.page = 1;
        request.page_size = MAX_PAGE_SIZE;
        let deadline = tokio::time::Instant::now() + COLLECTION_TIMEOUT;
        let cancellation = operation.cancellation.child_token();
        let timeout_token = cancellation.clone();
        let _deadline = CollectionDeadline(tokio::spawn(async move {
            tokio::time::sleep_until(deadline).await;
            timeout_token.cancel();
        }));
        let result = async {
            let mut collector = Collector::default();
            loop {
                if operation.cancellation.is_cancelled() {
                    return Err(cancelled());
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err(AppErrorDto::new(
                        "mcp_market.collection_timeout",
                        "全量获取超过 30 分钟上限，已丢弃未完成结果",
                    ));
                }
                let page = self.page(&request, &cancellation).await?;
                let done = page.current_page >= page.total_pages;
                collector.push(page)?;
                if done {
                    break;
                }
                request.page += 1;
            }
            if operation.cancellation.is_cancelled() {
                return Err(cancelled());
            }
            Ok(collector.finish())
        }
        .await;
        let result =
            if !operation.cancellation.is_cancelled() && tokio::time::Instant::now() >= deadline {
                Err(AppErrorDto::new(
                    "mcp_market.collection_timeout",
                    "全量获取超过 30 分钟上限，已丢弃未完成结果",
                ))
            } else {
                result
            };
        operation.finish(result)
    }

    async fn page(
        &self,
        request: &McpMarketSearchRequest,
        cancellation: &CancellationToken,
    ) -> AppResult<McpMarketPage> {
        let value = self
            .query(
                &["v1", "plugins"],
                &request.query_params(),
                true,
                cancellation,
            )
            .await?;
        let mut page: McpMarketPage =
            serde_json::from_value(value).map_err(|_| invalid_response())?;
        page.validate(request)?;
        let mut categories = HashSet::new();
        page.categories
            .retain(|category| categories.insert(category.clone()));
        Ok(page)
    }

    async fn query(
        &self,
        path_segments: &[&str],
        query: &[(String, String)],
        authenticated: bool,
        cancellation: &CancellationToken,
    ) -> AppResult<serde_json::Value> {
        let mut refreshed = false;
        let mut refresh_requested = false;
        for attempt in 0..MAX_ATTEMPTS {
            if cancellation.is_cancelled() {
                return Err(cancelled());
            }
            let force_refresh = refresh_requested;
            refresh_requested = false;
            let result = async {
                let access_token = if authenticated {
                    Some(self.access_token(force_refresh, cancellation).await?)
                } else {
                    None
                };
                self.inner
                    .transport
                    .get_json(
                        path_segments,
                        query,
                        access_token.as_ref().map(|token| token.as_str()),
                        cancellation,
                    )
                    .await
            }
            .await;
            match result {
                Ok(value) => return Ok(value),
                Err(error)
                    if error.code == "mcp_market.auth_required"
                        && authenticated
                        && !refreshed
                        && attempt + 1 < MAX_ATTEMPTS =>
                {
                    refreshed = true;
                    refresh_requested = true;
                    self.inner.access_token.lock().take();
                }
                Err(error)
                    if matches!(
                        error.code.as_str(),
                        "mcp_market.auth_required" | "mcp_market.rate_limited"
                    ) =>
                {
                    return Err(error);
                }
                Err(error) if error.retryable && attempt + 1 < MAX_ATTEMPTS => {
                    tokio::select! {
                        biased;
                        _ = cancellation.cancelled() => return Err(cancelled()),
                        _ = tokio::time::sleep(Duration::from_millis(500 * (1 << attempt))) => {},
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Err(market_error("unavailable"))
    }

    async fn lock_authentication<'a>(
        &'a self,
        cancellation: &CancellationToken,
    ) -> AppResult<tokio::sync::MutexGuard<'a, ()>> {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(cancelled()),
            lock = tokio::time::timeout(AUTH_QUEUE_TIMEOUT, self.inner.authentication.lock()) => lock.map_err(|_| {
                AppErrorDto::new(
                    "mcp_market.auth_queue_timeout",
                    "市场认证排队超过 30 秒，请稍后重试",
                ).retryable()
            }),
        }
    }

    async fn access_token(
        &self,
        force_refresh: bool,
        cancellation: &CancellationToken,
    ) -> AppResult<Zeroizing<String>> {
        if !force_refresh && let Some(token) = self.cached_access_token() {
            return Ok(token);
        }
        let _lock = self.lock_authentication(cancellation).await?;
        if !force_refresh && let Some(token) = self.cached_access_token() {
            return Ok(token);
        }
        if force_refresh {
            self.inner.access_token.lock().take();
        }
        let credentials = self.credentials(cancellation).await?;
        self.fetch_access_token(&credentials, cancellation).await
    }

    fn cached_access_token(&self) -> Option<Zeroizing<String>> {
        self.inner
            .access_token
            .lock()
            .as_ref()
            .filter(|token| tokio::time::Instant::now() < token.refresh_at)
            .map(|token| Zeroizing::new(token.value.to_string()))
    }

    async fn fetch_access_token(
        &self,
        credentials: &MarketCredentials,
        cancellation: &CancellationToken,
    ) -> AppResult<Zeroizing<String>> {
        let token = self
            .inner
            .transport
            .access_token(credentials, cancellation)
            .await?;
        let value = Zeroizing::new(token.access_token.clone());
        let refresh_after = token.expires_in.saturating_sub(60).max(1);
        let operations = self.inner.operations.lock();
        if operations.closing || cancellation.is_cancelled() {
            return Err(cancelled());
        }
        *self.inner.access_token.lock() = Some(CachedAccessToken {
            value: Zeroizing::new(value.to_string()),
            refresh_at: tokio::time::Instant::now() + Duration::from_secs(refresh_after),
        });
        Ok(value)
    }

    async fn credentials(&self, cancellation: &CancellationToken) -> AppResult<MarketCredentials> {
        let encrypted = self.inner.encrypted_credentials.lock().clone();
        let Some(encrypted) = encrypted else {
            return self.register(cancellation).await;
        };
        let protector = self.inner.protector.clone();
        let permit = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(cancelled()),
            permit = self.inner.blocking_slots.clone().acquire_owned() => permit.map_err(|_| cancelled())?,
        };
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let plaintext = Zeroizing::new(protector.unprotect(&encrypted)?);
            serde_json::from_slice(&plaintext).map_err(|_| invalid_response())
        })
        .await
        .map_err(|_| invalid_response())?
    }

    async fn register(&self, cancellation: &CancellationToken) -> AppResult<MarketCredentials> {
        if !self.inner.protector.is_available() {
            return Err(AppErrorDto::new(
                "platform.windows_required",
                "市场凭据保护需要 Windows DPAPI",
            ));
        }
        let credentials = self.inner.transport.register(cancellation).await?;
        if credentials.client_id.is_empty()
            || credentials.client_secret.is_empty()
            || credentials.client_id.len() > 4096
            || credentials.client_secret.len() > 4096
        {
            return Err(invalid_response());
        }
        let plaintext =
            Zeroizing::new(serde_json::to_vec(&credentials).map_err(|_| invalid_response())?);
        let protector = self.inner.protector.clone();
        let permit = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(cancelled()),
            permit = self.inner.blocking_slots.clone().acquire_owned() => permit.map_err(|_| cancelled())?,
        };
        let encrypted = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            protector.protect(&plaintext).map(Zeroizing::new)
        })
        .await
        .map_err(|_| invalid_response())??;
        let operations = self.inner.operations.lock();
        if operations.closing || cancellation.is_cancelled() {
            return Err(cancelled());
        }
        *self.inner.encrypted_credentials.lock() = Some(encrypted);
        Ok(credentials)
    }

    pub async fn cancel(&self, owner: &str) -> AppResult<()> {
        validate_owner(owner)?;
        let receiver = {
            let mut operations = self.inner.operations.lock();
            // A cancel may arrive before its query is dispatched. Keep a bounded tombstone
            // so acknowledgement cannot be followed by a late process launch for that owner.
            if operations.cancelled_owners.len() >= 64
                && !operations.cancelled_owners.contains_key(owner)
                && let Some(oldest) = operations
                    .cancelled_owners
                    .iter()
                    .min_by_key(|(_, at)| **at)
                    .map(|(owner, _)| owner.clone())
            {
                operations.cancelled_owners.remove(&oldest);
            }
            operations
                .cancelled_owners
                .insert(owner.to_owned(), std::time::Instant::now());
            operations.active.get(owner).map(|active| {
                active.cancellation.cancel();
                active.completed.clone()
            })
        };
        if let Some(mut receiver) = receiver {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let Some(result) = receiver.borrow_and_update().clone() {
                        return result;
                    }
                    if receiver.changed().await.is_err() {
                        return Err(AppErrorDto::new(
                            "mcp_market.cleanup_unconfirmed",
                            "市场请求资源释放状态未确认",
                        ));
                    }
                }
            })
            .await
            .map_err(|_| {
                AppErrorDto::new(
                    "mcp_market.cleanup_timeout",
                    "市场请求正在释放资源，请等待操作结束",
                )
            })??;
        }
        Ok(())
    }

    pub fn shutdown(&self) {
        let mut operations = self.inner.operations.lock();
        operations.closing = true;
        for active in operations.active.values() {
            active.cancellation.cancel();
        }
        self.inner.access_token.lock().take();
        self.inner.encrypted_credentials.lock().take();
    }

    pub async fn wait_for_shutdown(&self) {
        let active: Vec<_> = self
            .inner
            .operations
            .lock()
            .active
            .values()
            .map(|op| op.completed.clone())
            .collect();
        for mut receiver in active {
            while receiver.borrow_and_update().is_none() {
                if receiver.changed().await.is_err() {
                    break;
                }
            }
        }
    }
}

#[derive(Default)]
struct Collector {
    items: Vec<McpMarketItem>,
    seen: HashSet<String>,
    categories: Vec<String>,
    bytes: usize,
    total_count: Option<u32>,
    total_pages: Option<u32>,
    fetched_pages: u32,
}
impl Collector {
    fn push(&mut self, page: McpMarketPage) -> AppResult<()> {
        if self
            .total_count
            .is_some_and(|count| count != page.total_count)
            || self
                .total_pages
                .is_some_and(|pages| pages != page.total_pages)
        {
            return Err(AppErrorDto::new(
                "mcp_market.catalog_changed",
                "全量获取期间市场总量发生变化，请重新获取",
            ));
        }
        if page.total_count as usize > MAX_ITEMS || page.total_pages > MAX_PAGES {
            return Err(AppErrorDto::new(
                "mcp_market.collection_limit",
                "市场总量超过 200000 项获取上限，请先选择分类或关键词",
            ));
        }
        self.total_count = Some(page.total_count);
        self.total_pages = Some(page.total_pages);
        self.categories = page.categories;
        for item in page.items {
            if self.seen.contains(&item.identifier) {
                continue;
            }
            self.bytes += serde_json::to_vec(&item)
                .map_err(|_| invalid_response())?
                .len();
            if self.items.len() >= MAX_ITEMS || self.bytes > MAX_COLLECTION_BYTES {
                return Err(AppErrorDto::new(
                    "mcp_market.collection_limit",
                    "全量获取超过 200000 项或 128 MiB 上限，请缩小查询范围",
                ));
            }
            self.seen.insert(item.identifier.clone());
            self.items.push(item);
        }
        self.fetched_pages += 1;
        Ok(())
    }
    fn finish(self) -> McpMarketCollection {
        McpMarketCollection {
            items: self.items,
            categories: self.categories,
            source_total_count: self.total_count.unwrap_or(0),
            fetched_pages: self.fetched_pages,
        }
    }
}

#[cfg(test)]
mod tests;
