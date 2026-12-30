use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::{Client, RequestBuilder, StatusCode, Url};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, TryAcquireError};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::web_search_repository::{
    FirecrawlCredentials, WebSearchProviderCredentials, WebSearchRepository, firecrawl_input,
};
use crate::modules::web_search::domain::{
    FirecrawlTestResult, TestFirecrawlRequest, TestWebSearchProviderRequest,
    UnifiedWebSearchResult, UpdateFirecrawlConfigRequest, UpdateWebSearchPreferencesRequest,
    UpdateWebSearchProviderRequest, WebSearchOutput, WebSearchProviderKind,
    WebSearchProviderTestResult, WebSearchSettings, WebSearchSource, WebSourceContentOrigin,
    WebSourceParseStatus, normalized_api_key, validate_scrape_timeout,
};

mod duckduckgo;

const TAVILY_ENDPOINT: &str = "https://api.tavily.com/search";
const SERPAPI_ENDPOINT: &str = "https://serpapi.com/search.json";
const EXA_ENDPOINT: &str = "https://api.exa.ai/search";
const DUCKDUCKGO_ENDPOINT: &str = "https://html.duckduckgo.com/html/";
const FIRECRAWL_ENDPOINT: &str = "https://api.firecrawl.dev/v2/scrape";
const PROVIDER_TEST_QUERY: &str = "OpenAI official website";
const FIRECRAWL_TEST_URL: &str = "https://example.com";
const MAX_SEARCH_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_FIRECRAWL_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const MAX_SOURCE_CONTENT_BYTES: usize = 256 * 1024;
const MAX_TITLE_BYTES: usize = 512;
const MAX_SNIPPET_BYTES: usize = 4 * 1024;
const MAX_URL_BYTES: usize = 2 * 1024;
const MAX_TEST_EXCERPT_BYTES: usize = 1_024;
const MAX_ACTIVE_SEARCHES: usize = 2;
const MAX_ACTIVE_SCRAPES: usize = 10;
const MAX_ADAPTIVE_SEARCH_QUERIES: usize = 6;
const MIN_SIMPLE_FULL_TEXT_SOURCES: usize = 2;
const PIPELINE_PREFETCH_SOURCES: usize = 2;

struct FirecrawlRuntime {
    api_key: Arc<Zeroizing<String>>,
    concurrency: usize,
    scrape_timeout_ms: u32,
}

impl From<FirecrawlCredentials> for FirecrawlRuntime {
    fn from(credentials: FirecrawlCredentials) -> Self {
        Self {
            api_key: Arc::new(credentials.api_key),
            concurrency: usize::from(credentials.concurrency.clamp(1, 10)),
            scrape_timeout_ms: credentials.scrape_timeout_ms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SearchCoverage {
    unique_results: usize,
    independent_hosts: usize,
    usable_snippets: usize,
}

struct AdaptiveSearchOutput {
    results: Vec<UnifiedWebSearchResult>,
    raw_result_count: usize,
    attempted_queries: usize,
    successful_queries: usize,
    rounds: usize,
    stop_reason: &'static str,
    elapsed_ms: u64,
}

struct AdaptiveSearchContext<'a> {
    credentials: &'a WebSearchProviderCredentials,
    queries: &'a [String],
    result_limit: u8,
    source_target: usize,
    deep_search: bool,
    operation_id: &'a str,
    search_started: Instant,
    search_deadline: Instant,
}

struct AdaptiveSearchProgress {
    query_results: Vec<Vec<UnifiedWebSearchResult>>,
    attempted_queries: usize,
    last_error: Option<AppErrorDto>,
}

struct AggregatedSearchResult {
    result: UnifiedWebSearchResult,
    reciprocal_rank_score: f64,
    query_hits: usize,
    first_seen: usize,
}

#[derive(Clone)]
struct WebSearchEndpoints {
    tavily: String,
    serpapi: String,
    exa: String,
    duckduckgo: String,
    firecrawl: String,
}

impl Default for WebSearchEndpoints {
    fn default() -> Self {
        Self {
            tavily: TAVILY_ENDPOINT.into(),
            serpapi: SERPAPI_ENDPOINT.into(),
            exa: EXA_ENDPOINT.into(),
            duckduckgo: DUCKDUCKGO_ENDPOINT.into(),
            firecrawl: FIRECRAWL_ENDPOINT.into(),
        }
    }
}

#[derive(Clone)]
pub struct WebSearchService {
    repository: WebSearchRepository,
    client: Client,
    endpoints: WebSearchEndpoints,
    search_slots: Arc<Semaphore>,
    scrape_slots: Arc<Semaphore>,
    cancellation: CancellationToken,
}

impl WebSearchService {
    pub fn new(repository: WebSearchRepository) -> AppResult<Self> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("tools-desktop/0.1")
            .build()
            .map_err(|_| {
                AppErrorDto::new(
                    "web_search.client_initialization_failed",
                    "无法初始化联网搜索客户端",
                )
            })?;
        Ok(Self {
            repository,
            client,
            endpoints: WebSearchEndpoints::default(),
            search_slots: Arc::new(Semaphore::new(MAX_ACTIVE_SEARCHES)),
            scrape_slots: Arc::new(Semaphore::new(MAX_ACTIVE_SCRAPES)),
            cancellation: CancellationToken::new(),
        })
    }

    pub(crate) async fn editor_key(
        &self,
        provider: Option<WebSearchProviderKind>,
    ) -> AppResult<String> {
        match provider {
            Some(provider) => Ok(self
                .repository
                .provider_credentials(provider, false)
                .await?
                .required_api_key()?
                .to_owned()),
            None => self
                .repository
                .firecrawl_credentials(false)
                .await?
                .map(|credentials| credentials.api_key.to_string())
                .ok_or_else(|| {
                    AppErrorDto::new(
                        "web_search.firecrawl_api_key_missing",
                        "尚未保存 Firecrawl API Key",
                    )
                }),
        }
    }

    pub async fn get_settings(&self) -> AppResult<WebSearchSettings> {
        self.repository.get_settings().await
    }

    pub async fn update_provider(
        &self,
        request: UpdateWebSearchProviderRequest,
    ) -> AppResult<WebSearchSettings> {
        self.repository.update_provider(&request).await
    }

    pub async fn update_preferences(
        &self,
        request: UpdateWebSearchPreferencesRequest,
    ) -> AppResult<WebSearchSettings> {
        self.repository.update_preferences(&request).await
    }

    pub async fn update_firecrawl(
        &self,
        request: UpdateFirecrawlConfigRequest,
    ) -> AppResult<WebSearchSettings> {
        self.repository.update_firecrawl(&request).await
    }

    pub async fn test_provider(
        &self,
        request: TestWebSearchProviderRequest,
    ) -> AppResult<WebSearchProviderTestResult> {
        request.provider.validate_api_key(request.api_key.is_some())?;
        if !request.provider.requires_api_key() {
            return Err(AppErrorDto::new(
                "web_search.provider_test_unsupported",
                "DuckDuckGo 可直接启用并设为默认搜索引擎",
            ));
        }
        self.repository.drafts.clear(Some(request.provider));
        let use_saved = request.api_key.is_none();
        let credentials = if let Some(key) = request.api_key.map(Zeroizing::new) {
            WebSearchProviderCredentials {
                provider: request.provider,
                api_key: Some(Zeroizing::new(normalized_api_key(&key)?)),
            }
        } else {
            self.repository
                .provider_credentials(request.provider, false)
                .await?
        };
        let settings = self.repository.get_settings().await?;
        let started = Instant::now();
        let result = self
            .search_provider(
                &credentials,
                PROVIDER_TEST_QUERY,
                1,
                Duration::from_millis(u64::from(settings.search_timeout_ms)),
            )
            .await
            .and_then(|results| {
                let sample = results.into_iter().next().ok_or_else(|| {
                    AppErrorDto::new("web_search.empty_response", "搜索供应商未返回可用结果")
                })?;
                Ok(WebSearchProviderTestResult {
                    provider: request.provider,
                    latency_ms: elapsed_millis(started),
                    sample,
                })
            });
        if use_saved {
            self.repository
                .record_provider_test(request.provider, result.is_ok())
                .await?;
        } else if let Ok(test) = &result {
            self.repository.drafts.success(
                Some(request.provider),
                credentials.required_api_key()?.as_bytes(),
                test.latency_ms,
            );
        }
        result
    }

    pub async fn test_firecrawl(
        &self,
        request: Option<TestFirecrawlRequest>,
    ) -> AppResult<FirecrawlTestResult> {
        self.repository.drafts.clear(None);
        let use_saved = request.is_none();
        let (api_key, timeout_ms) = if let Some(draft) = request {
            let key = draft.api_key.map(Zeroizing::new);
            validate_scrape_timeout(draft.scrape_timeout_ms)?;
            let api_key = match key {
                Some(key) => Zeroizing::new(normalized_api_key(&key)?),
                None => self.saved_firecrawl_test_credentials().await?.api_key,
            };
            (api_key, draft.scrape_timeout_ms)
        } else {
            let credentials = self.saved_firecrawl_test_credentials().await?;
            (credentials.api_key, credentials.scrape_timeout_ms)
        };
        let started = Instant::now();
        let result = self
            .scrape_url(&api_key, FIRECRAWL_TEST_URL, timeout_ms)
            .await;
        if use_saved {
            self.repository
                .record_firecrawl_test(result.is_ok())
                .await?;
        } else if result.is_ok() {
            self.repository.drafts.success(
                None,
                &firecrawl_input(&api_key, timeout_ms),
                elapsed_millis(started),
            );
        }
        result.map(|content| FirecrawlTestResult {
            latency_ms: elapsed_millis(started),
            content_excerpt: truncate_utf8_bytes(&content, MAX_TEST_EXCERPT_BYTES),
        })
    }

    async fn saved_firecrawl_test_credentials(&self) -> AppResult<FirecrawlCredentials> {
        self.repository
            .firecrawl_credentials(false)
            .await?
            .ok_or_else(|| {
                AppErrorDto::new(
                    "web_search.firecrawl_api_key_missing",
                    "请先配置 Firecrawl API Key",
                )
            })
    }

    pub async fn search(&self, query: &str) -> AppResult<Vec<UnifiedWebSearchResult>> {
        let query = validate_query(query)?;
        let settings = self.repository.get_settings().await?;
        self.search_with_settings(query, &settings).await
    }

    // The Agent has its own per-request limits. Keep the user's search provider and credentials.
    pub(crate) async fn search_for_agent(
        &self,
        query: &str,
        results: u32,
        seconds: u32,
    ) -> AppResult<Vec<UnifiedWebSearchResult>> {
        let query = validate_query(query)?;
        let mut settings = self.repository.get_settings().await?;
        settings.result_limit = u8::try_from(results)
            .map_err(|_| AppErrorDto::new("ai.invalid_agent_settings", "调研搜索数量无效"))?;
        settings.search_timeout_ms = seconds.saturating_mul(1000);
        self.search_with_settings(query, &settings).await
    }

    pub(crate) async fn research_page(
        &self,
        query: &str,
        results: u32,
        seconds: u32,
        start: Option<u32>,
    ) -> AppResult<(Vec<UnifiedWebSearchResult>, Option<u32>)> {
        let query = validate_query(query)?;
        let settings = self.repository.get_settings().await?;
        let provider = settings.default_provider.ok_or_else(|| {
            AppErrorDto::new("web_search.default_provider_missing", "请先在设置中选择默认搜索引擎")
        })?;
        let credentials = self.repository.provider_credentials(provider, true).await?;
        if start.is_some() && provider != WebSearchProviderKind::SerpApi {
            return Err(AppErrorDto::new("web_search.cursor_unsupported", "当前搜索供应商不支持此续页位置"));
        }
        let result_limit = u8::try_from(results)
            .map_err(|_| AppErrorDto::new("ai.invalid_agent_settings", "调研搜索数量无效"))?;
        self.provider_page(&credentials, query, result_limit, Duration::from_secs(seconds.into()), start).await
    }

    async fn search_with_settings(
        &self,
        query: &str,
        settings: &WebSearchSettings,
    ) -> AppResult<Vec<UnifiedWebSearchResult>> {
        let provider = settings.default_provider.ok_or_else(|| {
            AppErrorDto::new(
                "web_search.default_provider_missing",
                "请先在设置中选择默认搜索引擎",
            )
        })?;
        let credentials = self.repository.provider_credentials(provider, true).await?;
        self.search_provider(
            &credentials,
            query,
            settings.result_limit,
            Duration::from_millis(u64::from(settings.search_timeout_ms)),
        )
        .await
    }

    pub async fn search_with_sources(&self, query: &str) -> AppResult<WebSearchOutput> {
        self.search_queries_with_sources(&[query.to_string()], None, false, Default::default())
            .await
    }

    pub async fn search_queries_with_sources(
        &self,
        queries: &[String],
        operation_id: Option<&str>,
        deep_search: bool,
        options: super::domain::WebSearchOptions,
    ) -> AppResult<WebSearchOutput> {
        let operation_id = operation_id.unwrap_or("standalone");
        let pipeline_started = Instant::now();
        let queries = queries
            .iter()
            .take(MAX_ADAPTIVE_SEARCH_QUERIES)
            .map(|query| validate_query(query).map(str::to_string))
            .collect::<AppResult<Vec<_>>>()?;
        if queries.is_empty() {
            return Err(AppErrorDto::new(
                "web_search.invalid_query",
                "搜索内容不能为空",
            ));
        }
        let settings_started = Instant::now();
        let mut settings = match self.repository.get_settings().await {
            Ok(settings) => settings,
            Err(error) => {
                tracing::warn!(
                    target: "web_search::performance",
                    operation_id,
                    stage = "settings",
                    elapsed_ms = elapsed_millis(settings_started),
                    total_elapsed_ms = elapsed_millis(pipeline_started),
                    code = %error.code,
                    "web search settings could not be loaded"
                );
                return Err(error);
            }
        };
        if let Some(provider) = options.provider {
            settings.default_provider = Some(provider);
        }
        if let Some(limit) = options.result_limit {
            super::domain::validate_result_limit(limit)?;
            settings.result_limit = limit;
        }
        tracing::info!(
            target: "web_search::performance",
            operation_id,
            stage = "settings",
            elapsed_ms = elapsed_millis(settings_started),
            query_candidate_count = queries.len(),
            deep_search,
            max_query_concurrency = MAX_ACTIVE_SEARCHES,
            provider = settings.default_provider.map(WebSearchProviderKind::label).unwrap_or("none"),
            result_limit = settings.result_limit,
            search_timeout_ms = settings.search_timeout_ms,
            max_sources_for_llm = settings.max_sources_for_llm,
            firecrawl_ready = settings.firecrawl.is_ready(),
            scrape_concurrency = settings.firecrawl.concurrency,
            scrape_timeout_ms = settings.firecrawl.scrape_timeout_ms,
            "web search settings loaded"
        );
        let provider = settings.default_provider.ok_or_else(|| {
            AppErrorDto::new(
                "web_search.default_provider_missing",
                "请先在设置中选择默认搜索引擎",
            )
        })?;
        let credentials = self.repository.provider_credentials(provider, true).await?;
        let search_started = Instant::now();
        let search_timeout = Duration::from_millis(u64::from(settings.search_timeout_ms));
        let search_deadline = search_started
            .checked_add(search_timeout)
            .unwrap_or(search_started);
        let first_timeout = remaining_duration(search_deadline).unwrap_or(Duration::from_millis(1));
        let first_search = self.timed_provider_search(
            &credentials,
            &queries[0],
            settings.result_limit,
            first_timeout,
            operation_id,
            1,
        );
        let firecrawl_lookup = self.repository.firecrawl_credentials(true);
        let (first_result, firecrawl_lookup) = tokio::join!(first_search, firecrawl_lookup);
        let firecrawl_runtime = match firecrawl_lookup {
            Ok(credentials) => credentials.map(FirecrawlRuntime::from),
            Err(error) => {
                tracing::warn!(
                    target: "web_search::performance",
                    operation_id,
                    stage = "firecrawl_settings",
                    code = %error.code,
                    "Firecrawl credentials could not be loaded; using search snippets"
                );
                None
            }
        };
        let mut query_results = Vec::new();
        let mut last_error = None;
        match first_result {
            Ok(results) => query_results.push(results),
            Err(error) => last_error = Some(error),
        }
        let initial_aggregated = aggregate_query_results(&query_results, usize::MAX);
        let initial_coverage = search_coverage(&initial_aggregated);
        let initial_results = initial_aggregated
            .into_iter()
            .take(usize::from(settings.result_limit))
            .collect::<Vec<_>>();
        let source_target = llm_source_limit(&settings, usize::from(settings.result_limit));
        let (next_wave_size, _) = next_search_wave_size(
            initial_coverage,
            source_target,
            deep_search,
            1,
            queries.len().saturating_sub(1),
        );
        let should_prefetch =
            next_wave_size > 0 && firecrawl_runtime.is_some() && !initial_results.is_empty();
        let prefetch_candidates = if should_prefetch {
            select_diverse_sources(
                &initial_results,
                source_target.min(PIPELINE_PREFETCH_SOURCES),
            )
        } else {
            Vec::new()
        };
        let search_future = self.continue_adaptive_search(
            AdaptiveSearchContext {
                credentials: &credentials,
                queries: &queries,
                result_limit: settings.result_limit,
                source_target,
                deep_search,
                operation_id,
                search_started,
                search_deadline,
            },
            AdaptiveSearchProgress {
                query_results,
                attempted_queries: 1,
                last_error,
            },
        );
        let mut prefetched_sources = Vec::new();
        let mut scrape_started = None;
        let search_output = if let Some(runtime) = firecrawl_runtime.as_ref()
            && !prefetch_candidates.is_empty()
        {
            let started = Instant::now();
            scrape_started = Some(started);
            tracing::info!(
                target: "web_search::performance",
                operation_id,
                stage = "pipeline_overlap",
                prefetched_source_count = prefetch_candidates.len(),
                "Firecrawl prefetch started while supplemental searches were running"
            );
            let scrape_future = self.scrape_sources(
                prefetch_candidates,
                runtime,
                PIPELINE_PREFETCH_SOURCES,
                operation_id,
            );
            let (search_output, sources) = tokio::join!(search_future, scrape_future);
            prefetched_sources = sources;
            search_output
        } else {
            search_future.await
        };
        let search_output = match search_output {
            Ok(output) => output,
            Err(error) => {
                tracing::warn!(
                    target: "web_search::performance",
                    operation_id,
                    stage = "provider_search",
                    elapsed_ms = elapsed_millis(search_started),
                    total_elapsed_ms = elapsed_millis(pipeline_started),
                    code = %error.code,
                    "web search provider stage failed"
                );
                return Err(error);
            }
        };
        let results = search_output.results;
        let source_limit = llm_source_limit(&settings, results.len());
        let candidates = select_diverse_sources(&results, source_limit);
        let sources = if let Some(runtime) = firecrawl_runtime.as_ref() {
            let started = *scrape_started.get_or_insert_with(Instant::now);
            let sources = self
                .complete_scraped_sources(
                    candidates,
                    prefetched_sources,
                    runtime,
                    deep_search,
                    operation_id,
                )
                .await;
            tracing::info!(
                target: "web_search::performance",
                operation_id,
                stage = "firecrawl",
                elapsed_ms = elapsed_millis(started),
                "adaptive Firecrawl stage completed"
            );
            sources
        } else {
            candidates.into_iter().map(source_not_requested).collect()
        };
        let scrape_elapsed_ms = scrape_started.map(elapsed_millis).unwrap_or(0);
        let scrape_success_count = sources
            .iter()
            .filter(|source| source.parse_status == WebSourceParseStatus::Success)
            .count();
        let scrape_failure_count = sources
            .iter()
            .filter(|source| source.parse_status == WebSourceParseStatus::Failed)
            .count();
        let scrape_not_requested_count = sources
            .iter()
            .filter(|source| source.parse_status == WebSourceParseStatus::NotRequested)
            .count();
        tracing::info!(
            target: "web_search::performance",
            operation_id,
            stage = "pipeline",
            search_elapsed_ms = search_output.elapsed_ms,
            scrape_elapsed_ms,
            total_elapsed_ms = elapsed_millis(pipeline_started),
            result_count = results.len(),
            source_count = sources.len(),
            raw_result_count = search_output.raw_result_count,
            attempted_queries = search_output.attempted_queries,
            successful_queries = search_output.successful_queries,
            search_rounds = search_output.rounds,
            search_stop_reason = search_output.stop_reason,
            deep_search,
            search_scrape_overlapped = should_prefetch,
            scrape_success_count,
            scrape_failure_count,
            scrape_not_requested_count,
            dominant_stage = if search_output.elapsed_ms >= scrape_elapsed_ms { "provider_search" } else { "firecrawl" },
            optimization_hint = if search_output.elapsed_ms >= scrape_elapsed_ms {
                "review_query_count_search_timeout_and_provider_latency"
            } else if scrape_failure_count > 0 {
                "review_firecrawl_timeout_failed_hosts_and_source_count"
            } else {
                "review_firecrawl_source_count_and_configured_concurrency"
            },
            "web search pipeline completed"
        );
        Ok(WebSearchOutput { results, sources })
    }

    async fn continue_adaptive_search(
        &self,
        context: AdaptiveSearchContext<'_>,
        mut progress: AdaptiveSearchProgress,
    ) -> AppResult<AdaptiveSearchOutput> {
        let mut raw_result_count = progress.query_results.iter().map(Vec::len).sum::<usize>();
        let mut rounds = 1usize;
        let stop_reason = loop {
            let aggregated = aggregate_query_results(&progress.query_results, usize::MAX);
            let coverage = search_coverage(&aggregated);
            let remaining_queries = context
                .queries
                .len()
                .saturating_sub(progress.attempted_queries);
            let (wave_size, decision) = next_search_wave_size(
                coverage,
                context.source_target,
                context.deep_search,
                progress.attempted_queries,
                remaining_queries,
            );
            tracing::info!(
                target: "web_search::performance",
                operation_id = context.operation_id,
                stage = "search_decision",
                round = rounds,
                attempted_queries = progress.attempted_queries,
                successful_queries = progress.query_results.len(),
                raw_result_count,
                unique_result_count = coverage.unique_results,
                duplicate_count = raw_result_count.saturating_sub(coverage.unique_results),
                independent_host_count = coverage.independent_hosts,
                usable_snippet_count = coverage.usable_snippets,
                source_target = context.source_target,
                deep_search = context.deep_search,
                next_concurrency = wave_size,
                decision,
                "adaptive web search decision completed"
            );
            if wave_size == 0 {
                break decision;
            }
            let Some(timeout) = remaining_duration(context.search_deadline) else {
                break "search_deadline_reached";
            };
            let next_query_index = progress.attempted_queries;
            let first = self.timed_provider_search(
                context.credentials,
                &context.queries[next_query_index],
                context.result_limit,
                timeout,
                context.operation_id,
                u8::try_from(next_query_index.saturating_add(1)).unwrap_or(u8::MAX),
            );
            if wave_size == 1 {
                progress.attempted_queries = progress.attempted_queries.saturating_add(1);
                match first.await {
                    Ok(results) => {
                        raw_result_count = raw_result_count.saturating_add(results.len());
                        progress.query_results.push(results);
                    }
                    Err(error) => progress.last_error = Some(error),
                }
            } else {
                let second_query_index = next_query_index.saturating_add(1);
                let second = self.timed_provider_search(
                    context.credentials,
                    &context.queries[second_query_index],
                    context.result_limit,
                    timeout,
                    context.operation_id,
                    u8::try_from(second_query_index.saturating_add(1)).unwrap_or(u8::MAX),
                );
                progress.attempted_queries = progress.attempted_queries.saturating_add(2);
                let (first, second) = tokio::join!(first, second);
                for result in [first, second] {
                    match result {
                        Ok(results) => {
                            raw_result_count = raw_result_count.saturating_add(results.len());
                            progress.query_results.push(results);
                        }
                        Err(error) => progress.last_error = Some(error),
                    }
                }
            }
            rounds = rounds.saturating_add(1);
            if remaining_duration(context.search_deadline).is_none() {
                tracing::warn!(
                    target: "web_search::performance",
                    operation_id = context.operation_id,
                    stage = "provider_search",
                    attempted_queries = progress.attempted_queries,
                    "adaptive search deadline reached; using partial results"
                );
                break "search_deadline_reached";
            }
        };
        if progress.query_results.is_empty() {
            return Err(progress.last_error.unwrap_or_else(|| {
                AppErrorDto::new("web_search.timeout", "联网搜索超时，请稍后重试")
            }));
        }
        let successful_queries = progress.query_results.len();
        let results =
            aggregate_query_results(&progress.query_results, usize::from(context.result_limit));
        Ok(AdaptiveSearchOutput {
            results,
            raw_result_count,
            attempted_queries: progress.attempted_queries,
            successful_queries,
            rounds,
            stop_reason,
            elapsed_ms: elapsed_millis(context.search_started),
        })
    }

    async fn timed_provider_search(
        &self,
        credentials: &WebSearchProviderCredentials,
        query: &str,
        result_limit: u8,
        timeout: Duration,
        operation_id: &str,
        query_index: u8,
    ) -> AppResult<Vec<UnifiedWebSearchResult>> {
        let started = Instant::now();
        let result = self
            .search_provider(credentials, query, result_limit, timeout)
            .await;
        match &result {
            Ok(results) => tracing::info!(
                target: "web_search::performance",
                operation_id,
                stage = "provider_query",
                query_index,
                query_bytes = query.len(),
                provider = credentials.provider.label(),
                elapsed_ms = elapsed_millis(started),
                result_count = results.len(),
                status = "success",
                "web search provider query completed"
            ),
            Err(error) => tracing::warn!(
                target: "web_search::performance",
                operation_id,
                stage = "provider_query",
                query_index,
                query_bytes = query.len(),
                provider = credentials.provider.label(),
                elapsed_ms = elapsed_millis(started),
                code = %error.code,
                status = "failed",
                "web search provider query failed"
            ),
        }
        result
    }

    pub fn shutdown(&self) {
        self.cancellation.cancel();
        self.search_slots.close();
        self.scrape_slots.close();
    }

    async fn search_provider(
        &self,
        credentials: &WebSearchProviderCredentials,
        query: &str,
        result_limit: u8,
        timeout: Duration,
    ) -> AppResult<Vec<UnifiedWebSearchResult>> {
        let (results, _) = self.provider_page(credentials, query, result_limit, timeout, None).await?;
        Ok(results.into_iter().take(usize::from(result_limit)).collect())
    }

    async fn provider_page(
        &self,
        credentials: &WebSearchProviderCredentials,
        query: &str,
        result_limit: u8,
        timeout: Duration,
        start: Option<u32>,
    ) -> AppResult<(Vec<UnifiedWebSearchResult>, Option<u32>)> {
        let _permit = self
            .search_slots
            .clone()
            .try_acquire_owned()
            .map_err(search_capacity_error)?;
        type ParseResults = fn(&Value) -> AppResult<Vec<UnifiedWebSearchResult>>;
        let (request, parse): (_, ParseResults) = match credentials.provider {
            WebSearchProviderKind::DuckDuckGo => {
                let request = self
                    .client
                    .post(&self.endpoints.duckduckgo)
                    .form(&[("q", query)]);
                let body = request_bytes_with(
                    request,
                    timeout,
                    MAX_SEARCH_RESPONSE_BYTES,
                    credentials.provider.label(),
                    self.cancellation.clone(),
                )
                .await?;
                return Ok((
                    normalize_and_limit(duckduckgo::parse(&body)?, usize::MAX),
                    None,
                ));
            }
            WebSearchProviderKind::Tavily => (
                self.client
                    .post(&self.endpoints.tavily)
                    .bearer_auth(credentials.required_api_key()?)
                    .json(&json!({
                        "query": query,
                        "search_depth": "basic",
                        "max_results": result_limit,
                        "include_answer": false,
                        "include_raw_content": false,
                        "include_images": false,
                        "include_usage": false
                    })),
                parse_tavily,
            ),
            WebSearchProviderKind::SerpApi => {
                let mut url = Url::parse(&self.endpoints.serpapi).map_err(|_| {
                    AppErrorDto::new("web_search.invalid_endpoint", "SerpApi 接口地址配置无效")
                })?;
                url.query_pairs_mut()
                    .append_pair("engine", "google")
                    .append_pair("q", query)
                    .append_pair("num", &usize::from(result_limit).max(10).to_string())
                    .append_pair("api_key", credentials.required_api_key()?);
                if let Some(offset) = start {
                    url.query_pairs_mut()
                        .append_pair("start", &offset.to_string());
                }
                (self.client.get(url), parse_serpapi)
            }
            WebSearchProviderKind::Exa => (
                self.client
                    .post(&self.endpoints.exa)
                    .header("x-api-key", credentials.required_api_key()?)
                    .json(&json!({
                        "query": query,
                        "type": "auto",
                        "numResults": result_limit,
                        "contents": { "highlights": true }
                    })),
                parse_exa,
            ),
        };
        let body = self
            .request_json(
                request,
                timeout,
                MAX_SEARCH_RESPONSE_BYTES,
                credentials.provider.label(),
            )
            .await?;
        let parsed = parse(&body)?;
        let next = (credentials.provider == WebSearchProviderKind::SerpApi)
            .then(|| serpapi_next_offset(&body, start.unwrap_or(0)))
            .flatten();
        Ok((normalize_and_limit(parsed, usize::MAX), next))
    }

    async fn complete_scraped_sources(
        &self,
        candidates: Vec<UnifiedWebSearchResult>,
        prefetched_sources: Vec<WebSearchSource>,
        runtime: &FirecrawlRuntime,
        deep_search: bool,
        operation_id: &str,
    ) -> Vec<WebSearchSource> {
        let prefetched_source_count = prefetched_sources.len();
        let mut prefetched = prefetched_sources
            .into_iter()
            .filter_map(|source| canonical_url(&source.result.url).map(|url| (url, source)))
            .collect::<HashMap<_, _>>();
        let mut output: Vec<Option<WebSearchSource>> = vec![None; candidates.len()];
        let mut missing = Vec::new();
        for (index, candidate) in candidates.iter().cloned().enumerate() {
            let source = canonical_url(&candidate.url)
                .and_then(|url| prefetched.remove(&url))
                .map(|mut source| {
                    source.result = candidate.clone();
                    source
                });
            if let Some(source) = source {
                output[index] = Some(source);
            } else {
                missing.push((index, candidate));
            }
        }
        let successful_prefetches = output
            .iter()
            .flatten()
            .filter(|source| source.parse_status == WebSourceParseStatus::Success)
            .count();
        let reused_prefetches = output.iter().flatten().count();
        let desired_successes = if deep_search {
            candidates.len()
        } else {
            MIN_SIMPLE_FULL_TEXT_SOURCES.min(candidates.len())
        };
        let remaining_success_goal = desired_successes
            .saturating_sub(successful_prefetches)
            .min(missing.len());
        tracing::info!(
            target: "web_search::performance",
            operation_id,
            stage = "firecrawl_plan",
            deep_search,
            candidate_count = candidates.len(),
            desired_full_text_sources = desired_successes,
            prefetched_source_count,
            reused_prefetch_count = reused_prefetches,
            discarded_prefetch_count = prefetched_source_count.saturating_sub(reused_prefetches),
            successful_prefetch_count = successful_prefetches,
            remaining_source_count = missing.len(),
            remaining_success_goal,
            max_concurrency = runtime.concurrency,
            "adaptive Firecrawl plan prepared"
        );
        let missing_results = missing
            .iter()
            .map(|(_, result)| result.clone())
            .collect::<Vec<_>>();
        let scraped = self
            .scrape_sources(
                missing_results,
                runtime,
                remaining_success_goal,
                operation_id,
            )
            .await;
        for ((index, _), source) in missing.into_iter().zip(scraped) {
            output[index] = Some(source);
        }
        output
            .into_iter()
            .enumerate()
            .map(|(index, source)| {
                source.unwrap_or_else(|| source_not_requested(candidates[index].clone()))
            })
            .collect()
    }

    async fn scrape_sources(
        &self,
        candidates: Vec<UnifiedWebSearchResult>,
        runtime: &FirecrawlRuntime,
        success_goal: usize,
        operation_id: &str,
    ) -> Vec<WebSearchSource> {
        let success_goal = success_goal.min(candidates.len());
        if success_goal == 0 {
            tracing::info!(
                target: "web_search::performance",
                operation_id,
                stage = "firecrawl_early_stop",
                skipped_source_count = candidates.len(),
                reason = "enough_prefetched_sources",
                "Firecrawl skipped remaining sources after reaching the evidence target"
            );
            return candidates.into_iter().map(source_not_requested).collect();
        }
        let mut tasks = JoinSet::new();
        let mut output: Vec<Option<WebSearchSource>> = vec![None; candidates.len()];
        let mut next = 0usize;
        let mut success_count = 0usize;
        let adaptive_tail = success_goal < candidates.len();

        while next < candidates.len() || !tasks.is_empty() {
            let desired_in_flight = if adaptive_tail {
                success_goal
                    .saturating_sub(success_count)
                    .saturating_add(1)
                    .min(runtime.concurrency)
            } else {
                runtime.concurrency
            };
            while next < candidates.len() && tasks.len() < desired_in_flight {
                let index = next;
                next += 1;
                let result = candidates[index].clone();
                let source_host = source_host_for_log(&result.url);
                let permit = match self.scrape_slots.clone().try_acquire_owned() {
                    Ok(permit) => permit,
                    Err(error) => {
                        let error = scrape_capacity_error(error);
                        tracing::warn!(
                            target: "web_search::performance",
                            operation_id,
                            stage = "firecrawl_source",
                            source_index = result.position,
                            source_host,
                            elapsed_ms = 0_u64,
                            code = %error.code,
                            status = "failed",
                            "Firecrawl source capacity was unavailable"
                        );
                        output[index] = Some(source_failed(result, error.code));
                        continue;
                    }
                };
                let client = self.client.clone();
                let endpoint = self.endpoints.firecrawl.clone();
                let cancellation = self.cancellation.clone();
                let key = runtime.api_key.clone();
                let timeout_ms = runtime.scrape_timeout_ms;
                let operation_id = operation_id.to_string();
                tasks.spawn(async move {
                    let _permit = permit;
                    let started = Instant::now();
                    let response = scrape_url_with(
                        client,
                        endpoint,
                        cancellation,
                        key.as_str(),
                        &result.url,
                        timeout_ms,
                    )
                    .await;
                    (
                        index,
                        result,
                        source_host,
                        operation_id,
                        elapsed_millis(started),
                        response,
                    )
                });
            }

            if let Some(joined) = tasks.join_next().await {
                match joined {
                    Ok((index, result, source_host, operation_id, elapsed_ms, response)) => {
                        output[index] = Some(match response {
                            Ok(content) => {
                                success_count = success_count.saturating_add(1);
                                tracing::info!(
                                    target: "web_search::performance",
                                    operation_id,
                                    stage = "firecrawl_source",
                                    source_index = result.position,
                                    source_host,
                                    elapsed_ms,
                                    content_bytes = content.len(),
                                    status = "success",
                                    "Firecrawl source extraction completed"
                                );
                                source_success(result, content)
                            }
                            Err(error) => {
                                tracing::warn!(
                                    target: "web_search::performance",
                                    operation_id,
                                    stage = "firecrawl_source",
                                    source_index = result.position,
                                    source_host,
                                    elapsed_ms,
                                    code = %error.code,
                                    status = "failed",
                                    "Firecrawl source extraction failed; using search snippet"
                                );
                                source_failed(result, error.code)
                            }
                        });
                    }
                    Err(error) => tracing::warn!(
                        target: "web_search::performance",
                        operation_id,
                        stage = "firecrawl_source",
                        error = %error,
                        status = "worker_failed",
                        "Firecrawl extraction worker terminated unexpectedly"
                    ),
                }
            }
            if adaptive_tail && success_count >= success_goal {
                let skipped_source_count = output.iter().filter(|source| source.is_none()).count();
                tasks.abort_all();
                while tasks.join_next().await.is_some() {}
                tracing::info!(
                    target: "web_search::performance",
                    operation_id,
                    stage = "firecrawl_early_stop",
                    success_goal,
                    success_count,
                    skipped_source_count,
                    reason = "full_text_target_reached",
                    "Firecrawl cancelled its tail after enough full-text sources completed"
                );
                break;
            }
        }

        output
            .into_iter()
            .enumerate()
            .map(|(index, source)| {
                source.unwrap_or_else(|| source_not_requested(candidates[index].clone()))
            })
            .collect()
    }

    async fn scrape_url(
        &self,
        api_key: &Zeroizing<String>,
        url: &str,
        timeout_ms: u32,
    ) -> AppResult<String> {
        let _permit = self
            .scrape_slots
            .clone()
            .try_acquire_owned()
            .map_err(scrape_capacity_error)?;
        scrape_url_with(
            self.client.clone(),
            self.endpoints.firecrawl.clone(),
            self.cancellation.clone(),
            api_key.as_str(),
            url,
            timeout_ms,
        )
        .await
    }

    async fn request_json(
        &self,
        request: RequestBuilder,
        timeout: Duration,
        max_bytes: usize,
        provider_label: &'static str,
    ) -> AppResult<Value> {
        request_json_with(
            request,
            timeout,
            max_bytes,
            provider_label,
            self.cancellation.clone(),
        )
        .await
    }
}

async fn scrape_url_with(
    client: Client,
    endpoint: String,
    cancellation: CancellationToken,
    api_key: &str,
    url: &str,
    timeout_ms: u32,
) -> AppResult<String> {
    let parsed_url = Url::parse(url).map_err(|_| {
        AppErrorDto::new("web_search.invalid_source_url", "搜索结果包含无效网页地址")
    })?;
    if !matches!(parsed_url.scheme(), "http" | "https") {
        return Err(AppErrorDto::new(
            "web_search.invalid_source_url",
            "搜索结果网页地址协议不受支持",
        ));
    }
    let request = client.post(endpoint).bearer_auth(api_key).json(&json!({
        "url": parsed_url.as_str(),
        "formats": ["markdown"],
        "onlyMainContent": true,
        "removeBase64Images": true,
        "timeout": timeout_ms
    }));
    let body = request_json_with(
        request,
        Duration::from_millis(u64::from(timeout_ms)),
        MAX_FIRECRAWL_RESPONSE_BYTES,
        "Firecrawl",
        cancellation,
    )
    .await?;
    if body.get("success").and_then(Value::as_bool) != Some(true) {
        return Err(AppErrorDto::new(
            "web_search.firecrawl_rejected",
            "Firecrawl 未能解析该网页",
        ));
    }
    let markdown = body
        .pointer("/data/markdown")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AppErrorDto::new(
                "web_search.firecrawl_empty_response",
                "Firecrawl 未返回网页正文",
            )
        })?;
    Ok(truncate_utf8_bytes(markdown, MAX_SOURCE_CONTENT_BYTES))
}

async fn request_json_with(
    request: RequestBuilder,
    timeout: Duration,
    max_bytes: usize,
    provider_label: &'static str,
    cancellation: CancellationToken,
) -> AppResult<Value> {
    let raw = request_bytes_with(request, timeout, max_bytes, provider_label, cancellation).await?;
    serde_json::from_slice(&raw).map_err(|_| {
        AppErrorDto::new("web_search.invalid_response", "联网搜索服务返回了无效 JSON")
    })
}

async fn request_bytes_with(
    request: RequestBuilder,
    timeout: Duration,
    max_bytes: usize,
    provider_label: &'static str,
    cancellation: CancellationToken,
) -> AppResult<Vec<u8>> {
    let operation = async move {
        let mut response = request.send().await.map_err(|error| {
            if error.is_timeout() {
                AppErrorDto::new("web_search.timeout", "联网搜索请求超时").retryable()
            } else {
                AppErrorDto::new("web_search.network_failed", "无法连接联网搜索服务").retryable()
            }
        })?;
        let status = response.status();
        if provider_label == WebSearchProviderKind::DuckDuckGo.label()
            && matches!(status, StatusCode::ACCEPTED | StatusCode::FORBIDDEN)
        {
            return Err(duckduckgo::access_blocked());
        }
        if response
            .content_length()
            .is_some_and(|length| length > max_bytes as u64)
        {
            return Err(AppErrorDto::new(
                "web_search.response_too_large",
                "联网搜索服务响应超过大小限制",
            ));
        }
        let mut raw = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| {
            AppErrorDto::new("web_search.response_read_failed", "无法读取联网搜索响应").retryable()
        })? {
            if raw.len().saturating_add(chunk.len()) > max_bytes {
                return Err(AppErrorDto::new(
                    "web_search.response_too_large",
                    "联网搜索服务响应超过大小限制",
                ));
            }
            raw.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            return Err(provider_status_error(status, provider_label));
        }
        Ok(raw)
    };

    tokio::select! {
        _ = cancellation.cancelled() => Err(AppErrorDto::new(
            "web_search.cancelled",
            "联网搜索已取消",
        )),
        result = tokio::time::timeout(timeout, operation) => result.map_err(|_| {
            AppErrorDto::new("web_search.timeout", "联网搜索请求超时").retryable()
        })?,
    }
}

fn parse_tavily(body: &Value) -> AppResult<Vec<UnifiedWebSearchResult>> {
    let results = body
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| AppErrorDto::new("web_search.invalid_response", "Tavily 返回格式无效"))?;
    Ok(results
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            result_from_fields(
                WebSearchProviderKind::Tavily,
                index,
                item.get("title").and_then(Value::as_str),
                item.get("url").and_then(Value::as_str),
                item.get("content").and_then(Value::as_str),
                item.get("published_date").and_then(Value::as_str),
                item.get("score").and_then(Value::as_f64),
            )
        })
        .collect())
}

fn serpapi_next_offset(body: &Value, current: u32) -> Option<u32> {
    let next = Url::parse(body.pointer("/serpapi_pagination/next")?.as_str()?).ok()?;
    next.query_pairs()
        .find(|(name, _)| name == "start")?
        .1.parse::<u32>().ok().filter(|next| *next > current)
}

fn parse_serpapi(body: &Value) -> AppResult<Vec<UnifiedWebSearchResult>> {
    if let Some(error) = body.get("error").and_then(Value::as_str) {
        let normalized = error.to_ascii_lowercase();
        if normalized.contains("api key") {
            return Err(AppErrorDto::new(
                "web_search.authentication_failed",
                "SerpApi 鉴权失败，请检查 API Key",
            ));
        }
        if normalized.contains("rate") || normalized.contains("run out") {
            return Err(AppErrorDto::new(
                "web_search.rate_limited",
                "SerpApi 免费次数或请求频率已达到限制",
            )
            .retryable());
        }
        return Err(AppErrorDto::new(
            "web_search.request_rejected",
            "SerpApi 拒绝了搜索请求",
        ));
    }
    let results = body
        .get("organic_results")
        .and_then(Value::as_array)
        .ok_or_else(|| AppErrorDto::new("web_search.invalid_response", "SerpApi 返回格式无效"))?;
    Ok(results
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            result_from_fields(
                WebSearchProviderKind::SerpApi,
                index,
                item.get("title").and_then(Value::as_str),
                item.get("link").and_then(Value::as_str),
                item.get("snippet").and_then(Value::as_str),
                item.get("date").and_then(Value::as_str),
                None,
            )
        })
        .collect())
}

fn parse_exa(body: &Value) -> AppResult<Vec<UnifiedWebSearchResult>> {
    if body.get("error").is_some() {
        let tag = body.get("tag").and_then(Value::as_str).unwrap_or_default();
        return Err(match tag {
            "INVALID_API_KEY" => AppErrorDto::new(
                "web_search.authentication_failed",
                "Exa 鉴权失败，请检查 API Key",
            ),
            "RATE_LIMIT_EXCEEDED" => {
                AppErrorDto::new("web_search.rate_limited", "Exa 请求频率已达到限制").retryable()
            }
            _ => AppErrorDto::new("web_search.request_rejected", "Exa 拒绝了搜索请求"),
        });
    }
    let results = body
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| AppErrorDto::new("web_search.invalid_response", "Exa 返回格式无效"))?;
    Ok(results
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let snippet = item
                .get("highlights")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .filter(|value| !value.trim().is_empty())
                .or_else(|| {
                    item.get("summary")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .or_else(|| item.get("text").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_default();
            result_from_fields(
                WebSearchProviderKind::Exa,
                index,
                item.get("title").and_then(Value::as_str),
                item.get("url").and_then(Value::as_str),
                Some(&snippet),
                item.get("publishedDate").and_then(Value::as_str),
                item.get("score").and_then(Value::as_f64),
            )
        })
        .collect())
}

fn result_from_fields(
    provider: WebSearchProviderKind,
    index: usize,
    title: Option<&str>,
    url: Option<&str>,
    snippet: Option<&str>,
    published_at: Option<&str>,
    score: Option<f64>,
) -> Option<UnifiedWebSearchResult> {
    let title = title?.trim();
    let url = url?.trim();
    if title.is_empty() || title.len() > MAX_TITLE_BYTES || url.len() > MAX_URL_BYTES {
        return None;
    }
    let parsed = Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    Some(UnifiedWebSearchResult {
        provider,
        position: u16::try_from(index.saturating_add(1)).unwrap_or(u16::MAX),
        title: title.to_owned(),
        url: parsed.to_string(),
        snippet: truncate_utf8_bytes(snippet.unwrap_or_default().trim(), MAX_SNIPPET_BYTES),
        published_at: published_at
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        score: score.filter(|value| value.is_finite()),
    })
}

fn normalize_and_limit(
    results: Vec<UnifiedWebSearchResult>,
    limit: usize,
) -> Vec<UnifiedWebSearchResult> {
    let mut seen = HashSet::new();
    let mut normalized = Vec::new();
    for mut result in results {
        let Some(key) = canonical_url(&result.url) else {
            continue;
        };
        if !seen.insert(key) {
            continue;
        }
        result.position = u16::try_from(normalized.len().saturating_add(1)).unwrap_or(u16::MAX);
        normalized.push(result);
        if normalized.len() == limit {
            break;
        }
    }
    normalized
}

fn aggregate_query_results(
    query_results: &[Vec<UnifiedWebSearchResult>],
    limit: usize,
) -> Vec<UnifiedWebSearchResult> {
    let mut indexes: HashMap<String, usize> = HashMap::new();
    let mut aggregated: Vec<AggregatedSearchResult> = Vec::new();
    let mut first_seen = 0usize;
    for results in query_results {
        for result in results {
            let Some(key) = canonical_url(&result.url) else {
                continue;
            };
            let reciprocal_rank_score = 1.0 / (60.0 + f64::from(result.position.max(1)));
            if let Some(index) = indexes.get(&key).copied() {
                let existing = &mut aggregated[index];
                existing.reciprocal_rank_score += reciprocal_rank_score;
                existing.query_hits = existing.query_hits.saturating_add(1);
                if existing.result.snippet.is_empty() && !result.snippet.is_empty() {
                    existing.result.snippet = result.snippet.clone();
                }
                if existing.result.published_at.is_none() {
                    existing.result.published_at = result.published_at.clone();
                }
            } else {
                indexes.insert(key, aggregated.len());
                aggregated.push(AggregatedSearchResult {
                    result: result.clone(),
                    reciprocal_rank_score,
                    query_hits: 1,
                    first_seen,
                });
                first_seen = first_seen.saturating_add(1);
            }
        }
    }
    aggregated.sort_by(|left, right| {
        right
            .query_hits
            .cmp(&left.query_hits)
            .then_with(|| {
                right
                    .reciprocal_rank_score
                    .total_cmp(&left.reciprocal_rank_score)
            })
            .then_with(|| left.first_seen.cmp(&right.first_seen))
    });
    aggregated
        .into_iter()
        .take(limit)
        .enumerate()
        .map(|(index, mut aggregated)| {
            aggregated.result.position = u16::try_from(index.saturating_add(1)).unwrap_or(u16::MAX);
            aggregated.result
        })
        .collect()
}

fn search_coverage(results: &[UnifiedWebSearchResult]) -> SearchCoverage {
    let independent_hosts = results
        .iter()
        .filter_map(|result| {
            Url::parse(&result.url)
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
        })
        .collect::<HashSet<_>>()
        .len();
    SearchCoverage {
        unique_results: results.len(),
        independent_hosts,
        usable_snippets: results
            .iter()
            .filter(|result| !result.snippet.trim().is_empty())
            .count(),
    }
}

fn next_search_wave_size(
    coverage: SearchCoverage,
    source_target: usize,
    deep_search: bool,
    attempted_queries: usize,
    remaining_queries: usize,
) -> (usize, &'static str) {
    if remaining_queries == 0 {
        return (0, "query_candidates_exhausted");
    }
    if deep_search && attempted_queries < 2 {
        return (
            remaining_queries.min(MAX_ACTIVE_SEARCHES),
            "expand_deep_minimum",
        );
    }
    let host_target = source_target.min(3);
    let snippet_target = source_target.saturating_mul(3).div_ceil(4);
    if coverage.unique_results >= source_target
        && coverage.independent_hosts >= host_target
        && coverage.usable_snippets >= snippet_target
    {
        return (0, "coverage_sufficient");
    }
    let missing_evidence = source_target
        .saturating_sub(coverage.unique_results)
        .max(host_target.saturating_sub(coverage.independent_hosts))
        .max(snippet_target.saturating_sub(coverage.usable_snippets))
        .max(1);
    (
        missing_evidence
            .min(remaining_queries)
            .min(MAX_ACTIVE_SEARCHES),
        "expand_insufficient_coverage",
    )
}

fn select_diverse_sources(
    results: &[UnifiedWebSearchResult],
    limit: usize,
) -> Vec<UnifiedWebSearchResult> {
    let mut selected = Vec::new();
    let mut selected_urls = HashSet::new();
    let mut selected_hosts = HashSet::new();
    for result in results {
        let Some(host) = Url::parse(&result.url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
        else {
            continue;
        };
        if !selected_hosts.insert(host) {
            continue;
        }
        if let Some(url) = canonical_url(&result.url) {
            selected_urls.insert(url);
        }
        selected.push(result.clone());
        if selected.len() == limit {
            return selected;
        }
    }
    for result in results {
        let Some(url) = canonical_url(&result.url) else {
            continue;
        };
        if !selected_urls.insert(url) {
            continue;
        }
        selected.push(result.clone());
        if selected.len() == limit {
            break;
        }
    }
    selected
}

fn remaining_duration(deadline: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|remaining| !remaining.is_zero())
}

fn canonical_url(value: &str) -> Option<String> {
    let mut url = Url::parse(value).ok()?;
    url.set_fragment(None);
    Some(url.to_string())
}

fn source_host_for_log(value: &str) -> String {
    Url::parse(value)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "unknown".to_string())
}

fn source_not_requested(result: UnifiedWebSearchResult) -> WebSearchSource {
    WebSearchSource {
        content: result.snippet.clone(),
        result,
        content_origin: WebSourceContentOrigin::SearchSnippet,
        parse_status: WebSourceParseStatus::NotRequested,
        parse_error_code: None,
    }
}

fn llm_source_limit(settings: &WebSearchSettings, result_count: usize) -> usize {
    usize::from(settings.max_sources_for_llm)
        .min(usize::from(settings.result_limit))
        .min(result_count)
}

fn source_success(result: UnifiedWebSearchResult, content: String) -> WebSearchSource {
    WebSearchSource {
        result,
        content,
        content_origin: WebSourceContentOrigin::FirecrawlMarkdown,
        parse_status: WebSourceParseStatus::Success,
        parse_error_code: None,
    }
}

fn source_failed(result: UnifiedWebSearchResult, error_code: String) -> WebSearchSource {
    WebSearchSource {
        content: result.snippet.clone(),
        result,
        content_origin: WebSourceContentOrigin::SearchSnippet,
        parse_status: WebSourceParseStatus::Failed,
        parse_error_code: Some(error_code),
    }
}

fn validate_query(query: &str) -> AppResult<&str> {
    let query = query.trim();
    if query.is_empty() || query.len() > 4_096 || query.chars().any(char::is_control) {
        return Err(AppErrorDto::new(
            "web_search.invalid_query",
            "搜索内容必须为 1 到 4096 字节的单行文本",
        )
        .with_field("query"));
    }
    Ok(query)
}

fn provider_status_error(status: StatusCode, provider_label: &'static str) -> AppErrorDto {
    match status.as_u16() {
        401 | 403 => AppErrorDto::new(
            "web_search.authentication_failed",
            format!("{provider_label} 鉴权失败，请检查 API Key"),
        ),
        408 => AppErrorDto::new("web_search.timeout", "联网搜索请求超时").retryable(),
        429 => AppErrorDto::new(
            "web_search.rate_limited",
            format!("{provider_label} 免费次数或请求频率已达到限制"),
        )
        .retryable(),
        500..=599 => AppErrorDto::new(
            "web_search.provider_unavailable",
            format!("{provider_label} 暂时不可用"),
        )
        .retryable(),
        _ => AppErrorDto::new(
            "web_search.request_rejected",
            format!("{provider_label} 拒绝了请求"),
        ),
    }
}

fn search_capacity_error(error: TryAcquireError) -> AppErrorDto {
    match error {
        TryAcquireError::NoPermits => {
            AppErrorDto::new("web_search.busy", "联网搜索任务已达到并发上限，请稍后重试")
                .retryable()
        }
        TryAcquireError::Closed => {
            AppErrorDto::new("web_search.shutting_down", "应用正在退出，无法开始联网搜索")
        }
    }
}

fn scrape_capacity_error(error: TryAcquireError) -> AppErrorDto {
    match error {
        TryAcquireError::NoPermits => {
            AppErrorDto::new("web_search.scrape_busy", "正文解析任务已达到并发上限").retryable()
        }
        TryAcquireError::Closed => {
            AppErrorDto::new("web_search.shutting_down", "应用正在退出，无法开始正文解析")
        }
    }
}

fn truncate_utf8_bytes(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let end = value
        .char_indices()
        .map(|(index, _)| index)
        .take_while(|index| *index <= max_bytes)
        .last()
        .unwrap_or(0);
    value[..end].to_owned()
}

fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::task::JoinHandle;

    use crate::infrastructure::database::Persistence;
    use crate::infrastructure::protection::TestDataProtector;
    use crate::modules::web_search::domain::WebSearchApiKeyChange;

    #[path = "search_paths_benchmark.rs"]
    mod search_paths_benchmark;

    const TAVILY_FIXTURE: &str = include_str!("../../../tests/fixtures/web-search/tavily.json");
    const SERPAPI_FIXTURE: &str = include_str!("../../../tests/fixtures/web-search/serpapi.json");
    const EXA_FIXTURE: &str = include_str!("../../../tests/fixtures/web-search/exa.json");
    const FIRECRAWL_FIXTURE: &str =
        include_str!("../../../tests/fixtures/web-search/firecrawl.json");

    async fn service_with_endpoint(endpoint: &str) -> (tempfile::TempDir, WebSearchService) {
        let directory = tempfile::tempdir().expect("create temporary directory");
        let persistence = Persistence::for_test(
            &directory.path().join("web-search-service.sqlite3"),
            Arc::new(TestDataProtector),
        )
        .await;
        let repository = WebSearchRepository::from_persistence(&persistence);
        let mut service = WebSearchService::new(repository).expect("create service");
        service.endpoints = WebSearchEndpoints {
            tavily: endpoint.into(),
            serpapi: endpoint.into(),
            exa: endpoint.into(),
            duckduckgo: endpoint.into(),
            firecrawl: endpoint.into(),
        };
        (directory, service)
    }

    async fn serve_once(
        status: &'static str,
        body: impl Into<Vec<u8>>,
        delay: Duration,
    ) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let address = listener.local_addr().expect("mock server address");
        let body = body.into();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept request");
            let request = read_http_request(&mut socket).await;
            tokio::time::sleep(delay).await;
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.write_all(&body).await;
            request
        });
        (format!("http://{address}/api"), task)
    }

    async fn read_http_request(socket: &mut TcpStream) -> String {
        let mut request = Vec::new();
        let mut chunk = [0_u8; 4_096];
        loop {
            let count = socket.read(&mut chunk).await.expect("read request");
            if count == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..count]);
            let Some(header_end) = request.windows(4).position(|value| value == b"\r\n\r\n") else {
                continue;
            };
            let headers = String::from_utf8_lossy(&request[..header_end]);
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            if request.len() >= header_end + 4 + content_length {
                break;
            }
        }
        String::from_utf8_lossy(&request).into_owned()
    }

    async fn serve_scrape_batch(expected_requests: usize) -> (String, JoinHandle<usize>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind scrape mock server");
        let address = listener.local_addr().expect("scrape mock address");
        let task = tokio::spawn(async move {
            let active = Arc::new(AtomicUsize::new(0));
            let maximum = Arc::new(AtomicUsize::new(0));
            let mut tasks = JoinSet::new();
            for _ in 0..expected_requests {
                let (mut socket, _) = listener.accept().await.expect("accept scrape request");
                let active = active.clone();
                let maximum = maximum.clone();
                tasks.spawn(async move {
                    let request = read_http_request(&mut socket).await;
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    maximum.fetch_max(current, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    let body = if request.contains("/failed") {
                        r#"{"success":false}"#
                    } else {
                        FIRECRAWL_FIXTURE
                    };
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
            while tasks.join_next().await.is_some() {}
            maximum.load(Ordering::SeqCst)
        });
        (format!("http://{address}/v2/scrape"), task)
    }

    async fn serve_search_batch(
        expected_requests: usize,
    ) -> (String, JoinHandle<(usize, Vec<String>)>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind search mock server");
        let address = listener.local_addr().expect("search mock address");
        let task = tokio::spawn(async move {
            let active = Arc::new(AtomicUsize::new(0));
            let maximum = Arc::new(AtomicUsize::new(0));
            let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
            let mut tasks = JoinSet::new();
            for _ in 0..expected_requests {
                let (mut socket, _) = listener.accept().await.expect("accept search request");
                let active = active.clone();
                let maximum = maximum.clone();
                let requests = requests.clone();
                tasks.spawn(async move {
                    let request = read_http_request(&mut socket).await;
                    requests.lock().expect("request lock").push(request);
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    maximum.fetch_max(current, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        TAVILY_FIXTURE.len(),
                        TAVILY_FIXTURE
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
            while tasks.join_next().await.is_some() {}
            let requests = Arc::try_unwrap(requests)
                .expect("all request owners released")
                .into_inner()
                .expect("request lock");
            (maximum.load(Ordering::SeqCst), requests)
        });
        (format!("http://{address}/search"), task)
    }

    #[test]
    fn three_provider_shapes_normalize_to_the_same_contract() {
        let tavily =
            parse_tavily(&serde_json::from_str(TAVILY_FIXTURE).expect("valid Tavily fixture"))
                .expect("parse Tavily");
        let serpapi =
            parse_serpapi(&serde_json::from_str(SERPAPI_FIXTURE).expect("valid SerpApi fixture"))
                .expect("parse SerpApi");
        let exa = parse_exa(&serde_json::from_str(EXA_FIXTURE).expect("valid Exa fixture"))
            .expect("parse Exa");

        for results in [&tavily, &serpapi, &exa] {
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].position, 1);
            assert_eq!(results[0].title, "OpenAI");
            assert_eq!(results[0].url, "https://openai.com/");
            assert!(!results[0].snippet.is_empty());
        }
        assert_eq!(tavily[0].provider, WebSearchProviderKind::Tavily);
        assert_eq!(serpapi[0].provider, WebSearchProviderKind::SerpApi);
        assert_eq!(exa[0].provider, WebSearchProviderKind::Exa);
    }

    #[tokio::test]
    async fn serpapi_research_page_sends_only_the_offset_to_the_configured_endpoint() {
        let mut body: Value = serde_json::from_str(SERPAPI_FIXTURE).unwrap();
        body["serpapi_pagination"] = json!({
            "next": "https://serpapi.com/search.json?start=30&api_key=must-not-forward",
        });
        let (endpoint, captured) = serve_once("200 OK", body.to_string(), Duration::ZERO).await;
        let (_dir, service) = service_with_endpoint(&endpoint).await;
        let credentials = WebSearchProviderCredentials {
            provider: WebSearchProviderKind::SerpApi,
            api_key: Some(Zeroizing::new("fixture-api-key".into())),
        };
        let (rows, next) = service.provider_page(&credentials, "fixture query", 4, Duration::from_secs(2), Some(20)).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(next, Some(30));
        let request = captured.await.unwrap();
        assert!(request.contains("start=20"));
        assert!(request.contains("api_key=fixture-api-key"));
        assert!(!request.contains("must-not-forward"));
        assert_eq!(serpapi_next_offset(&body, 30), None);
    }

    #[tokio::test]
    async fn provider_requests_use_expected_authentication_and_parameters() {
        let cases = [
            (
                WebSearchProviderKind::Tavily,
                TAVILY_FIXTURE,
                "Authorization: Bearer test-secret",
            ),
            (WebSearchProviderKind::SerpApi, SERPAPI_FIXTURE, ""),
            (
                WebSearchProviderKind::Exa,
                EXA_FIXTURE,
                "x-api-key: test-secret",
            ),
        ];

        for (provider, fixture, expected_header) in cases {
            let (endpoint, captured) = serve_once("200 OK", fixture, Duration::ZERO).await;
            let (_directory, service) = service_with_endpoint(&endpoint).await;
            let credentials = WebSearchProviderCredentials {
                provider,
                api_key: Some(Zeroizing::new("test-secret".into())),
            };
            let results = service
                .search_provider(&credentials, "fixture query", 2, Duration::from_secs(1))
                .await
                .expect("provider request succeeds");
            assert_eq!(results.len(), 1);
            let request = captured.await.expect("capture request");
            let lower = request.to_ascii_lowercase();

            match provider {
                WebSearchProviderKind::Tavily => {
                    assert!(request.starts_with("POST /api HTTP/1.1"));
                    assert!(lower.contains(&expected_header.to_ascii_lowercase()));
                    assert!(request.contains("\"search_depth\":\"basic\""));
                    assert!(request.contains("\"max_results\":2"));
                    assert!(request.contains("\"query\":\"fixture query\""));
                }
                WebSearchProviderKind::SerpApi => {
                    let target = request
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .expect("request target");
                    let url = Url::parse(&format!("http://localhost{target}"))
                        .expect("parse request target");
                    let parameters: HashMap<_, _> = url.query_pairs().into_owned().collect();
                    assert_eq!(parameters.get("engine").map(String::as_str), Some("google"));
                    assert_eq!(
                        parameters.get("q").map(String::as_str),
                        Some("fixture query")
                    );
                    assert_eq!(parameters.get("num").map(String::as_str), Some("10"));
                    assert_eq!(
                        parameters.get("api_key").map(String::as_str),
                        Some("test-secret")
                    );
                    assert!(!lower.contains("authorization:"));
                }
                WebSearchProviderKind::DuckDuckGo => unreachable!("tested separately"),
                WebSearchProviderKind::Exa => {
                    assert!(request.starts_with("POST /api HTTP/1.1"));
                    assert!(lower.contains(&expected_header.to_ascii_lowercase()));
                    assert!(request.contains("\"numResults\":2"));
                    assert!(request.contains("\"highlights\":true"));
                }
            }
        }
    }

    #[tokio::test]
    async fn duckduckgo_searches_without_a_key_or_connection_test() {
        const FIXTURE: &str = r#"
          <div class="result web-result result--ad">
            <a class="result__a" href="https://ads.example.org/">Advertisement</a>
          </div>
          <div class="web-result result">
            <div class="result__body">
              <h2><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.org%2Fdocs%3Fa%3D1%26b%3D2&amp;rut=fixture">
                Example <b>&amp; docs</b>
              </a></h2>
              <a class="result__snippet">A <b>matched</b> description.</a>
            </div>
          </div>
          <div class="web-result">
            <a class="result__a" href="https://example.net/">Direct result</a>
          </div>"#;
        let (endpoint, captured) = serve_once("200 OK", FIXTURE, Duration::ZERO).await;
        let (_directory, service) = service_with_endpoint(&endpoint).await;
        let provider = WebSearchProviderKind::DuckDuckGo;
        let update = |enabled, api_key_change| UpdateWebSearchProviderRequest {
            provider,
            enabled,
            api_key_change,
        };
        service
            .update_provider(update(true, WebSearchApiKeyChange::Unchanged))
            .await
            .expect("keyless provider can be enabled before testing");
        let error = service
            .update_provider(update(
                false,
                WebSearchApiKeyChange::Replace {
                    value: "must-not-send".into(),
                },
            ))
            .await
            .expect_err("keyless provider cannot store a credential");
        assert_eq!(error.code, "web_search.api_key_unsupported");
        let error = service
            .test_provider(TestWebSearchProviderRequest {
                provider,
                api_key: None,
            })
            .await
            .expect_err("a standalone test must not consume the search fixture");
        assert_eq!(error.code, "web_search.provider_test_unsupported");
        let settings = service
            .update_preferences(UpdateWebSearchPreferencesRequest {
                default_provider: Some(provider),
                result_limit: 2,
                search_timeout_ms: 3_000,
            })
            .await
            .expect("set DuckDuckGo as default without testing");
        assert_eq!(settings.default_provider, Some(provider));
        let eligible: Vec<_> = settings
            .providers
            .iter()
            .filter(|connection| connection.is_eligible())
            .collect();
        assert_eq!(eligible.len(), 1);
        assert_eq!(eligible[0].provider, provider);
        assert!(!eligible[0].has_api_key);
        assert!(eligible[0].last_tested_at.is_none());

        let result = service
            .search_with_sources("猫 & dogs")
            .await
            .expect("search");
        assert_eq!(result.results.len(), 2);
        assert_eq!(result.results[0].provider, provider);
        assert_eq!(result.results[0].title, "Example & docs");
        assert_eq!(result.results[0].url, "https://example.org/docs?a=1&b=2");
        assert_eq!(result.results[1].url, "https://example.net/");
        assert_eq!(result.sources[0].content, "A matched description.");
        let request = captured.await.expect("capture query").to_ascii_lowercase();
        assert!(request.starts_with("post /api http/1.1"));
        assert!(request.ends_with("q=%e7%8c%ab+%26+dogs"));
        assert!(!request.contains("authorization:"));
        assert!(!request.contains("api_key"));
    }

    #[tokio::test]
    async fn duckduckgo_distinguishes_blocked_unrecognized_and_empty_pages() {
        for (status, body, code) in [
            (
                "200 OK",
                r#"<form id="challenge-form"></form>"#,
                Some("web_search.provider_access_blocked"),
            ),
            (
                "202 Accepted",
                "",
                Some("web_search.provider_access_blocked"),
            ),
            (
                "403 Forbidden",
                "",
                Some("web_search.provider_access_blocked"),
            ),
            (
                "200 OK",
                "<html>Unknown page</html>",
                Some("web_search.invalid_response"),
            ),
            (
                "200 OK",
                r#"<div class="result web-result result--no-result">No results.</div>"#,
                None,
            ),
        ] {
            let (endpoint, request) = serve_once(status, body, Duration::ZERO).await;
            let (_directory, service) = service_with_endpoint(&endpoint).await;
            let credentials = WebSearchProviderCredentials {
                provider: WebSearchProviderKind::DuckDuckGo,
                api_key: None,
            };
            let result = service
                .search_provider(&credentials, "fixture", 1, Duration::from_secs(2))
                .await;
            if let Some(code) = code {
                assert_eq!(result.expect_err("provider failure").code, code);
            } else {
                assert!(result.expect("valid page without matches").is_empty());
            }
            request.await.expect("server completed");
        }
    }

    #[tokio::test]
    async fn firecrawl_request_uses_fixed_v2_shape() {
        let (endpoint, captured) = serve_once("200 OK", FIRECRAWL_FIXTURE, Duration::ZERO).await;
        let (_directory, service) = service_with_endpoint(&endpoint).await;
        let content = service
            .scrape_url(
                &Zeroizing::new("firecrawl-secret".into()),
                "https://example.com",
                10_000,
            )
            .await
            .expect("scrape succeeds");
        assert!(content.contains("Example Domain"));
        let request = captured.await.expect("capture request");
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer firecrawl-secret")
        );
        assert!(request.contains("\"formats\":[\"markdown\"]"));
        assert!(request.contains("\"onlyMainContent\":true"));
        assert!(request.contains("\"removeBase64Images\":true"));
        assert!(request.contains("\"url\":\"https://example.com/\""));
    }

    #[tokio::test]
    async fn firecrawl_concurrency_preserves_order_and_falls_back_per_source() {
        let (endpoint, maximum_concurrency) = serve_scrape_batch(4).await;
        let (_directory, service) = service_with_endpoint(&endpoint).await;
        let candidates = ["one", "failed", "three", "four"]
            .into_iter()
            .enumerate()
            .map(|(index, path)| {
                result_from_fields(
                    WebSearchProviderKind::Tavily,
                    index,
                    Some(path),
                    Some(&format!("https://example.com/{path}")),
                    Some(&format!("snippet-{path}")),
                    None,
                    None,
                )
                .expect("candidate")
            })
            .collect::<Vec<_>>();

        let runtime = FirecrawlRuntime::from(FirecrawlCredentials {
            api_key: Zeroizing::new("firecrawl-secret".into()),
            concurrency: 2,
            scrape_timeout_ms: 1_000,
        });
        let sources = service
            .scrape_sources(candidates, &runtime, 4, "test-firecrawl-concurrency")
            .await;

        assert_eq!(maximum_concurrency.await.expect("server result"), 2);
        assert_eq!(
            sources
                .iter()
                .map(|source| source.result.title.as_str())
                .collect::<Vec<_>>(),
            ["one", "failed", "three", "four"]
        );
        assert_eq!(sources[1].parse_status, WebSourceParseStatus::Failed);
        assert_eq!(sources[1].content, "snippet-failed");
        assert_eq!(sources[0].parse_status, WebSourceParseStatus::Success);
    }

    #[tokio::test]
    async fn simple_firecrawl_stops_after_two_successful_sources() {
        let (endpoint, maximum_concurrency) = serve_scrape_batch(3).await;
        let (_directory, service) = service_with_endpoint(&endpoint).await;
        let candidates = ["one", "two", "three"]
            .into_iter()
            .enumerate()
            .map(|(index, path)| {
                result_from_fields(
                    WebSearchProviderKind::Tavily,
                    index,
                    Some(path),
                    Some(&format!("https://example.com/{path}")),
                    Some(&format!("snippet-{path}")),
                    None,
                    None,
                )
                .expect("candidate")
            })
            .collect::<Vec<_>>();
        let runtime = FirecrawlRuntime::from(FirecrawlCredentials {
            api_key: Zeroizing::new("firecrawl-secret".into()),
            concurrency: 3,
            scrape_timeout_ms: 1_000,
        });

        let sources = service
            .scrape_sources(candidates, &runtime, 2, "test-firecrawl-early-stop")
            .await;

        assert_eq!(maximum_concurrency.await.expect("server result"), 3);
        assert_eq!(
            sources
                .iter()
                .filter(|source| source.parse_status == WebSourceParseStatus::Success)
                .count(),
            2
        );
        assert_eq!(
            sources
                .iter()
                .filter(|source| source.parse_status == WebSourceParseStatus::NotRequested)
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn tests_unsaved_search_key_without_updating_provider_state() {
        let (endpoint, captured) = serve_once("200 OK", TAVILY_FIXTURE, Duration::ZERO).await;
        let (_directory, service) = service_with_endpoint(&endpoint).await;
        let result = service
            .test_provider(TestWebSearchProviderRequest {
                provider: WebSearchProviderKind::Tavily,
                api_key: Some("draft-fixture-search-key".into()),
            })
            .await
            .expect("test with unsaved key");
        assert_eq!(result.provider, WebSearchProviderKind::Tavily);
        assert!(
            captured
                .await
                .expect("request")
                .contains("draft-fixture-search-key")
        );
        let settings = service.repository.get_settings().await.expect("settings");
        let provider = settings
            .providers
            .iter()
            .find(|provider| provider.provider == WebSearchProviderKind::Tavily)
            .expect("provider");
        assert!(!provider.has_api_key);
        assert_eq!(
            provider.test_status,
            crate::modules::web_search::domain::WebSearchTestStatus::Untested
        );
        let saved = service
            .update_provider(UpdateWebSearchProviderRequest {
                provider: provider.provider,
                enabled: false,
                api_key_change: WebSearchApiKeyChange::Replace {
                    value: "draft-fixture-search-key".into(),
                },
            })
            .await
            .unwrap();
        assert_eq!(
            saved
                .providers
                .iter()
                .find(|p| p.provider == provider.provider)
                .unwrap()
                .test_status,
            crate::modules::web_search::domain::WebSearchTestStatus::Success
        );
        service
            .update_provider(UpdateWebSearchProviderRequest {
                provider: provider.provider,
                enabled: true,
                api_key_change: WebSearchApiKeyChange::Unchanged,
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn tests_unsaved_firecrawl_key_and_timeout_without_updating_settings() {
        let (endpoint, captured) = serve_once("200 OK", FIRECRAWL_FIXTURE, Duration::ZERO).await;
        let (_directory, service) = service_with_endpoint(&endpoint).await;
        let result = service
            .test_firecrawl(Some(TestFirecrawlRequest {
                api_key: Some("draft-fixture-firecrawl-key".into()),
                scrape_timeout_ms: 6_000,
            }))
            .await
            .expect("test with unsaved key and timeout");
        assert!(!result.content_excerpt.is_empty());
        let request = captured.await.expect("request");
        assert!(request.contains("draft-fixture-firecrawl-key"));
        assert!(request.contains("\"timeout\":6000"));
        let settings = service.repository.get_settings().await.expect("settings");
        assert!(!settings.firecrawl.has_api_key);
        assert_ne!(settings.firecrawl.scrape_timeout_ms, 6_000);
        assert_eq!(
            settings.firecrawl.test_status,
            crate::modules::web_search::domain::WebSearchTestStatus::Untested
        );
        let saved = service
            .update_firecrawl(UpdateFirecrawlConfigRequest {
                enabled: false,
                api_key_change: WebSearchApiKeyChange::Replace {
                    value: "draft-fixture-firecrawl-key".into(),
                },
                concurrency: 2,
                scrape_timeout_ms: 6000,
                max_sources_for_llm: 3,
            })
            .await
            .unwrap();
        assert_eq!(
            saved.firecrawl.test_status,
            crate::modules::web_search::domain::WebSearchTestStatus::Success
        );
    }

    #[tokio::test]
    async fn saved_firecrawl_key_can_be_verified_with_a_draft_timeout() {
        let (endpoint, _) = serve_once("200 OK", FIRECRAWL_FIXTURE, Duration::ZERO).await;
        let (_directory, service) = service_with_endpoint(&endpoint).await;
        let mut config = UpdateFirecrawlConfigRequest {
            enabled: false,
            api_key_change: WebSearchApiKeyChange::Replace {
                value: "saved-fixture-key".into(),
            },
            concurrency: 2,
            scrape_timeout_ms: 5000,
            max_sources_for_llm: 3,
        };
        service.update_firecrawl(config.clone()).await.unwrap();
        service
            .test_firecrawl(Some(TestFirecrawlRequest {
                api_key: None,
                scrape_timeout_ms: 6000,
            }))
            .await
            .unwrap();
        config.api_key_change = WebSearchApiKeyChange::Unchanged;
        config.scrape_timeout_ms = 6000;
        let saved = service.update_firecrawl(config).await.unwrap();
        assert_eq!(
            saved.firecrawl.test_status,
            crate::modules::web_search::domain::WebSearchTestStatus::Success
        );
    }

    #[tokio::test]
    async fn deep_queries_expand_concurrently_and_deduplicate_results() {
        let (test_endpoint, test_request) =
            serve_once("200 OK", TAVILY_FIXTURE, Duration::ZERO).await;
        let (_directory, mut service) = service_with_endpoint(&test_endpoint).await;
        service
            .update_provider(UpdateWebSearchProviderRequest {
                provider: WebSearchProviderKind::Tavily,
                enabled: false,
                api_key_change:
                    crate::modules::web_search::domain::WebSearchApiKeyChange::Replace {
                        value: "test-secret".into(),
                    },
            })
            .await
            .expect("save provider key");
        service
            .test_provider(TestWebSearchProviderRequest {
                api_key: None,
                provider: WebSearchProviderKind::Tavily,
            })
            .await
            .expect("test provider");
        test_request.await.expect("capture provider test");
        service
            .update_provider(UpdateWebSearchProviderRequest {
                provider: WebSearchProviderKind::Tavily,
                enabled: true,
                api_key_change:
                    crate::modules::web_search::domain::WebSearchApiKeyChange::Unchanged,
            })
            .await
            .expect("enable provider");
        service
            .update_preferences(UpdateWebSearchPreferencesRequest {
                default_provider: Some(WebSearchProviderKind::Tavily),
                result_limit: 10,
                search_timeout_ms: 1_000,
            })
            .await
            .expect("save search preferences");

        service
            .update_preferences(UpdateWebSearchPreferencesRequest {
                default_provider: None,
                result_limit: 10,
                search_timeout_ms: 1_000,
            })
            .await
            .unwrap();
        let (endpoint, captured) = serve_once("200 OK",
            r#"{"results":[{"url":"https://example.org/a","title":"A","content":"One"},{"url":"https://example.org/b","title":"B","content":"Two"}]}"#,
            Duration::ZERO).await;
        service.endpoints.tavily = endpoint;
        let overrides = crate::modules::web_search::domain::WebSearchOptions {
            provider: Some(WebSearchProviderKind::Tavily),
            result_limit: Some(1),
        };
        let single = service
            .search_queries_with_sources(&["fixture".into()], None, false, overrides)
            .await
            .unwrap();
        assert_eq!(single.results.len(), 1);
        assert!(captured.await.unwrap().contains("\"max_results\":1"));
        let unchanged = service.repository.get_settings().await.unwrap();
        assert_eq!(unchanged.default_provider, None);
        assert_eq!(unchanged.result_limit, 10);
        for limit in [0, 21] {
            assert!(crate::modules::web_search::domain::validate_result_limit(limit).is_err());
        }
        assert!(crate::modules::web_search::domain::validate_result_limit(20).is_ok());
        service
            .update_preferences(UpdateWebSearchPreferencesRequest {
                default_provider: Some(WebSearchProviderKind::Tavily),
                result_limit: 10,
                search_timeout_ms: 1_000,
            })
            .await
            .unwrap();
        let (search_endpoint, batch) = serve_search_batch(3).await;
        service.endpoints.tavily = search_endpoint;
        let output = service
            .search_queries_with_sources(
                &[
                    "OpenAI latest news".into(),
                    "OpenAI recent updates".into(),
                    "OpenAI official updates".into(),
                ],
                None,
                true,
                Default::default(),
            )
            .await
            .expect("concurrent search succeeds");
        let (maximum, requests) = batch.await.expect("search batch");

        assert_eq!(maximum, 2);
        assert_eq!(requests.len(), 3);
        assert!(
            requests
                .iter()
                .any(|request| request.contains("OpenAI latest news"))
        );
        assert!(
            requests
                .iter()
                .any(|request| request.contains("OpenAI recent updates"))
        );
        assert_eq!(output.results.len(), 1, "duplicate URLs must collapse");
        assert_eq!(output.sources.len(), 1);
        assert_eq!(output.sources[0].content, output.results[0].snippet);
    }

    #[tokio::test]
    async fn request_limits_map_timeout_invalid_json_status_and_size() {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("client");

        let (endpoint, captured) = serve_once("200 OK", "{}", Duration::from_millis(80)).await;
        let error = request_json_with(
            client.get(endpoint),
            Duration::from_millis(10),
            32,
            "Mock",
            CancellationToken::new(),
        )
        .await
        .expect_err("slow response must time out");
        assert_eq!(error.code, "web_search.timeout");
        captured.await.expect("complete slow response");

        let (endpoint, captured) = serve_once("200 OK", "not-json", Duration::ZERO).await;
        let error = request_json_with(
            client.get(endpoint),
            Duration::from_secs(1),
            32,
            "Mock",
            CancellationToken::new(),
        )
        .await
        .expect_err("invalid JSON must fail");
        assert_eq!(error.code, "web_search.invalid_response");
        captured.await.expect("capture invalid JSON request");

        let (endpoint, captured) = serve_once("200 OK", "12345", Duration::ZERO).await;
        let error = request_json_with(
            client.get(endpoint),
            Duration::from_secs(1),
            4,
            "Mock",
            CancellationToken::new(),
        )
        .await
        .expect_err("oversized response must fail");
        assert_eq!(error.code, "web_search.response_too_large");
        captured.await.expect("capture oversized request");

        let (endpoint, captured) = serve_once(
            "401 Unauthorized",
            "{\"error\":\"secret remote details\"}",
            Duration::ZERO,
        )
        .await;
        let error = request_json_with(
            client.get(endpoint),
            Duration::from_secs(1),
            128,
            "Mock",
            CancellationToken::new(),
        )
        .await
        .expect_err("unauthorized response must fail");
        assert_eq!(error.code, "web_search.authentication_failed");
        assert!(!error.message.contains("secret remote details"));
        captured.await.expect("capture unauthorized request");

        let (endpoint, captured) = serve_once("200 OK", "{}", Duration::from_millis(80)).await;
        let cancellation = CancellationToken::new();
        let cancellation_signal = cancellation.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            cancellation_signal.cancel();
        });
        let error = request_json_with(
            client.get(endpoint),
            Duration::from_secs(1),
            32,
            "Mock",
            cancellation,
        )
        .await
        .expect_err("cancelled request must fail");
        assert_eq!(error.code, "web_search.cancelled");
        captured.await.expect("complete cancelled response");
    }

    #[tokio::test]
    async fn global_search_and_scrape_capacity_is_hard_bounded() {
        let (_directory, service) = service_with_endpoint("http://127.0.0.1:1").await;
        let search_permits = (0..MAX_ACTIVE_SEARCHES)
            .map(|_| {
                service
                    .search_slots
                    .clone()
                    .try_acquire_owned()
                    .expect("search capacity")
            })
            .collect::<Vec<_>>();
        assert_eq!(
            search_capacity_error(
                service
                    .search_slots
                    .clone()
                    .try_acquire_owned()
                    .expect_err("search cap must reject another request")
            )
            .code,
            "web_search.busy"
        );

        let scrape_permits = (0..MAX_ACTIVE_SCRAPES)
            .map(|_| {
                service
                    .scrape_slots
                    .clone()
                    .try_acquire_owned()
                    .expect("scrape capacity")
            })
            .collect::<Vec<_>>();
        assert_eq!(
            scrape_capacity_error(
                service
                    .scrape_slots
                    .clone()
                    .try_acquire_owned()
                    .expect_err("scrape cap must reject another request")
            )
            .code,
            "web_search.scrape_busy"
        );
        drop(search_permits);
        drop(scrape_permits);
    }

    #[test]
    fn performance_logs_reduce_source_urls_to_hosts() {
        assert_eq!(
            source_host_for_log("https://news.example.com/path?token=secret#section"),
            "news.example.com"
        );
        assert_eq!(source_host_for_log("not a url"), "unknown");
    }

    #[test]
    fn normalization_deduplicates_fragment_variants_and_preserves_order() {
        let results = vec![
            result_from_fields(
                WebSearchProviderKind::Tavily,
                0,
                Some("First"),
                Some("https://example.com/page#one"),
                Some("one"),
                None,
                None,
            )
            .expect("first result"),
            result_from_fields(
                WebSearchProviderKind::Tavily,
                1,
                Some("Duplicate"),
                Some("https://example.com/page#two"),
                Some("two"),
                None,
                None,
            )
            .expect("duplicate result"),
        ];
        let normalized = normalize_and_limit(results, 10);
        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].title, "First");
        assert_eq!(normalized[0].position, 1);
    }

    #[test]
    fn adaptive_search_stops_on_coverage_and_expands_deep_requests() {
        let complete = SearchCoverage {
            unique_results: 3,
            independent_hosts: 3,
            usable_snippets: 3,
        };
        assert_eq!(
            next_search_wave_size(complete, 3, false, 1, 4),
            (0, "coverage_sufficient")
        );
        assert_eq!(
            next_search_wave_size(complete, 3, true, 1, 4),
            (2, "expand_deep_minimum")
        );

        let incomplete = SearchCoverage {
            unique_results: 1,
            independent_hosts: 1,
            usable_snippets: 1,
        };
        assert_eq!(
            next_search_wave_size(incomplete, 3, false, 1, 4),
            (2, "expand_insufficient_coverage")
        );
    }

    #[test]
    fn aggregate_ranking_rewards_cross_query_hits_and_sources_are_domain_diverse() {
        let first = vec![
            result_from_fields(
                WebSearchProviderKind::Tavily,
                0,
                Some("A"),
                Some("https://same.example/a"),
                Some("a"),
                None,
                None,
            )
            .expect("A"),
            result_from_fields(
                WebSearchProviderKind::Tavily,
                1,
                Some("B"),
                Some("https://same.example/b"),
                Some("b"),
                None,
                None,
            )
            .expect("B"),
        ];
        let second = vec![
            result_from_fields(
                WebSearchProviderKind::Tavily,
                0,
                Some("B"),
                Some("https://same.example/b"),
                Some("b"),
                None,
                None,
            )
            .expect("B again"),
            result_from_fields(
                WebSearchProviderKind::Tavily,
                1,
                Some("C"),
                Some("https://other.example/c"),
                Some("c"),
                None,
                None,
            )
            .expect("C"),
        ];

        let aggregated = aggregate_query_results(&[first, second], 3);
        assert_eq!(aggregated[0].title, "B");
        let selected = select_diverse_sources(&aggregated, 2);
        assert_eq!(selected.len(), 2);
        assert_ne!(
            source_host_for_log(&selected[0].url),
            source_host_for_log(&selected[1].url)
        );
    }

    #[test]
    fn provider_errors_do_not_expose_remote_messages() {
        let error = parse_serpapi(&json!({
            "error": "Invalid API key: secret-value"
        }))
        .expect_err("invalid key must fail");
        assert_eq!(error.code, "web_search.authentication_failed");
        assert!(!error.message.contains("secret-value"));
    }

    #[test]
    fn firecrawl_failures_fall_back_to_search_snippet() {
        let result = result_from_fields(
            WebSearchProviderKind::Exa,
            0,
            Some("Example"),
            Some("https://example.com"),
            Some("fallback"),
            None,
            None,
        )
        .expect("result");
        let source = source_failed(result, "web_search.timeout".into());
        assert_eq!(source.content, "fallback");
        assert_eq!(source.content_origin, WebSourceContentOrigin::SearchSnippet);
        assert_eq!(source.parse_status, WebSourceParseStatus::Failed);
    }

    #[test]
    fn llm_sources_never_exceed_results_or_configured_limits() {
        let settings = WebSearchSettings {
            providers: Vec::new(),
            default_provider: None,
            result_limit: 10,
            search_timeout_ms: 10_000,
            max_sources_for_llm: 6,
            firecrawl: crate::modules::web_search::domain::FirecrawlConfig {
                has_api_key: false,
                enabled: false,
                test_status: crate::modules::web_search::domain::WebSearchTestStatus::Untested,
                last_tested_at: None,
                concurrency: 5,
                scrape_timeout_ms: 10_000,
            },
            updated_at: String::new(),
        };
        assert_eq!(llm_source_limit(&settings, 20), 6);
        assert_eq!(llm_source_limit(&settings, 4), 4);

        let mut settings = settings;
        settings.result_limit = 3;
        assert_eq!(llm_source_limit(&settings, 20), 3);
    }
}
