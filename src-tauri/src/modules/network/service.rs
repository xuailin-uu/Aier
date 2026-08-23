use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::redirect::Policy;
use serde::Deserialize;
use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::contracts::EmptyResponse;
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::network_site_repository::NetworkSiteRepository;
use crate::infrastructure::platform::windows::network::{
    PlatformNetworkSampler, WifiProfileRecord, collect_proxy, list_wifi_profiles, ping_ipv4,
    ping_ipv6, show_wifi_password,
};

use super::domain::{
    DeleteNetworkLatencySiteRequest, DeleteSpeedTestSiteRequest, MAX_CONCURRENT_SPEED_TESTS,
    NetworkDetailsSnapshot, NetworkEgressSnapshot, NetworkLatencyResult, NetworkLatencySite,
    NetworkProxySnapshot, NetworkTrafficSnapshot, RunNetworkLatencyTestsRequest,
    RunSpeedTestsRequest, SaveNetworkLatencySiteRequest, SaveSpeedTestSiteRequest,
    SavedWifiProfile, ShowWifiPasswordRequest, SpeedTestResult, SpeedTestSite,
};

const IPPURE_URL: &str = "https://my.ippure.com/v1/info";
const IPIFY_URL: &str = "https://api.ipify.org";
const EXTERNAL_TIMEOUT: Duration = Duration::from_secs(12);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const ICMP_ECHO_TIMEOUT: Duration = Duration::from_secs(4);
const DOWNLOAD_WINDOW: Duration = Duration::from_secs(8);
const MAX_TEST_DOWNLOAD_BYTES: usize = 8 * 1024 * 1024;
const MIN_BANDWIDTH_SAMPLE_BYTES: usize = 64 * 1024;
const MAX_EGRESS_RESPONSE_BYTES: usize = 16 * 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PingTarget {
    Ipv4(Ipv4Addr),
    Ipv6(Ipv6Addr),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IpPureResponse {
    ip: String,
    asn: Option<u64>,
    as_organization: Option<String>,
    country: Option<String>,
    country_code: Option<String>,
    region: Option<String>,
    city: Option<String>,
    timezone: Option<String>,
    longitude: Option<String>,
    latitude: Option<String>,
    fraud_score: Option<u8>,
    is_residential: Option<bool>,
    is_broadcast: Option<bool>,
}

#[derive(Clone)]
pub struct NetworkService {
    inner: Arc<NetworkServiceInner>,
}

struct NetworkServiceInner {
    sampler: Arc<Mutex<Option<PlatformNetworkSampler>>>,
    sites: NetworkSiteRepository,
    wifi_targets: Mutex<HashMap<String, WifiProfileRecord>>,
    blocking_slots: Arc<Semaphore>,
    network_slots: Arc<Semaphore>,
    cancellation: CancellationToken,
    active_operations: AtomicUsize,
    operations_idle: Notify,
    shutting_down: AtomicBool,
}

impl NetworkService {
    pub fn new(blocking_slots: Arc<Semaphore>, sites: NetworkSiteRepository) -> Self {
        Self {
            inner: Arc::new(NetworkServiceInner {
                sampler: Arc::new(Mutex::new(None)),
                sites,
                wifi_targets: Mutex::new(HashMap::new()),
                blocking_slots,
                network_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_SPEED_TESTS)),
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
        let permit = self.blocking_permit().await?;
        let sampler = self.inner.sampler.clone();
        tokio::task::spawn_blocking(move || {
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
        })?
    }

    pub async fn details(&self) -> AppResult<NetworkDetailsSnapshot> {
        self.ensure_running()?;
        let _operation = OperationGuard::new(&self.inner);
        let proxy = self.collect_proxy_snapshot().await?;
        let egress = self.fetch_egress_details(&proxy).await;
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
        let concurrency = request.concurrency as usize;
        if concurrency == 0 || concurrency > MAX_CONCURRENT_SPEED_TESTS {
            return Err(
                AppErrorDto::new("network.invalid_concurrency", "并发测速数量须为 1–4")
                    .with_field("concurrency"),
            );
        }
        if request.site_ids.is_empty() || request.site_ids.len() > 16 {
            return Err(AppErrorDto::new(
                "network.invalid_site_selection",
                "请选择 1–16 个测速站点",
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
        let proxy = self.collect_proxy_snapshot().await.ok();

        let local_slots = Arc::new(Semaphore::new(concurrency));
        let mut tasks = JoinSet::new();
        for (index, site) in selected.into_iter().enumerate() {
            let service = self.clone();
            let local_slots = local_slots.clone();
            let proxy = proxy.clone();
            tasks.spawn(async move {
                let site_id = site.id.clone();
                let permit = local_slots.acquire_owned().await;
                let result = match permit {
                    Ok(_permit) => service.test_site(site, proxy.as_ref()).await,
                    Err(_) => failed_test(&site_id, "测速任务已取消"),
                };
                (index, result)
            });
        }

        let mut results = Vec::with_capacity(request.site_ids.len());
        while let Some(task) = tasks.join_next().await {
            match task {
                Ok(result) => results.push(result),
                Err(error) => {
                    tracing::error!(%error, "speed test task failed");
                    return Err(AppErrorDto::new(
                        "network.speed_test_failed",
                        "测速任务异常退出",
                    ));
                }
            }
        }
        results.sort_unstable_by_key(|result| result.0);
        Ok(results.into_iter().map(|result| result.1).collect())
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
        let mut tasks = JoinSet::new();
        for (index, site) in sites.into_iter().enumerate() {
            let service = self.clone();
            let proxy = proxy.clone();
            tasks.spawn(async move { (index, service.probe_latency(site, proxy.as_ref()).await) });
        }

        let mut results = Vec::new();
        while let Some(task) = tasks.join_next().await {
            match task {
                Ok(result) => results.push(result),
                Err(error) => {
                    tracing::error!(%error, "network latency probe task failed");
                    return Err(AppErrorDto::new(
                        "network.latency_test_failed",
                        "外网延迟检测任务异常退出",
                    ));
                }
            }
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

    pub async fn show_wifi_password(
        &self,
        request: ShowWifiPasswordRequest,
    ) -> AppResult<EmptyResponse> {
        self.ensure_running()?;
        let _operation = OperationGuard::new(&self.inner);
        if !request.acknowledged {
            return Err(AppErrorDto::new(
                "network.wifi_confirmation_required",
                "显示 Wi-Fi 密码前必须确认屏幕隐私风险",
            ));
        }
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
            show_wifi_password(&target)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "Wi-Fi password viewer failed");
            AppErrorDto::new("network.wifi_failed", "Wi-Fi 密码查看线程异常退出")
        })??;
        Ok(EmptyResponse { ok: true })
    }

    pub fn shutdown(&self) {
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
        let slot = tokio::select! {
            biased;
            _ = self.inner.cancellation.cancelled() => {
                return failed_test(&site.id, "测速任务已取消");
            }
            permit = self.inner.network_slots.clone().acquire_owned() => permit,
        };
        let Ok(_slot) = slot else {
            return failed_test(&site.id, "测速服务正在关闭");
        };
        let _operation = OperationGuard::new(&self.inner);

        let url = match reqwest::Url::parse(&site.url) {
            Ok(url) => url,
            Err(_) => return failed_test(&site.id, "测速网址格式无效"),
        };
        let client = match if site.built_in {
            trusted_public_client("ToolsDesktop/0.1 speed-test", proxy)
        } else {
            custom_target_client(&url, proxy)
        } {
            Ok(client) => client,
            Err(error) => return failed_test(&site.id, &error.message),
        };
        let started = Instant::now();
        let response = tokio::select! {
            biased;
            _ = self.inner.cancellation.cancelled() => {
                return failed_test(&site.id, "测速任务已取消");
            }
            response = client.get(url).header("Accept", "*/*").send() => response,
        };
        let mut response = match response {
            Ok(response) if response.status().is_success() => response,
            Ok(response) => {
                return failed_test(
                    &site.id,
                    &format!("站点返回 HTTP {}", response.status().as_u16()),
                );
            }
            Err(_) => return failed_test(&site.id, "无法连接测速站点"),
        };
        let latency_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let transfer_started = Instant::now();
        let mut bytes_received = 0usize;
        loop {
            if bytes_received >= MAX_TEST_DOWNLOAD_BYTES
                || transfer_started.elapsed() >= DOWNLOAD_WINDOW
            {
                break;
            }
            let chunk = tokio::select! {
                biased;
                _ = self.inner.cancellation.cancelled() => {
                    return failed_test(&site.id, "测速任务已取消");
                }
                chunk = response.chunk() => chunk,
            };
            match chunk {
                Ok(Some(chunk)) => {
                    bytes_received = bytes_received.saturating_add(
                        chunk
                            .len()
                            .min(MAX_TEST_DOWNLOAD_BYTES.saturating_sub(bytes_received)),
                    );
                }
                Ok(None) => break,
                Err(_) => return failed_test(&site.id, "测速数据接收中断"),
            }
        }
        let transfer_seconds = transfer_started.elapsed().as_secs_f64();
        let download_mbps = (bytes_received >= MIN_BANDWIDTH_SAMPLE_BYTES
            && transfer_seconds >= 0.02)
            .then(|| bytes_received as f64 * 8.0 / transfer_seconds / 1_000_000.0);
        SpeedTestResult {
            site_id: site.id,
            tested_at: chrono::Utc::now().to_rfc3339(),
            success: true,
            latency_ms: Some(latency_ms),
            download_mbps,
            bytes_received: bytes_received as u64,
            message: download_mbps
                .is_none()
                .then(|| "响应体较小，仅完成延迟检测".to_string()),
        }
    }

    async fn probe_latency(
        &self,
        site: NetworkLatencySite,
        proxy: Option<&NetworkProxySnapshot>,
    ) -> NetworkLatencyResult {
        let slot = tokio::select! {
            biased;
            _ = self.inner.cancellation.cancelled() => {
                return failed_latency(&site.id, &site.name, "延迟检测已取消");
            }
            permit = self.inner.network_slots.clone().acquire_owned() => permit,
        };
        let Ok(_slot) = slot else {
            return failed_latency(&site.id, &site.name, "网络服务正在关闭");
        };
        let _operation = OperationGuard::new(&self.inner);
        let url = match reqwest::Url::parse(&site.url) {
            Ok(url) => url,
            Err(_) => return failed_latency(&site.id, &site.name, "延迟检测网址格式无效"),
        };
        let target = match self.resolve_ping_target(&url).await {
            Ok(target) => target,
            Err(message) => return failed_latency(&site.id, &site.name, message),
        };
        if probe_over_http_required(target) {
            return self.probe_latency_over_http(&site, url, proxy).await;
        }
        let permit = match self.blocking_permit().await {
            Ok(permit) => permit,
            Err(error) => return failed_latency(&site.id, &site.name, &error.message),
        };
        let ping_task = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            match target {
                PingTarget::Ipv4(address) => ping_ipv4(address, ICMP_ECHO_TIMEOUT),
                PingTarget::Ipv6(address) => ping_ipv6(address, ICMP_ECHO_TIMEOUT),
            }
        });
        let latency = match ping_task.await {
            Ok(Ok(latency)) if !self.inner.cancellation.is_cancelled() => latency,
            Ok(Ok(_)) => return failed_latency(&site.id, &site.name, "延迟检测已取消"),
            Ok(Err(error)) => return failed_latency(&site.id, &site.name, &error.message),
            Err(error) => {
                tracing::error!(%error, "ICMP ping worker failed");
                return failed_latency(&site.id, &site.name, "ICMP Ping 任务异常退出");
            }
        };
        NetworkLatencyResult {
            id: site.id,
            name: site.name,
            tested_at: chrono::Utc::now().to_rfc3339(),
            success: true,
            latency_ms: Some(u64::from(latency)),
            message: None,
        }
    }

    async fn probe_latency_over_http(
        &self,
        site: &NetworkLatencySite,
        url: reqwest::Url,
        proxy: Option<&NetworkProxySnapshot>,
    ) -> NetworkLatencyResult {
        let client = match trusted_public_client("ToolsDesktop/0.1 latency-probe", proxy) {
            Ok(client) => client,
            Err(error) => return failed_latency(&site.id, &site.name, &error.message),
        };
        let started = Instant::now();
        let response = tokio::select! {
            biased;
            _ = self.inner.cancellation.cancelled() => {
                return failed_latency(&site.id, &site.name, "延迟检测已取消");
            }
            response = client.get(url).send() => response,
        };
        let response = match response {
            Ok(response) => response,
            Err(_) => return failed_latency(&site.id, &site.name, "无法连通延迟检测站点"),
        };
        let latency_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        drop(response);
        NetworkLatencyResult {
            id: site.id.clone(),
            name: site.name.clone(),
            tested_at: chrono::Utc::now().to_rfc3339(),
            success: true,
            latency_ms: Some(latency_ms),
            message: None,
        }
    }

    async fn resolve_ping_target(&self, url: &reqwest::Url) -> Result<PingTarget, &'static str> {
        let host = url.host_str().ok_or("延迟检测网址缺少主机名")?;
        if let Ok(address) = host.parse::<IpAddr>() {
            return match address {
                IpAddr::V4(address) if is_public_ipv4(address) => Ok(PingTarget::Ipv4(address)),
                IpAddr::V6(address) if is_public_ipv6(address) => Ok(PingTarget::Ipv6(address)),
                _ => Err("Ping 目标必须是公网 IP 地址"),
            };
        }
        let addresses = tokio::select! {
            biased;
            _ = self.inner.cancellation.cancelled() => return Err("延迟检测已取消"),
            addresses = tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::lookup_host((host, 0))) => addresses,
        }
        .map_err(|_| "DNS 解析超时")
        .and_then(|addresses| addresses.map_err(|_| "无法解析 Ping 目标"))?;
        select_ping_target(addresses).ok_or("未解析到可 Ping 的 IP 地址")
    }

    async fn fetch_egress_details(
        &self,
        proxy: &NetworkProxySnapshot,
    ) -> AppResult<NetworkEgressSnapshot> {
        let _slot = tokio::select! {
            biased;
            _ = self.inner.cancellation.cancelled() => {
                return Err(AppErrorDto::new("network.cancelled", "出口地址检测已取消"));
            }
            permit = self.inner.network_slots.clone().acquire_owned() => permit.map_err(|_| {
                AppErrorDto::new("network.shutting_down", "网络服务正在关闭")
            })?,
        };
        let _operation = OperationGuard::new(&self.inner);
        let client = trusted_public_client("ToolsDesktop/0.1 network-inspector", Some(proxy))?;
        match self.fetch_ippure_egress(&client).await {
            Ok(egress) => Ok(egress),
            Err(error) => {
                tracing::debug!(code = %error.code, "IPPure egress lookup is unavailable");
                let body = self.fetch_egress_body(&client, IPIFY_URL).await?;
                let value = std::str::from_utf8(&body)
                    .ok()
                    .map(str::trim)
                    .and_then(|value| value.parse::<IpAddr>().ok())
                    .filter(is_public_ip)
                    .ok_or_else(|| {
                        AppErrorDto::new("network.egress_invalid", "公网出口地址响应无效")
                    })?;
                Ok(NetworkEgressSnapshot {
                    address: value.to_string(),
                    asn: None,
                    organization: None,
                    country: None,
                    country_code: None,
                    region: None,
                    city: None,
                    timezone: None,
                    latitude: None,
                    longitude: None,
                    risk_score: None,
                    is_residential: None,
                    is_broadcast: None,
                    source: "ipify".to_string(),
                })
            }
        }
    }

    async fn fetch_ippure_egress(
        &self,
        client: &reqwest::Client,
    ) -> AppResult<NetworkEgressSnapshot> {
        let body = self.fetch_egress_body(client, IPPURE_URL).await?;
        parse_ippure_response(&body)
    }

    async fn fetch_egress_body(
        &self,
        client: &reqwest::Client,
        url: &'static str,
    ) -> AppResult<Vec<u8>> {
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

fn parse_ippure_response(body: &[u8]) -> AppResult<NetworkEgressSnapshot> {
    let response = serde_json::from_slice::<IpPureResponse>(body)
        .map_err(|_| AppErrorDto::new("network.egress_invalid", "IPPure 响应格式无效"))?;
    let address = response
        .ip
        .trim()
        .parse::<IpAddr>()
        .ok()
        .filter(is_public_ip)
        .ok_or_else(|| AppErrorDto::new("network.egress_invalid", "IPPure 返回的出口地址无效"))?;
    Ok(NetworkEgressSnapshot {
        address: address.to_string(),
        asn: response.asn,
        organization: bounded_external_text(response.as_organization, 160),
        country: bounded_external_text(response.country, 80),
        country_code: bounded_external_text(response.country_code, 8),
        region: bounded_external_text(response.region, 80),
        city: bounded_external_text(response.city, 80),
        timezone: bounded_external_text(response.timezone, 80),
        latitude: bounded_external_text(response.latitude, 32),
        longitude: bounded_external_text(response.longitude, 32),
        risk_score: response.fraud_score.filter(|score| *score <= 100),
        is_residential: response.is_residential,
        is_broadcast: response.is_broadcast,
        source: "IPPure".to_string(),
    })
}

fn bounded_external_text(value: Option<String>, max_chars: usize) -> Option<String> {
    value.and_then(|value| {
        let value = value.trim();
        (!value.is_empty() && value.chars().count() <= max_chars).then(|| value.to_string())
    })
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

fn select_ping_target(addresses: impl IntoIterator<Item = SocketAddr>) -> Option<PingTarget> {
    let mut ipv6_target = None;
    for address in addresses {
        match address.ip() {
            IpAddr::V4(ip) if is_public_ipv4(ip) || is_proxy_fake_ipv4(ip) => {
                return Some(PingTarget::Ipv4(ip));
            }
            IpAddr::V6(ip) if is_public_ipv6(ip) && ipv6_target.is_none() => {
                ipv6_target = Some(PingTarget::Ipv6(ip));
            }
            _ => {}
        }
    }
    ipv6_target
}

fn is_proxy_fake_ipv4(address: Ipv4Addr) -> bool {
    let [a, b, _, _] = address.octets();
    a == 198 && (b == 18 || b == 19)
}

/// Proxy TUN stacks hijack DNS into 198.18/15 and answer ICMP locally, so
/// ping round-trip time is always 0 ms; latency must be measured over HTTPS.
fn probe_over_http_required(target: PingTarget) -> bool {
    matches!(target, PingTarget::Ipv4(address) if is_proxy_fake_ipv4(address))
}

fn is_public_ip(address: &IpAddr) -> bool {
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
        download_mbps: None,
        bytes_received: 0,
        message: Some(message.to_string()),
    }
}

fn failed_latency(id: &str, name: &str, message: &str) -> NetworkLatencyResult {
    tracing::debug!(site = %name, reason = message, "ICMP latency probe did not produce a result");
    NetworkLatencyResult {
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
    fn uses_a_public_ipv6_answer_when_dns_has_no_public_ipv4_answer() {
        let target = select_ping_target(vec![
            "127.0.0.1:443".parse().expect("loopback"),
            "[fd00::1]:443".parse().expect("unique local"),
            "[2606:4700:4700::1111]:443".parse().expect("public IPv6"),
        ]);

        assert_eq!(
            target,
            Some(PingTarget::Ipv6(
                "2606:4700:4700::1111".parse().expect("public IPv6")
            ))
        );
    }

    #[test]
    fn prefers_a_public_ipv4_answer_before_a_public_ipv6_answer() {
        let target = select_ping_target(vec![
            "[2606:4700:4700::1111]:443".parse().expect("public IPv6"),
            "1.1.1.1:443".parse().expect("public IPv4"),
        ]);

        assert_eq!(
            target,
            Some(PingTarget::Ipv4("1.1.1.1".parse().expect("public IPv4")))
        );
    }

    #[test]
    fn accepts_proxy_fake_ip_for_a_hostname_latency_target() {
        let target = select_ping_target(vec![
            "198.18.42.7:443".parse().expect("proxy synthetic address"),
        ]);

        assert_eq!(
            target,
            Some(PingTarget::Ipv4(
                "198.18.42.7".parse().expect("proxy synthetic address")
            ))
        );
        assert!(!is_public_ipv4(
            "198.18.42.7".parse().expect("proxy synthetic address")
        ));
    }

    #[test]
    fn routes_proxy_fake_ip_targets_to_an_http_latency_probe() {
        assert!(probe_over_http_required(PingTarget::Ipv4(
            "198.18.0.7".parse().expect("proxy synthetic address")
        )));
        assert!(probe_over_http_required(PingTarget::Ipv4(
            "198.19.255.254".parse().expect("proxy synthetic address")
        )));
        assert!(!probe_over_http_required(PingTarget::Ipv4(
            "1.1.1.1".parse().expect("public IPv4")
        )));
        assert!(!probe_over_http_required(PingTarget::Ipv6(
            "2606:4700:4700::1111".parse().expect("public IPv6")
        )));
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
