use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::net::SocketAddr;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt;
use parking_lot::Mutex;
use reqwest::redirect::Policy;
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::contracts::EmptyResponse;
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::network_site_repository::NetworkSiteRepository;
use crate::infrastructure::platform::windows::network::{
    PlatformNetworkSampler, WifiProfileRecord, collect_proxy, copy_wifi_password,
    list_wifi_profiles,
};

use super::domain::{
    CopyWifiPasswordRequest, DeleteNetworkLatencySiteRequest, DeleteSpeedTestSiteRequest,
    MAX_LATENCY_TEST_SITES, MAX_SPEED_TEST_SITES, NetworkDetailsSnapshot, NetworkEgressSnapshot,
    NetworkEgressSource, NetworkLatencyResult, NetworkLatencySite, NetworkProxySnapshot,
    NetworkTrafficSnapshot, RunNetworkLatencyTestsRequest, RunSpeedTestsRequest,
    SaveNetworkLatencySiteRequest, SaveSpeedTestSiteRequest, SavedWifiProfile, SpeedTestResult,
    SpeedTestSite,
};

use super::egress::{
    apply_ripe, describe_missing, merge, parse_cloudflare, parse_ipify, parse_ippure_response,
    parse_ipwhois,
};

const IPPURE_URL: &str = "https://my.ippure.com/v1/info";
const IPIFY_URL: &str = "https://api.ipify.org";
const CLOUDFLARE_TRACE_URL: &str = "https://www.cloudflare.com/cdn-cgi/trace";
const EGRESS_PROVIDER_TIMEOUT: Duration = Duration::from_secs(4);
const EXTERNAL_TIMEOUT: Duration = Duration::from_secs(12);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const SPEED_PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const NETWORK_OPERATION_SLOTS: usize = 4;
const MAX_EGRESS_LOOKUPS: usize = 4;
const MAX_EGRESS_RESPONSE_BYTES: usize = 16 * 1_024;

#[derive(Clone)]
pub struct NetworkService {
    inner: Arc<NetworkServiceInner>,
}

struct NetworkServiceInner {
    last_sample: tokio::sync::Mutex<Option<(Instant, NetworkTrafficSnapshot)>>,
    sampler: Arc<Mutex<Option<PlatformNetworkSampler>>>,
    sites: NetworkSiteRepository,
    wifi_targets: Mutex<HashMap<String, WifiProfileRecord>>,
    blocking_slots: Arc<Semaphore>,
    network_slots: Arc<Semaphore>,
    speed_sites_in_flight: Mutex<HashSet<String>>,
    latency_sites_in_flight: Mutex<HashSet<String>>,
    egress_sources_in_flight: Mutex<HashSet<NetworkEgressSource>>,
    cancellation: CancellationToken,
    active_operations: AtomicUsize,
    operations_idle: Notify,
    shutting_down: AtomicBool,
}

impl NetworkService {
    pub fn new(blocking_slots: Arc<Semaphore>, sites: NetworkSiteRepository) -> Self {
        Self {
            inner: Arc::new(NetworkServiceInner {
                last_sample: Default::default(),
                sampler: Arc::new(Mutex::new(None)),
                sites,
                wifi_targets: Mutex::new(HashMap::new()),
                blocking_slots,
                network_slots: Arc::new(Semaphore::new(NETWORK_OPERATION_SLOTS)),
                speed_sites_in_flight: Mutex::new(HashSet::new()),
                latency_sites_in_flight: Mutex::new(HashSet::new()),
                egress_sources_in_flight: Mutex::new(HashSet::new()),
                cancellation: CancellationToken::new(),
                active_operations: AtomicUsize::new(0),
                operations_idle: Notify::new(),
                shutting_down: AtomicBool::new(false),
            }),
        }
    }

    pub async fn snapshot(&self) -> AppResult<NetworkTrafficSnapshot> {
        self.ensure_running()?;
        let _operation = OperationGuard::new(&self.inner);
        // Coalesce both views and navigation intent before occupying a blocking slot.
        let mut last = self.inner.last_sample.lock().await;
        self.ensure_running()?;
        if let Some((at, snapshot)) = last.as_ref()
            && at.elapsed() < Duration::from_millis(900)
        {
            return Ok(snapshot.clone());
        }
        let permit = self.blocking_permit().await?;
        let sampler = self.inner.sampler.clone();
        let sample = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            sampler
                .lock()
                .get_or_insert_with(PlatformNetworkSampler::new)
                .sample()
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "network sampler worker failed");
            AppErrorDto::new("network.sampler_failed", "网络采样线程异常退出")
        })??;
        *last = Some((Instant::now(), sample.clone()));
        Ok(sample)
    }

    pub async fn details(&self, source: NetworkEgressSource) -> AppResult<NetworkDetailsSnapshot> {
        let _admission = self.reserve_egress_source(source)?;
        let proxy = self.collect_proxy_snapshot().await?;
        let egress = self.fetch_egress_details(&proxy, source).await;
        let (egress, egress_message) = match egress {
            Ok(egress) => (Some(egress), None),
            Err(error) => {
                tracing::debug!(code = %error.code, "public egress address is unavailable");
                (None, Some(error.message))
            }
        };
        Ok(NetworkDetailsSnapshot {
            egress,
            egress_message,
            proxy,
        })
    }

    fn reserve_egress_source(
        &self,
        source: NetworkEgressSource,
    ) -> AppResult<EgressLookupGuard<'_>> {
        let mut active = self.inner.egress_sources_in_flight.lock();
        self.ensure_running()?;
        if active.contains(&source) || active.len() >= MAX_EGRESS_LOOKUPS {
            return Err(AppErrorDto::new(
                "network.egress_busy",
                "已有出口检测正在执行，请稍后重试",
            )
            .retryable());
        }
        active.insert(source);
        Ok(EgressLookupGuard {
            source,
            operation: OperationGuard::new(&self.inner),
        })
    }

    pub fn list_sites(&self) -> AppResult<Vec<SpeedTestSite>> {
        self.ensure_running()?;
        Ok(self.inner.sites.list())
    }

    pub async fn save_site(
        &self,
        request: SaveSpeedTestSiteRequest,
    ) -> AppResult<Vec<SpeedTestSite>> {
        self.ensure_running()?;
        let _operation = OperationGuard::new(&self.inner);
        let permit = self.blocking_permit().await?;
        let repository = self.inner.sites.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            repository.save(request)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "network site writer failed");
            AppErrorDto::new("storage.write_failed", "测速站点保存线程异常退出")
        })?
    }

    pub async fn delete_site(
        &self,
        request: DeleteSpeedTestSiteRequest,
    ) -> AppResult<Vec<SpeedTestSite>> {
        self.ensure_running()?;
        let _operation = OperationGuard::new(&self.inner);
        if request.id.len() > 128 {
            return Err(AppErrorDto::new(
                "network.invalid_site_id",
                "测速站点标识无效",
            ));
        }
        let permit = self.blocking_permit().await?;
        let repository = self.inner.sites.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            repository.delete(&request.id)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "network site deleter failed");
            AppErrorDto::new("storage.write_failed", "测速站点删除线程异常退出")
        })?
    }

    pub async fn run_speed_tests(
        &self,
        request: RunSpeedTestsRequest,
    ) -> AppResult<Vec<SpeedTestResult>> {
        self.ensure_running()?;
        if request.site_ids.is_empty() || request.site_ids.len() > MAX_SPEED_TEST_SITES {
            return Err(AppErrorDto::new(
                "network.invalid_site_selection",
                format!("请选择 1–{MAX_SPEED_TEST_SITES} 个测速站点"),
            ));
        }
        let unique = request.site_ids.iter().collect::<HashSet<_>>();
        if unique.len() != request.site_ids.len()
            || request.site_ids.iter().any(|id| id.len() > 128)
        {
            return Err(AppErrorDto::new(
                "network.invalid_site_selection",
                "测速站点选择包含重复项或无效标识",
            ));
        }

        let sites_by_id = self
            .inner
            .sites
            .list()
            .into_iter()
            .map(|site| (site.id.clone(), site))
            .collect::<HashMap<_, _>>();
        let selected = request
            .site_ids
            .iter()
            .map(|id| {
                sites_by_id.get(id).cloned().ok_or_else(|| {
                    AppErrorDto::new(
                        "network.site_not_found",
                        "测速站点不存在或已被删除，请刷新后重试",
                    )
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        // Start every selected site together without the ICMP/egress queue.
        // Futures are owned here, so dropping the request drops every connection.
        let _batch = self.reserve_speed_sites(&request.site_ids)?;
        let proxy = self.collect_proxy_snapshot().await.ok();
        let proxy = proxy.as_ref();
        let mut tasks = selected
            .into_iter()
            .enumerate()
            .map(|(index, site)| async move { (index, self.test_site(site, proxy).await) })
            .collect::<futures::stream::FuturesUnordered<_>>();
        let mut results = Vec::with_capacity(request.site_ids.len());
        while let Some(result) = tasks.next().await {
            results.push(result);
        }
        results.sort_unstable_by_key(|result| result.0);
        Ok(results.into_iter().map(|result| result.1).collect())
    }

    fn reserve_speed_sites(&self, site_ids: &[String]) -> AppResult<SpeedTestBatchGuard<'_>> {
        self.reserve_probe_sites(site_ids, false)
    }

    fn reserve_probe_sites(
        &self,
        site_ids: &[String],
        latency: bool,
    ) -> AppResult<SpeedTestBatchGuard<'_>> {
        let mut active = if latency {
            self.inner.latency_sites_in_flight.lock()
        } else {
            self.inner.speed_sites_in_flight.lock()
        };
        self.ensure_running()?;
        let limit = if latency {
            MAX_LATENCY_TEST_SITES
        } else {
            MAX_SPEED_TEST_SITES
        };
        if active.len() + site_ids.len() > limit || site_ids.iter().any(|id| active.contains(id)) {
            return Err(AppErrorDto::new(
                "network.speed_test_busy",
                "所选站点正在测试，请等待本次测试完成",
            ));
        }
        active.extend(site_ids.iter().cloned());
        Ok(SpeedTestBatchGuard {
            site_ids: site_ids.to_vec(),
            latency,
            operation: OperationGuard::new(&self.inner),
        })
    }

    pub async fn run_latency_tests(
        &self,
        request: RunNetworkLatencyTestsRequest,
    ) -> AppResult<Vec<NetworkLatencyResult>> {
        self.ensure_running()?;
        let sites = self.inner.sites.list_latency();
        let sites = match request.site_id {
            Some(site_id) => {
                if site_id.len() > 128 {
                    return Err(AppErrorDto::new(
                        "network.invalid_latency_site_id",
                        "延迟检测站点标识无效",
                    ));
                }
                let site = sites
                    .into_iter()
                    .find(|site| site.id == site_id)
                    .ok_or_else(|| {
                        AppErrorDto::new(
                            "network.latency_site_not_found",
                            "延迟检测站点不存在或已被删除，请刷新后重试",
                        )
                    })?;
                vec![site]
            }
            None => sites,
        };
        let proxy = self.collect_proxy_snapshot().await.ok();
        let ids = sites.iter().map(|site| site.id.clone()).collect::<Vec<_>>();
        let _batch = self.reserve_probe_sites(&ids, true)?;
        let proxy = proxy.as_ref();
        let mut tasks = sites
            .into_iter()
            .enumerate()
            .map(|(index, site)| async move { (index, self.probe_latency(site, proxy).await) })
            .collect::<futures::stream::FuturesUnordered<_>>();
        let mut results = Vec::with_capacity(ids.len());
        while let Some(result) = tasks.next().await {
            results.push(result);
        }
        results.sort_unstable_by_key(|result| result.0);
        Ok(results.into_iter().map(|result| result.1).collect())
    }

    pub fn list_latency_sites(&self) -> AppResult<Vec<NetworkLatencySite>> {
        self.ensure_running()?;
        Ok(self.inner.sites.list_latency())
    }

    pub async fn save_latency_site(
        &self,
        request: SaveNetworkLatencySiteRequest,
    ) -> AppResult<Vec<NetworkLatencySite>> {
        self.ensure_running()?;
        let _operation = OperationGuard::new(&self.inner);
        let permit = self.blocking_permit().await?;
        let repository = self.inner.sites.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            repository.save_latency(request)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "network latency site writer failed");
            AppErrorDto::new("storage.write_failed", "延迟检测站点保存线程异常退出")
        })?
    }

    pub async fn delete_latency_site(
        &self,
        request: DeleteNetworkLatencySiteRequest,
    ) -> AppResult<Vec<NetworkLatencySite>> {
        self.ensure_running()?;
        let _operation = OperationGuard::new(&self.inner);
        if request.id.len() > 128 {
            return Err(AppErrorDto::new(
                "network.invalid_latency_site_id",
                "延迟检测站点标识无效",
            ));
        }
        let permit = self.blocking_permit().await?;
        let repository = self.inner.sites.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            repository.delete_latency(request)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "network latency site deleter failed");
            AppErrorDto::new("storage.write_failed", "延迟检测站点删除线程异常退出")
        })?
    }

    pub async fn list_wifi(&self) -> AppResult<Vec<SavedWifiProfile>> {
        self.ensure_running()?;
        let _operation = OperationGuard::new(&self.inner);
        let permit = self.blocking_permit().await?;
        let records = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            list_wifi_profiles()
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "Wi-Fi profile collector failed");
            AppErrorDto::new("network.wifi_failed", "Wi-Fi 配置采集线程异常退出")
        })??;

        let mut targets = HashMap::with_capacity(records.len());
        let mut profiles = Vec::with_capacity(records.len());
        for record in records {
            let profile_id = Uuid::new_v4().to_string();
            profiles.push(SavedWifiProfile {
                profile_id: profile_id.clone(),
                name: record.profile_name.clone(),
                adapter_name: record.adapter_name.clone(),
            });
            targets.insert(profile_id, record);
        }
        *self.inner.wifi_targets.lock() = targets;
        Ok(profiles)
    }

    pub async fn copy_wifi_password(
        &self,
        request: CopyWifiPasswordRequest,
        owner: isize,
    ) -> AppResult<EmptyResponse> {
        self.ensure_running()?;
        let _operation = OperationGuard::new(&self.inner);
        let target = self
            .inner
            .wifi_targets
            .lock()
            .get(&request.profile_id)
            .cloned()
            .ok_or_else(|| {
                AppErrorDto::new(
                    "network.wifi_profile_stale",
                    "Wi-Fi 配置已变化，请刷新后重试",
                )
            })?;
        let permit = self.blocking_permit().await?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            copy_wifi_password(&target, owner)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "Wi-Fi clipboard worker failed");
            AppErrorDto::new("network.wifi_failed", "Wi-Fi 密码复制线程异常退出")
        })??;
        Ok(EmptyResponse { ok: true })
    }

    pub fn shutdown(&self) {
        let _speed_admission = self.inner.speed_sites_in_flight.lock();
        let _latency_admission = self.inner.latency_sites_in_flight.lock();
        let _egress_admission = self.inner.egress_sources_in_flight.lock();
        if self.inner.shutting_down.swap(true, Ordering::AcqRel) {
            return;
        }
        self.inner.cancellation.cancel();
        self.inner.network_slots.close();
        self.inner.wifi_targets.lock().clear();
    }

    pub async fn wait_for_shutdown(&self) {
        loop {
            let notified = self.inner.operations_idle.notified();
            if self.inner.active_operations.load(Ordering::Acquire) == 0 {
                break;
            }
            notified.await;
        }
    }

    async fn test_site(
        &self,
        site: SpeedTestSite,
        proxy: Option<&NetworkProxySnapshot>,
    ) -> SpeedTestResult {
        let url = match speed_probe_url(&site.url) {
            Ok(url) => url,
            Err(error) => return failed_test(&site.id, &error.message),
        };
        // Keep the OS proxy route and target validation; no intermediary speed
        // service, body download, or unvalidated redirect is involved.
        let client = match custom_target_client(&url, proxy) {
            Ok(client) => client,
            Err(error) => return failed_test(&site.id, &error.message),
        };
        tokio::select! {
            biased;
            _ = self.inner.cancellation.cancelled() => failed_test(&site.id, "测速任务已取消"),
            result = measure_speed_probe(&client, url, &site.id, SPEED_PROBE_TIMEOUT) => result,
        }
    }

    async fn probe_latency(
        &self,
        site: NetworkLatencySite,
        proxy: Option<&NetworkProxySnapshot>,
    ) -> NetworkLatencyResult {
        let _slot = tokio::select! {
            biased;
            _ = self.inner.cancellation.cancelled() => return failed_latency(&site.id, &site.name, "延迟检测已取消"),
            permit = self.inner.network_slots.clone().acquire_owned() => match permit {
                Ok(permit) => permit,
                Err(_) => return failed_latency(&site.id, &site.name, "网络服务正在关闭"),
            },
        };
        let result = self
            .test_site(
                SpeedTestSite {
                    id: site.id.clone(),
                    name: site.name.clone(),
                    url: site.url,
                    icon_url: site.icon_url,
                    svg_path: String::new(),
                    built_in: site.built_in,
                },
                proxy,
            )
            .await;
        NetworkLatencyResult {
            id: site.id,
            name: site.name,
            tested_at: result.tested_at,
            success: result.success,
            latency_ms: result.latency_ms,
            timed_out: result.timed_out,
            message: result.message,
        }
    }

    async fn fetch_egress_details(
        &self,
        proxy: &NetworkProxySnapshot,
        source: NetworkEgressSource,
    ) -> AppResult<NetworkEgressSnapshot> {
        let _operation = OperationGuard::new(&self.inner);
        let client = trusted_public_client("ToolsDesktop/0.1 network-inspector", Some(proxy))?;
        let mut egress = match source {
            NetworkEgressSource::Automatic => {
                let (ippure, cloudflare) = tokio::join!(
                    self.fetch_egress_body(&client, IPPURE_URL),
                    self.fetch_egress_body(&client, CLOUDFLARE_TRACE_URL),
                );
                match (
                    ippure.and_then(|body| parse_ippure_response(&body)),
                    cloudflare.and_then(|body| parse_cloudflare(&body)),
                ) {
                    (Ok(mut primary), Ok(trace)) => {
                        merge(&mut primary, trace);
                        primary
                    }
                    (Ok(primary), Err(_)) | (Err(_), Ok(primary)) => primary,
                    (Err(_), Err(_)) => {
                        // ipwho.is can still recover a useful snapshot when the
                        // two diagnostic sites and the address-only fallback are unavailable.
                        match self
                            .fetch_egress_body(&client, IPIFY_URL)
                            .await
                            .and_then(|body| parse_ipify(&body))
                        {
                            Ok(primary) => primary,
                            Err(_) => parse_ipwhois(
                                &self.fetch_egress_body(&client, "https://ipwho.is/").await?,
                            )?,
                        }
                    }
                }
            }
            NetworkEgressSource::IpPure => {
                parse_ippure_response(&self.fetch_egress_body(&client, IPPURE_URL).await?)?
            }
            NetworkEgressSource::Cloudflare => parse_cloudflare(
                &self
                    .fetch_egress_body(&client, CLOUDFLARE_TRACE_URL)
                    .await?,
            )?,
            NetworkEgressSource::Ipwhois => {
                parse_ipwhois(&self.fetch_egress_body(&client, "https://ipwho.is/").await?)?
            }
        };
        let geo_url = format!("https://ipwho.is/{}", egress.address);
        let route_url = format!(
            "https://stat.ripe.net/data/prefix-overview/data.json?resource={}",
            egress.address
        );
        let geo_lookup = async {
            if source == NetworkEgressSource::Automatic && egress.source != "ipwho.is" {
                self.fetch_egress_body(&client, &geo_url)
                    .await
                    .and_then(|body| parse_ipwhois(&body))
                    .ok()
            } else {
                None
            }
        };
        let (geo, route) = tokio::join!(geo_lookup, self.fetch_egress_body(&client, &route_url));
        if let Some(supplement) = geo {
            merge(&mut egress, supplement);
        }
        if let Ok(body) = route {
            let _ = apply_ripe(&mut egress, &body);
        }
        describe_missing(&mut egress);
        Ok(egress)
    }

    async fn fetch_egress_body(&self, client: &reqwest::Client, url: &str) -> AppResult<Vec<u8>> {
        tokio::time::timeout(
            EGRESS_PROVIDER_TIMEOUT,
            self.fetch_egress_body_inner(client, url),
        )
        .await
        .map_err(|_| AppErrorDto::new("network.egress_timeout", "出口数据源请求超时").retryable())?
    }

    async fn fetch_egress_body_inner(
        &self,
        client: &reqwest::Client,
        url: &str,
    ) -> AppResult<Vec<u8>> {
        // Metadata and external latency share the original four-request budget.
        let _slot = tokio::select! {
            biased;
            _ = self.inner.cancellation.cancelled() => return Err(AppErrorDto::new("network.cancelled", "出口检测已取消")),
            permit = self.inner.network_slots.clone().acquire_owned() => permit.map_err(|_| AppErrorDto::new("network.shutting_down", "网络服务正在关闭"))?,
        };
        let mut response = tokio::select! {
            biased;
            _ = self.inner.cancellation.cancelled() => {
                return Err(AppErrorDto::new("network.cancelled", "出口地址检测已取消"));
            }
            response = client.get(url).send() => response.map_err(|_| {
                AppErrorDto::new("network.egress_unavailable", "无法检测公网出口地址").retryable()
            })?,
        };
        if !response.status().is_success() {
            return Err(
                AppErrorDto::new("network.egress_unavailable", "公网出口地址服务返回异常")
                    .retryable(),
            );
        }
        let mut body = Vec::new();
        loop {
            let chunk = tokio::select! {
                biased;
                _ = self.inner.cancellation.cancelled() => {
                    return Err(AppErrorDto::new("network.cancelled", "出口地址检测已取消"));
                }
                chunk = response.chunk() => chunk.map_err(|_| {
                    AppErrorDto::new("network.egress_unavailable", "公网出口地址响应读取失败")
                })?,
            };
            let Some(chunk) = chunk else {
                break;
            };
            if body.len().saturating_add(chunk.len()) > MAX_EGRESS_RESPONSE_BYTES {
                return Err(AppErrorDto::new(
                    "network.egress_invalid",
                    "公网出口地址响应无效",
                ));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    async fn blocking_permit(&self) -> AppResult<tokio::sync::OwnedSemaphorePermit> {
        self.inner
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("system.shutting_down", "应用正在退出"))
    }

    async fn collect_proxy_snapshot(&self) -> AppResult<NetworkProxySnapshot> {
        let permit = self.blocking_permit().await?;
        let _operation = OperationGuard::new(&self.inner);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            collect_proxy()
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "proxy collector worker failed");
            AppErrorDto::new("network.proxy_failed", "代理配置采集线程异常退出")
        })
    }

    fn ensure_running(&self) -> AppResult<()> {
        if self.inner.shutting_down.load(Ordering::Acquire) {
            return Err(AppErrorDto::new(
                "network.shutting_down",
                "网络服务正在关闭",
            ));
        }
        Ok(())
    }
}

struct SpeedTestBatchGuard<'a> {
    site_ids: Vec<String>,
    latency: bool,
    operation: OperationGuard<'a>,
}

struct EgressLookupGuard<'a> {
    source: NetworkEgressSource,
    operation: OperationGuard<'a>,
}

impl Drop for EgressLookupGuard<'_> {
    fn drop(&mut self) {
        self.operation
            .inner
            .egress_sources_in_flight
            .lock()
            .remove(&self.source);
    }
}

impl Drop for SpeedTestBatchGuard<'_> {
    fn drop(&mut self) {
        let mut active = if self.latency {
            self.operation.inner.latency_sites_in_flight.lock()
        } else {
            self.operation.inner.speed_sites_in_flight.lock()
        };
        for id in &self.site_ids {
            active.remove(id);
        }
    }
}

// Root URLs use a conventional small resource; explicit paths remain usable
// as probe endpoints, including previously saved custom site configurations.
fn speed_probe_url(value: &str) -> AppResult<reqwest::Url> {
    let mut url = reqwest::Url::parse(value)
        .map_err(|_| AppErrorDto::new("network.invalid_site_url", "测速网址格式无效"))?;
    if url.path() == "/" && url.query().is_none() {
        url.set_path("/favicon.ico");
    }
    Ok(url)
}

async fn measure_speed_probe(
    client: &reqwest::Client,
    url: reqwest::Url,
    site_id: &str,
    deadline: Duration,
) -> SpeedTestResult {
    let started = Instant::now();
    let response = tokio::time::timeout(
        deadline,
        client
            .get(url)
            .header(reqwest::header::ACCEPT, "*/*")
            .header(reqwest::header::CACHE_CONTROL, "no-cache, no-store")
            .header(reqwest::header::PRAGMA, "no-cache")
            .header(reqwest::header::RANGE, "bytes=0-0")
            .send(),
    )
    .await;
    match response {
        Ok(Ok(response)) => {
            let status = response.status();
            // All HTTP statuses prove a round trip, including a missing favicon
            // or authentication response. Do not follow redirects or read a body.
            SpeedTestResult {
                site_id: site_id.to_string(),
                tested_at: chrono::Utc::now().to_rfc3339(),
                success: true,
                latency_ms: Some(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
                timed_out: false,
                message: Some(format!(
                    "HTTP {} · 请求至响应头（含 DNS、连接与 TLS）",
                    status.as_u16()
                )),
            }
        }
        Ok(Err(error)) if !error.is_timeout() => {
            failed_test(site_id, "无法连接站点，请检查网络或代理")
        }
        _ => SpeedTestResult {
            timed_out: true,
            ..failed_test(site_id, "请求超时（4 秒）")
        },
    }
}

struct OperationGuard<'a> {
    inner: &'a NetworkServiceInner,
}

impl<'a> OperationGuard<'a> {
    fn new(inner: &'a NetworkServiceInner) -> Self {
        inner.active_operations.fetch_add(1, Ordering::AcqRel);
        Self { inner }
    }
}

impl Drop for OperationGuard<'_> {
    fn drop(&mut self) {
        if self.inner.active_operations.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.inner.operations_idle.notify_waiters();
        }
    }
}

fn trusted_public_client(
    user_agent: &'static str,
    proxy: Option<&NetworkProxySnapshot>,
) -> AppResult<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .redirect(Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(EXTERNAL_TIMEOUT)
        .pool_max_idle_per_host(0)
        .user_agent(user_agent);
    if let Some(url) = proxy.and_then(configured_proxy_url)
        && let Ok(proxy) = reqwest::Proxy::all(url)
    {
        builder = builder.proxy(proxy);
    }
    builder
        .build()
        .map_err(|_| AppErrorDto::new("network.client_failed", "无法初始化网络检测连接"))
}

fn configured_proxy_url(proxy: &NetworkProxySnapshot) -> Option<String> {
    if !proxy.enabled {
        return None;
    }
    let server = proxy.server.as_deref()?.trim();
    let entries = server
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .collect::<Vec<_>>();
    let selected = entries
        .iter()
        .find_map(|entry| proxy_entry(entry, "https"))
        .or_else(|| entries.iter().find_map(|entry| proxy_entry(entry, "http")))
        .or_else(|| entries.iter().find(|entry| !entry.contains('=')).copied())?;
    let url = if selected.contains("://") {
        selected.to_string()
    } else {
        format!("http://{selected}")
    };
    reqwest::Url::parse(&url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
        .map(|url| url.to_string())
}

fn proxy_entry<'a>(entry: &'a str, protocol: &str) -> Option<&'a str> {
    let (key, value) = entry.split_once('=')?;
    key.trim()
        .eq_ignore_ascii_case(protocol)
        .then_some(value.trim())
        .filter(|value| !value.is_empty())
}

fn custom_target_client(
    url: &reqwest::Url,
    proxy: Option<&NetworkProxySnapshot>,
) -> AppResult<reqwest::Client> {
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(AppErrorDto::new(
            "network.invalid_site_url",
            "测速网址必须是无凭据、无片段的 HTTPS 地址",
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| AppErrorDto::new("network.invalid_site_url", "测速网址缺少主机名"))?;
    if host
        .parse::<IpAddr>()
        .ok()
        .is_some_and(|address| !is_public_ip(&address))
    {
        return Err(AppErrorDto::new(
            "network.private_target_blocked",
            "测速网址不能直接使用本机、内网或保留 IP 地址",
        ));
    }

    // A custom hostname is an explicit user-selected destination. Do not pin
    // it to a preliminary DNS answer: enterprise DNS and HTTPS proxies often
    // intentionally return a private address for a public hostname. Redirects
    // remain disabled and literal private IP targets remain rejected above.
    trusted_public_client("ToolsDesktop/0.1 speed-test", proxy)
}

#[cfg(test)]
fn public_socket_addresses(addresses: Vec<SocketAddr>) -> Vec<SocketAddr> {
    addresses
        .into_iter()
        .filter(|address| is_public_ip(&address.ip()))
        .collect()
}

pub(crate) fn is_public_ip(address: &IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_ipv4(*address),
        IpAddr::V6(address) => is_public_ipv6(*address),
    }
}

fn is_public_ipv4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_broadcast()
        || address.is_unspecified()
        || address.is_multicast()
        || a == 0
        || a >= 224
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 0 && c == 2)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113))
}

fn is_public_ipv6(address: Ipv6Addr) -> bool {
    let segments = address.segments();
    !(address.is_loopback()
        || address.is_unspecified()
        || address.is_multicast()
        || address.is_unique_local()
        || address.is_unicast_link_local()
        || (segments[0] == 0x2001 && segments[1] == 0x0db8)
        || address
            .to_ipv4_mapped()
            .is_some_and(|address| !is_public_ipv4(address)))
}

fn failed_test(site_id: &str, message: &str) -> SpeedTestResult {
    SpeedTestResult {
        site_id: site_id.to_string(),
        tested_at: chrono::Utc::now().to_rfc3339(),
        success: false,
        latency_ms: None,
        timed_out: false,
        message: Some(message.to_string()),
    }
}

fn failed_latency(id: &str, name: &str, message: &str) -> NetworkLatencyResult {
    tracing::debug!(site = %name, reason = message, "HTTP latency probe did not produce a result");
    NetworkLatencyResult {
        timed_out: false,
        id: id.to_string(),
        name: name.to_string(),
        tested_at: chrono::Utc::now().to_rfc3339(),
        success: false,
        latency_ms: None,
        message: Some(message.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_probe_uses_favicon_and_preserves_explicit_endpoints() {
        assert_eq!(
            speed_probe_url("https://example.com")
                .expect("url")
                .as_str(),
            "https://example.com/favicon.ico"
        );
        assert_eq!(
            speed_probe_url("https://example.com/probe?bytes=1")
                .expect("url")
                .as_str(),
            "https://example.com/probe?bytes=1"
        );
        assert!(
            custom_target_client(&speed_probe_url("https://127.0.0.1").expect("url"), None)
                .is_err()
        );
    }

    #[test]
    fn speed_sites_start_together_and_release_on_drop_or_shutdown() {
        let folder = tempfile::tempdir().expect("tempdir");
        let service = NetworkService::new(
            Arc::new(Semaphore::new(4)),
            NetworkSiteRepository::open(folder.path()),
        );
        let ids = (0..MAX_SPEED_TEST_SITES)
            .map(|i| format!("site-{i}"))
            .collect::<Vec<_>>();
        let guard = service
            .reserve_speed_sites(&ids)
            .expect("all sites admitted together");
        assert!(service.reserve_speed_sites(&ids[..1]).is_err());
        assert_eq!(service.inner.active_operations.load(Ordering::Acquire), 1);
        drop(guard);
        assert!(service.inner.speed_sites_in_flight.lock().is_empty());
        assert_eq!(service.inner.active_operations.load(Ordering::Acquire), 0);
        let retry = service
            .reserve_speed_sites(&ids)
            .expect("retry after release");
        service.shutdown();
        assert!(service.reserve_speed_sites(&["new".to_string()]).is_err());
        drop(retry);
        assert!(service.inner.speed_sites_in_flight.lock().is_empty());
    }

    #[test]
    fn latency_admission_is_bounded_independent_and_released_on_shutdown() {
        let folder = tempfile::tempdir().expect("tempdir");
        let service = NetworkService::new(
            Arc::new(Semaphore::new(4)),
            NetworkSiteRepository::open(folder.path()),
        );
        let ids = vec!["same-id".to_string()];
        let speed = service.reserve_speed_sites(&ids).expect("speed");
        let latency = service
            .reserve_probe_sites(&ids, true)
            .expect("independent latency");
        assert!(service.reserve_probe_sites(&ids, true).is_err());
        assert!(
            service
                .reserve_probe_sites(
                    &(0..=MAX_LATENCY_TEST_SITES)
                        .map(|i| i.to_string())
                        .collect::<Vec<_>>(),
                    true
                )
                .is_err()
        );
        assert_eq!(
            service.inner.network_slots.available_permits(),
            NETWORK_OPERATION_SLOTS
        );
        service.shutdown();
        assert!(
            service
                .reserve_probe_sites(&["new".to_string()], true)
                .is_err()
        );
        drop(latency);
        drop(speed);
        assert!(service.inner.latency_sites_in_flight.lock().is_empty());
        assert_eq!(service.inner.active_operations.load(Ordering::Acquire), 0);
    }

    #[test]
    fn egress_source_switches_have_one_owner_per_source_and_bounded_cleanup() {
        let folder = tempfile::tempdir().expect("tempdir");
        let service = NetworkService::new(
            Arc::new(Semaphore::new(4)),
            NetworkSiteRepository::open(folder.path()),
        );
        let guards = [
            NetworkEgressSource::Automatic,
            NetworkEgressSource::IpPure,
            NetworkEgressSource::Cloudflare,
            NetworkEgressSource::Ipwhois,
        ]
        .map(|source| {
            service
                .reserve_egress_source(source)
                .expect("distinct source")
        });
        assert!(
            service
                .reserve_egress_source(NetworkEgressSource::Automatic)
                .is_err()
        );
        assert_eq!(
            service.inner.active_operations.load(Ordering::Acquire),
            MAX_EGRESS_LOOKUPS
        );
        drop(guards);
        let retry = service
            .reserve_egress_source(NetworkEgressSource::Automatic)
            .expect("released");
        service.shutdown();
        assert!(
            service
                .reserve_egress_source(NetworkEgressSource::Ipwhois)
                .is_err()
        );
        drop(retry);
        assert!(service.inner.egress_sources_in_flight.lock().is_empty());
        assert_eq!(service.inner.active_operations.load(Ordering::Acquire), 0);
    }

    #[tokio::test]
    async fn speed_probe_measures_http_errors_without_reading_bodies_or_following_redirects() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for status in [200, 204, 302, 404, 500] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("listen");
            let address = listener.local_addr().expect("address");
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.expect("accept");
                let mut received = Vec::new();
                let mut buffer = [0; 1024];
                while !received.windows(4).any(|part| part == b"\r\n\r\n") {
                    let length = socket.read(&mut buffer).await.expect("read");
                    assert!(length > 0);
                    received.extend_from_slice(&buffer[..length]);
                }
                let request = String::from_utf8_lossy(&received).to_lowercase();
                assert!(request.contains("range: bytes=0-0"));
                assert!(request.contains("cache-control: no-cache, no-store"));
                // No body follows. A downloader would stall on Content-Length.
                socket.write_all(format!("HTTP/1.1 {status} Test\r\nContent-Length: 8000000\r\nLocation: http://127.0.0.1:1/forbidden\r\n\r\n").as_bytes()).await.expect("headers");
                tokio::time::sleep(Duration::from_secs(2)).await;
            });
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .build()
                .expect("client");
            let result = measure_speed_probe(
                &client,
                format!("http://{address}/favicon.ico")
                    .parse()
                    .expect("url"),
                "fixture",
                Duration::from_millis(500),
            )
            .await;
            server.abort();
            let _ = server.await;
            assert!(result.success, "status {status}: {:?}", result.message);
            assert!(!result.timed_out);
            assert!(result.latency_ms.is_some());
            assert!(
                result
                    .message
                    .expect("http status")
                    .contains(&status.to_string())
            );
        }
    }

    #[tokio::test]
    async fn speed_probe_times_out_and_connection_failures_are_distinct() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listen");
        let address = listener.local_addr().expect("address");
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("client");
        let url = format!("http://{address}/favicon.ico")
            .parse::<reqwest::Url>()
            .expect("url");
        let result =
            measure_speed_probe(&client, url.clone(), "fixture", Duration::from_millis(30)).await;
        assert!(result.timed_out);
        assert!(!result.success);
        assert!(result.latency_ms.is_none());
        drop(listener);
        // Windows may retry a refused TCP connection past a short fixture
        // deadline. An accepted connection closed before headers is deterministic.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listen");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept");
            drop(socket);
        });
        let failed = measure_speed_probe(
            &client,
            format!("http://{address}/favicon.ico")
                .parse()
                .expect("url"),
            "fixture",
            Duration::from_secs(2),
        )
        .await;
        server.await.expect("server joined");
        assert!(!failed.success);
        assert!(!failed.timed_out);
    }

    #[test]
    fn blocks_private_and_documentation_addresses() {
        for address in [
            "127.0.0.1",
            "10.0.0.1",
            "100.64.0.1",
            "169.254.1.1",
            "192.0.2.1",
            "198.51.100.1",
            "203.0.113.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "2001:db8::1",
        ] {
            let address = address.parse::<IpAddr>().expect("IP");
            assert!(!is_public_ip(&address), "{address} should be blocked");
        }
        assert!(is_public_ip(&"1.1.1.1".parse().expect("public IP")));
        assert!(is_public_ip(
            &"2606:4700:4700::1111".parse().expect("public IP")
        ));
    }

    #[test]
    fn keeps_public_dns_answers_when_a_resolver_also_returns_private_addresses() {
        let addresses = public_socket_addresses(vec![
            "127.0.0.1:443".parse().expect("loopback"),
            "10.0.0.1:443".parse().expect("private"),
            "1.1.1.1:443".parse().expect("public"),
        ]);

        assert_eq!(addresses, vec!["1.1.1.1:443".parse().expect("public")]);
    }

    #[test]
    fn preserves_per_site_latency_failure_messages() {
        let result = failed_latency("google", "Google", "未解析到可 Ping 的 IP 地址");

        assert!(!result.success);
        assert_eq!(result.latency_ms, None);
        assert_eq!(
            result.message.as_deref(),
            Some("未解析到可 Ping 的 IP 地址")
        );
    }

    #[test]
    fn parses_bounded_ippure_egress_details() {
        let response = parse_ippure_response(
            br#"{
                "ip":"1.1.1.1",
                "asn":13335,
                "asOrganization":"Cloudflare, Inc.",
                "country":"Australia",
                "countryCode":"AU",
                "region":"Queensland",
                "city":"South Brisbane",
                "timezone":"Australia/Brisbane",
                "longitude":"153.01798",
                "latitude":"-27.4748",
                "fraudScore":12,
                "isResidential":false,
                "isBroadcast":true
            }"#,
        )
        .expect("valid response");

        assert_eq!(response.address, "1.1.1.1");
        assert_eq!(response.asn, Some(13335));
        assert_eq!(response.risk_score, Some(12));
        assert_eq!(response.city.as_deref(), Some("South Brisbane"));
    }

    #[test]
    fn selects_https_endpoint_from_windows_proxy_configuration() {
        let proxy = NetworkProxySnapshot {
            enabled: true,
            source: "Windows Internet Settings".to_string(),
            server: Some("HTTP=127.0.0.1:7890;HTTPS=127.0.0.1:7891".to_string()),
            auto_config_url: None,
            bypass: None,
        };

        assert_eq!(
            configured_proxy_url(&proxy).as_deref(),
            Some("http://127.0.0.1:7891/")
        );
    }
}
