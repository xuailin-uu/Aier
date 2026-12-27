//! Bounded manual sync: immutable revisions preserve both branches, while a
//! separate projection exposes real names, folders and native file contents.
//! Nutstore's create-only PUT is unreliable, so publication uses guarded MOVE.
use super::{domain::*, service::CloudDocumentService, sync_domain::*};
use crate::error::AppResult;
use crate::tasks::{TaskRegistry, TaskState};
use reqwest::{Client, Method, StatusCode, Url};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

const MAX_REVISIONS: usize = 200;
// Batches keep a 25% reserve; the account pacer spans all batches and jobs.
const BATCH_REQUESTS: usize = 24;
const BATCH_TRANSFER: usize = 48 * 1024 * 1024;
const MAX_REQUESTS: usize = 1800;
const MAX_BATCHES: usize = 256;
const MAX_TRANSFER: usize = 64 * 1024 * 1024;
// Native JSON strings may double when escaped inside the transport envelope;
// plain text's worst-case escaping (6x 2 MiB) also fits within this bound.
const MAX_ENVELOPE: usize = MAX_SNAPSHOT_BYTES * 2 + 16 * 1024;
const METADATA_FOLDER: &str = ".developer-toolbox";

mod projection;
mod validators;

struct Completion {
    tasks: TaskRegistry,
    id: String,
}
impl Drop for Completion {
    fn drop(&mut self) {
        self.tasks.remove(&self.id);
    }
}

impl CloudDocumentService {
    pub fn start_auto_sync(&self) {
        if self.shutdown.is_cancelled() || self.auto_sync_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let service = self.clone();
        // RunEvent::Ready runs on the UI thread, outside a Tokio runtime context.
        // Keep tracker ownership while explicitly selecting Tauri's shared runtime.
        self.tracker.spawn_on(async move {
            loop {
                if service.shutdown.is_cancelled() {
                    break;
                }
                let settings = match service.sync_settings().await {
                    Ok(settings) => settings,
                    Err(error) => {
                        tracing::warn!(code = %error.code, "could not load automatic cloud sync settings");
                        tokio::select! {
                            _ = service.shutdown.cancelled() => break,
                            _ = service.auto_sync_notify.notified() => continue,
                            _ = tokio::time::sleep(Duration::from_secs(60)) => continue,
                        }
                    }
                };
                if !settings.auto_sync_enabled || !settings.has_password {
                    tokio::select! {
                        _ = service.shutdown.cancelled() => break,
                        _ = service.auto_sync_notify.notified() => continue,
                    }
                }
                let delay = Duration::from_secs(u64::from(settings.auto_sync_interval_minutes) * 60);
                tokio::select! {
                    _ = service.shutdown.cancelled() => break,
                    _ = service.auto_sync_notify.notified() => continue,
                    _ = tokio::time::sleep(delay) => {}
                }
                if service.shutdown.is_cancelled() {
                    break;
                }
                match service.sync_documents().await {
                    Ok(report) => {
                        #[cfg(feature = "desktop")]
                        if let Some(app) = service.dialog_app.lock().clone() {
                            use tauri_specta::Event;
                            let _ = crate::contracts::CloudDocumentsAutoSynced {
                                uploaded: report.uploaded,
                                downloaded: report.downloaded,
                                conflicts: report.conflicts,
                            }.emit(&app);
                        }
                        #[cfg(not(feature = "desktop"))]
                        let _ = report;
                    }
                    Err(error) if !service.shutdown.is_cancelled() && error.code != "cloud_document.sync_busy" => {
                        tracing::warn!(code = %error.code, "automatic cloud sync failed");
                    }
                    Err(_) => {}
                }
            }
        }, tauri::async_runtime::handle().inner());
    }

    async fn sync_cache(
        &self,
        namespace: String,
        verified: Option<HashSet<String>>,
    ) -> AppResult<HashSet<String>> {
        let root = self.app_data.clone();
        self.run(None, move |_| {
            if let Some(verified) = verified {
                crate::infrastructure::cloud_sync_settings::save_cache(
                    &root,
                    namespace,
                    verified.clone(),
                )?;
                Ok(verified)
            } else {
                crate::infrastructure::cloud_sync_settings::load_cache(&root, &namespace)
            }
        })
        .await
    }
    async fn sync_job<T, F, Fut>(
        &self,
        automatic: bool,
        notify: impl FnOnce(&T) -> bool + Send + 'static,
        action: F,
    ) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce(CancellationToken) -> Fut + Send + 'static,
        Fut: Future<Output = AppResult<T>> + Send + 'static,
    {
        if self.shutdown.is_cancelled() {
            return Err(cloud_error("shutting_down", "应用正在退出"));
        }
        let permit = self
            .sync_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| cloud_error("sync_busy", "同步或连接测试正在进行"))?;
        let scoped = crate::modules::settings_operations::active_cancellation();
        let registration = if automatic || scoped.is_some() {
            self.tasks
                .register_hosted("cloud-documents", "cloud-document-sync")
        } else {
            self.tasks
                .register("cloud-documents", "cloud-document-sync")
        };
        self.tasks.set_state(&registration.id, TaskState::Running);
        let completion = Completion {
            tasks: self.tasks.clone(),
            id: registration.id,
        };
        self.tracker
            .spawn(async move {
                let _permit = permit;
                let _completion = completion;
                let result = action(scoped.unwrap_or(registration.cancellation)).await;
                if result.as_ref().is_ok_and(notify) {
                    _completion.tasks.set_completion_target(
                        &_completion.id,
                        crate::tasks::TaskCompletionTarget::CloudDocuments,
                    );
                }
                _completion.tasks.set_state(
                    &_completion.id,
                    match &result {
                        Ok(_) => TaskState::Completed,
                        Err(error)
                            if error.code.ends_with("cancelled")
                                || error.code.ends_with("shutting_down") =>
                        {
                            TaskState::Cancelled
                        }
                        Err(_) => TaskState::Failed,
                    },
                );
                result
            })
            .await
            .map_err(|_| cloud_error("sync_worker_failed", "同步任务未完成，请重试"))?
    }
    pub async fn sync_settings(&self) -> AppResult<CloudSyncSettings> {
        let root = self.app_data.clone();
        self.run(None, move |_| {
            crate::infrastructure::cloud_sync_settings::settings(&root)
        })
        .await
    }
    pub async fn save_sync_settings(
        &self,
        request: SaveCloudSyncSettingsRequest,
    ) -> AppResult<CloudSyncSettings> {
        let service = self.clone();
        let saved = self
            .sync_job(false, |_| false, move |_| async move {
                let root = service.app_data.clone();
                let protector = service.protector.clone();
                service
                    .run(None, move |_| {
                        crate::infrastructure::cloud_sync_settings::save(
                            &root,
                            request,
                            protector.as_ref(),
                        )
                    })
                    .await
            })
            .await?;
        self.auto_sync_notify.notify_one();
        Ok(saved)
    }
    pub(crate) async fn editor_password(&self) -> AppResult<String> {
        Ok(self.sync_credentials(None).await?.1.to_string())
    }

    async fn sync_credentials(
        &self,
        request: Option<SaveCloudSyncSettingsRequest>,
    ) -> AppResult<(CloudSyncSettings, Zeroizing<String>)> {
        let root = self.app_data.clone();
        let protector = self.protector.clone();
        self.run(None, move |_| {
            crate::infrastructure::cloud_sync_settings::credentials(
                &root,
                request,
                protector.as_ref(),
            )
        })
        .await
    }
    pub async fn test_sync_connection(
        &self,
        request: SaveCloudSyncSettingsRequest,
    ) -> AppResult<()> {
        let service = self.clone();
        self.sync_job(false, |_| false, move |cancel| async move {
            let (settings, password) = service.sync_credentials(Some(request)).await?;
            let mut dav = Dav::new(settings, password, cancel, service.shutdown.clone())?
                .paced(service.clone());
            let (status, _) = dav
                .request(
                    Method::from_bytes(b"PROPFIND")
                        .map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
                    dav.base.clone(),
                    None,
                    Some("0"),
                    64 * 1024,
                )
                .await?;
            if status == StatusCode::NOT_FOUND {
                return Err(cloud_error(
                    "sync_directory_missing",
                    "坚果云中找不到配置的同步目录，请核对目录名，或在坚果云创建该目录后再测试",
                ));
            }
            expected(status, &[207], "无法检查配置的同步目录")
        })
        .await
    }
    pub async fn sync_documents(&self) -> AppResult<CloudSyncReport> {
        self.sync_documents_with_progress(None).await
    }
    pub async fn sync_documents_with_progress(
        &self,
        progress: Option<SyncProgressSink>,
    ) -> AppResult<CloudSyncReport> {
        let manual = progress.is_some();
        let service = self.clone();
        let report = self
            .sync_job(
                !manual,
                move |report: &CloudSyncReport| {
                    manual || report.uploaded > 0 || report.downloaded > 0 || report.conflicts > 0
                },
                move |cancel| async move {
                    let (settings, password) = service.sync_credentials(None).await?;
                    let dav = Dav::new(settings, password, cancel, service.shutdown.clone())?
                        .paced(service.clone());
                    exchange_with_progress(&service, dav, progress).await
                },
            )
            .await?;
        if manual {
            self.auto_sync_notify.notify_one();
        }
        Ok(report)
    }
}

fn expected(status: StatusCode, codes: &[u16], message: &str) -> AppResult<()> {
    if codes.contains(&status.as_u16()) {
        return Ok(());
    }
    let (code, text): (&str, String) = match status.as_u16() {
        401 => (
            "sync_auth",
            "坚果云认证失败，请检查账号和第三方应用密码".into(),
        ),
        403 => (
            "sync_permission",
            format!("{message}，坚果云拒绝了该操作（HTTP 403），请检查同步目录权限"),
        ),
        429 => (
            "sync_rate_limit",
            "坚果云请求频率已达上限，请稍后再同步".into(),
        ),
        507 => ("sync_quota", "坚果云空间或流量不足，本地内容已保留".into()),
        _ => ("sync_protocol", message.into()),
    };
    let error = cloud_error(code, &text);
    tracing::warn!(target: "cloud_documents::sync", %status, stage = message, request_id = %error.request_id, "WebDAV operation rejected");
    Err(error)
}

struct Dav {
    client: Client,
    base: Url,
    account: String,
    password: Zeroizing<String>,
    cancel: CancellationToken,
    shutdown: CancellationToken,
    deadline: Instant,
    requests: usize,
    transferred: usize,
    staged: usize,
    batch_requests: usize,
    batch: usize,
    operation_deadline: Instant,
    rate_owner: Option<CloudDocumentService>,
    progress: Option<SyncProgressSink>,
    percent: u32,
}
impl Dav {
    fn new(
        settings: CloudSyncSettings,
        password: Zeroizing<String>,
        cancel: CancellationToken,
        shutdown: CancellationToken,
    ) -> AppResult<Self> {
        let mut base = Url::parse(&settings.server_url)
            .map_err(|_| cloud_error("invalid_sync_config", "服务器地址无效"))?;
        base.path_segments_mut()
            .map_err(|_| cloud_error("invalid_sync_config", "服务器路径无效"))?
            .pop_if_empty()
            .push(&settings.remote_folder)
            .push("");
        let client = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(15))
            .pool_max_idle_per_host(1)
            .build()
            .map_err(|_| cloud_error("sync_network", "无法初始化同步网络连接"))?;
        Ok(Self {
            client,
            base,
            account: settings.account,
            password,
            cancel,
            shutdown,
            deadline: Instant::now() + Duration::from_secs(120),
            requests: 0,
            transferred: 0,
            staged: 0,
            batch_requests: 0,
            batch: 1,
            operation_deadline: Instant::now() + Duration::from_secs(2 * 60 * 60),
            rate_owner: None,
            progress: None,
            percent: 0,
        })
    }
    fn paced(mut self, service: CloudDocumentService) -> Self {
        self.rate_owner = Some(service);
        self
    }
    fn rate_scope(&self) -> String {
        format!(
            "{:x}",
            Sha256::digest(format!(
                "{}:{}",
                self.base.origin().ascii_serialization(),
                self.account.to_lowercase()
            ))
        )
    }
    fn emit(&mut self, percent: u32, phase: &str) -> AppResult<()> {
        self.percent = percent;
        if let Some(sink) = &self.progress {
            sink(CloudSyncProgress {
                percent,
                phase: phase.into(),
            })?;
        }
        Ok(())
    }
    async fn pace(&self) -> AppResult<()> {
        let Some(service) = &self.rate_owner else {
            return Ok(());
        };
        let scope = self.rate_scope();
        let delay = service
            .sync_rate_action(self.cancel.clone(), move |root| {
                crate::infrastructure::cloud_sync_rate_limit::reserve(
                    root,
                    &scope,
                    chrono::Utc::now().timestamp_millis(),
                )
            })
            .await?;
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(delay)) => self.check(),
            _ = self.cancel.cancelled() => Err(cloud_error("cancelled", "同步已取消，本地内容已保留")),
            _ = self.shutdown.cancelled() => Err(cloud_error("shutting_down", "应用正在退出")),
        }
    }
    fn next_batch(&mut self, body_bytes: usize, response_limit: usize) -> AppResult<()> {
        if body_bytes.saturating_add(response_limit) > BATCH_TRANSFER {
            return Err(cloud_error("sync_budget", "单个同步请求超过安全传输预算"));
        }
        if self.batch_requests >= BATCH_REQUESTS
            || self
                .transferred
                .saturating_add(body_bytes)
                .saturating_add(response_limit)
                > BATCH_TRANSFER
            || self.deadline.saturating_duration_since(Instant::now()) < Duration::from_secs(20)
        {
            if self.batch >= MAX_BATCHES {
                return Err(cloud_error(
                    "sync_budget",
                    "本次同步批次达到安全上限，已完成文件保留，可稍后继续",
                ));
            }
            self.batch += 1;
            self.batch_requests = 0;
            self.transferred = 0;
            self.deadline = Instant::now() + Duration::from_secs(120);
            self.emit(self.percent, &format!("继续同步第 {} 批", self.batch))?;
        }
        Ok(())
    }
    fn check(&self) -> AppResult<()> {
        if self.cancel.is_cancelled() || self.shutdown.is_cancelled() {
            return Err(cloud_error("cancelled", "同步已取消，已完成修订保留"));
        }
        if Instant::now() >= self.operation_deadline {
            return Err(cloud_error(
                "sync_timeout",
                "同步已超时，已完成修订保留，请重试继续",
            ));
        }
        Ok(())
    }
    fn file_url(&self, name: &str) -> AppResult<Url> {
        RemoteRevision::parse(name)?;
        self.path_url(&[METADATA_FOLDER.into(), name.into()], false)
    }
    fn path_url(&self, path: &[String], folder: bool) -> AppResult<Url> {
        let mut url = self.base.clone();
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| cloud_error("invalid_sync_data", "同步地址无效"))?;
        segments.pop_if_empty();
        for name in path {
            validate_name(name)?;
            segments.push(name);
        }
        if folder {
            segments.push("");
        }
        drop(segments);
        Ok(url)
    }
    async fn request(
        &mut self,
        method: Method,
        url: Url,
        body: Option<Vec<u8>>,
        depth: Option<&str>,
        limit: usize,
    ) -> AppResult<(StatusCode, Vec<u8>)> {
        let mut headers = reqwest::header::HeaderMap::new();
        if let Some(depth) = depth {
            headers.insert(
                "Depth",
                reqwest::header::HeaderValue::from_str(depth)
                    .map_err(|_| cloud_error("sync_protocol", "目录深度无效"))?,
            );
        }
        let (status, bytes, _) = self
            // Plain reads verify immutable hashes or compare bytes themselves;
            // only callers retaining a validator need the DAV fallback.
            .request_raw(method, url, body, limit, headers)
            .await?;
        Ok((status, bytes))
    }
    async fn request_details(
        &mut self,
        method: Method,
        url: Url,
        body: Option<Vec<u8>>,
        limit: usize,
        headers: reqwest::header::HeaderMap,
    ) -> AppResult<(StatusCode, Vec<u8>, Option<String>)> {
        let mut result = self
            .request_raw(method.clone(), url.clone(), body, limit, headers.clone())
            .await?;
        if (method != Method::GET && method != Method::HEAD)
            || result.0 != StatusCode::OK
            || result.2.is_some()
        {
            return Ok(result);
        }
        let head = method == Method::HEAD;
        let method = if head { Method::GET } else { method };
        if head {
            // Nutstore can omit ETag from both HEAD and DAV properties while
            // providing a strong token on GET. Keep its token for the later
            // conditional mutation, but preserve HEAD's empty-body contract.
            result = self
                .request_raw(Method::GET, url.clone(), None, limit, headers.clone())
                .await?;
            if result.0 != StatusCode::OK || result.2.is_some() {
                return Ok((result.0, Vec::new(), result.2));
            }
        }
        // Some DAV deployments expose getetag only through PROPFIND. A later
        // property lookup alone cannot bind a validator to the bytes just read:
        // re-read conditionally, and abort if either version or bytes changed.
        let mut properties = reqwest::header::HeaderMap::new();
        properties.insert("Depth", reqwest::header::HeaderValue::from_static("0"));
        properties.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("application/xml; charset=utf-8"),
        );
        let (status, xml, _) = self
            .request_raw(
                Method::from_bytes(b"PROPFIND")
                    .map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
                url.clone(),
                Some(br#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:"><d:prop><d:getetag/></d:prop></d:propfind>"#.to_vec()),
                64 * 1024,
                properties,
            )
            .await?;
        expected(status, &[207], "无法读取远端版本属性，未覆盖已有文件")?;
        let Some(etag) = validators::property_etag(&xml, &url)? else {
            // Keep the existing fail-closed guard for genuinely missing/weak
            // validators. Never replace If-Match with an unconditional write.
            if head {
                result.1.clear();
            }
            return Ok(result);
        };
        let mut conditional = headers;
        conditional.insert(
            reqwest::header::IF_MATCH,
            reqwest::header::HeaderValue::from_str(&etag)
                .map_err(|_| cloud_error("sync_protocol", "远端版本标记无效"))?,
        );
        let checked = self
            .request_raw(method, url, None, limit, conditional)
            .await?;
        if checked.0 != StatusCode::OK
            || checked.1 != result.1
            || checked.2.as_ref().is_some_and(|value| value != &etag)
        {
            return Err(cloud_error(
                "sync_modified",
                "读取版本校验期间远端已改变，请重新同步；本地内容已保留",
            ));
        }
        Ok((
            checked.0,
            if head { Vec::new() } else { checked.1 },
            Some(etag),
        ))
    }
    async fn request_raw(
        &mut self,
        method: Method,
        url: Url,
        body: Option<Vec<u8>>,
        limit: usize,
        headers: reqwest::header::HeaderMap,
    ) -> AppResult<(StatusCode, Vec<u8>, Option<String>)> {
        self.check()?;
        if self.requests >= MAX_REQUESTS {
            return Err(cloud_error(
                "sync_budget",
                "本次同步达到安全请求总预算，已完成文件保留，可稍后继续",
            ));
        }
        self.pace().await?;
        self.next_batch(body.as_ref().map_or(0, Vec::len), limit)?;
        self.requests += 1;
        self.batch_requests += 1;
        self.transferred += body.as_ref().map_or(0, Vec::len);
        if self.transferred > MAX_TRANSFER {
            return Err(cloud_error(
                "sync_budget",
                "本批同步传输超过安全预算，本地内容已保留",
            ));
        }
        #[cfg(test)]
        let diagnostic_method = method.as_str().to_owned();
        let request = self
            .client
            .request(method, url)
            .basic_auth(&self.account, Some(self.password.as_str()))
            .headers(headers)
            .body(body.unwrap_or_default());
        let rate = self
            .rate_owner
            .clone()
            .map(|service| (service, self.rate_scope()));
        let operation = async {
            let mut response = request
                .send()
                .await
                .map_err(|_| cloud_error("sync_network", "无法连接坚果云，请检查网络后重试"))?;
            let status = response.status();
            #[cfg(test)]
            if std::env::var("TOOLBOX_CLOUD_READONLY_DIAGNOSTIC").as_deref() == Ok("1") {
                let marker = response
                    .headers()
                    .get(reqwest::header::ETAG)
                    .and_then(|value| value.to_str().ok());
                let kind = match marker {
                    None => "absent",
                    Some(value) if value.starts_with("W/") => "weak",
                    Some(value) if validators::strong_etag(value).is_some() => "strong",
                    Some(_) => "unsupported",
                };
                eprintln!(
                    "CLOUD_READONLY_HEADER method={} status={} etagKind={} etagLength={}",
                    diagnostic_method,
                    status.as_u16(),
                    kind,
                    marker.map_or(0, str::len)
                );
            }
            if matches!(status.as_u16(), 429 | 503) {
                let now = chrono::Utc::now().timestamp_millis();
                let delay = crate::infrastructure::cloud_sync_rate_limit::retry_after(
                    response
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|value| value.to_str().ok()),
                    now,
                    if status.as_u16() == 429 { 1800 } else { 60 },
                );
                return Ok((status, Vec::new(), None, Some((now, delay))));
            }
            let etag = response
                .headers()
                .get(reqwest::header::ETAG)
                .and_then(|value| value.to_str().ok())
                .and_then(validators::strong_etag);
            if response
                .content_length()
                .is_some_and(|length| length > limit as u64)
            {
                return Err(cloud_error("sync_budget", "远端响应超过大小限制"));
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| cloud_error("sync_network", "同步传输中断，本地内容已保留"))?
            {
                self.transferred += chunk.len();
                if bytes.len() + chunk.len() > limit || self.transferred > MAX_TRANSFER {
                    return Err(cloud_error("sync_budget", "远端数据或本次流量超过限制"));
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok((status, bytes, etag, None))
        };
        let cancel = self.cancel.clone();
        let shutdown = self.shutdown.clone();
        let deadline = self.deadline.min(self.operation_deadline);
        let result = tokio::select! {
            result = operation => result,
            () = cancel.cancelled() => Err(cloud_error("cancelled", "同步已取消")),
            () = shutdown.cancelled() => Err(cloud_error("shutting_down", "应用正在退出")),
            () = tokio::time::sleep_until(deadline) => Err(cloud_error("sync_timeout", "同步超时，本地内容已保留")),
        };
        // Keep blocking metadata writes outside the cancellable network future.
        // The tracked parent awaits their terminal result before releasing ownership.
        let (status, bytes, etag, cooldown) = result?;
        if let Some((service, scope)) = rate {
            service
                .sync_rate_action(self.cancel.clone(), move |root| {
                    if let Some((now, delay)) = cooldown {
                        crate::infrastructure::cloud_sync_rate_limit::defer(
                            root, &scope, now, delay,
                        )
                    } else {
                        crate::infrastructure::cloud_sync_rate_limit::complete(
                            root,
                            &scope,
                            chrono::Utc::now().timestamp_millis(),
                        )
                    }
                })
                .await?;
        }
        if cooldown.is_some() {
            return Err(cloud_error(
                "sync_rate_limit",
                "远端已限流或暂不可用，已记录冷却时间；本地内容已保留，稍后继续",
            ));
        }
        Ok((status, bytes, etag))
    }
}

fn listing(data: &[u8]) -> AppResult<Vec<RemoteRevision>> {
    use quick_xml::{Reader, events::Event};
    let mut reader = Reader::from_reader(data);
    let mut output = Vec::new();
    let mut responses = 0;
    loop {
        match reader
            .read_event()
            .map_err(|_| cloud_error("invalid_sync_data", "远端目录 XML 无效"))?
        {
            Event::Start(event) if event.local_name().as_ref() == b"response" => {
                responses += 1;
                if responses >= 700 {
                    return Err(cloud_error("sync_budget", "同步目录过大，无法保证完整列举"));
                }
            }
            Event::Start(event) if event.local_name().as_ref() == b"href" => {
                let href = reader
                    .read_text(event.name())
                    .map_err(|_| cloud_error("invalid_sync_data", "远端文件地址无效"))?;
                let href = href
                    .decode()
                    .map_err(|_| cloud_error("invalid_sync_data", "远端文件地址编码无效"))?;
                let href = quick_xml::escape::unescape(&href)
                    .map_err(|_| cloud_error("invalid_sync_data", "远端文件地址编码无效"))?;
                let name = href.rsplit('/').next().unwrap_or_default();
                if let Ok(item) = RemoteRevision::parse(name) {
                    output.push(item);
                }
                if output.len() > MAX_REVISIONS {
                    return Err(cloud_error(
                        "sync_budget",
                        "同步目录超过 200 个历史修订，请使用新的同步目录或先归档",
                    ));
                }
            }
            Event::DocType(_) => {
                return Err(cloud_error(
                    "invalid_sync_data",
                    "同步目录不允许 XML 文档类型声明",
                ));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let mut unique = HashSet::new();
    if output
        .iter()
        .any(|item| !unique.insert((&item.id, &item.revision)))
    {
        return Err(cloud_error("invalid_sync_data", "远端存在重复修订"));
    }
    Ok(output)
}

pub type SyncProgressSink =
    std::sync::Arc<dyn Fn(CloudSyncProgress) -> AppResult<()> + Send + Sync>;
// At most 200 remote + 200 local revisions, 256 batch and 5 phase updates.
// No timer or producer queue; a disconnected consumer fails the next checkpoint.
#[cfg(test)]
async fn exchange(service: &CloudDocumentService, dav: Dav) -> AppResult<CloudSyncReport> {
    exchange_with_progress(service, dav, None).await
}
async fn read_sync_collection(
    dav: &mut Dav,
    directory: Url,
    read_error: &str,
    create_error: &str,
) -> AppResult<Vec<u8>> {
    let propfind =
        Method::from_bytes(b"PROPFIND").map_err(|_| cloud_error("sync_protocol", "协议无效"))?;
    let (mut status, mut bytes) = dav
        .request(
            propfind.clone(),
            directory.clone(),
            None,
            Some("1"),
            2 * 1024 * 1024,
        )
        .await?;
    if status == StatusCode::NOT_FOUND {
        let (created, _) = dav
            .request(
                Method::from_bytes(b"MKCOL")
                    .map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
                directory.clone(),
                None,
                None,
                64 * 1024,
            )
            .await?;
        // Another device may have created the collection between PROPFIND and MKCOL.
        expected(created, &[201, 405], create_error)?;
        (status, bytes) = dav
            .request(propfind, directory, None, Some("1"), 2 * 1024 * 1024)
            .await?;
    }
    expected(status, &[207], read_error)?;
    Ok(bytes)
}

async fn exchange_with_progress(
    service: &CloudDocumentService,
    mut dav: Dav,
    progress: Option<SyncProgressSink>,
) -> AppResult<CloudSyncReport> {
    dav.progress = progress;
    dav.emit(0, "检查同步目录")?;
    let root = dav.base.clone();
    let bytes =
        read_sync_collection(&mut dav, root, "无法读取同步目录", "无法创建同步目录").await?;
    let legacy = service.run(None, move |_| listing(&bytes)).await?;
    let metadata = dav.path_url(&[METADATA_FOLDER.into()], true)?;
    let bytes = read_sync_collection(
        &mut dav,
        metadata,
        "无法读取同步元数据目录",
        "无法创建同步元数据目录",
    )
    .await?;
    projection::recover_stages(service, &mut dav, bytes.clone()).await?;
    let mut remote = service.run(None, move |_| listing(&bytes)).await?;
    let internal_names = remote
        .iter()
        .map(|item| item.name.clone())
        .collect::<HashSet<_>>();
    let legacy_names = legacy
        .iter()
        .map(|item| item.name.clone())
        .collect::<HashSet<_>>();
    for item in &legacy {
        if !internal_names.contains(&item.name) {
            remote.push(item.clone());
        }
    }
    if remote.len() > MAX_REVISIONS {
        return Err(cloud_error("sync_budget", "同步历史超过 200 个修订"));
    }
    let mut projection = projection::Projection::load(&mut dav).await?;
    let mut names = remote
        .iter()
        .map(|item| item.name.clone())
        .collect::<HashSet<_>>();
    let known = remote
        .iter()
        .map(|item| (item.id.clone(), item.revision.clone()))
        .collect::<HashSet<_>>();
    let (library_id, catalog) = service
        .run(None, |files| {
            Ok((files.library.id.clone(), files.catalog()?))
        })
        .await?;
    let namespace = format!(
        "{:x}",
        Sha256::digest(format!("{}:{}:{}", dav.base, dav.account, library_id))
    );
    let mut verified = service.sync_cache(namespace.clone(), None).await?;
    verified.retain(|name| names.contains(name));
    if catalog.len() > MAX_REVISIONS {
        return Err(cloud_error(
            "sync_budget",
            "手动同步首版最多处理 200 个文档和目录",
        ));
    }
    let mut parents = catalog
        .iter()
        .filter(|meta| meta.kind == CloudDocumentKind::Folder)
        .map(|meta| meta.id.clone())
        .collect::<HashSet<_>>();
    let mut report = CloudSyncReport::default();
    let mut validated_legacy = HashMap::new();
    let remote_total = remote.len().max(1);
    while !remote.is_empty() {
        dav.emit(
            5 + ((remote_total - remote.len()) * 40 / remote_total) as u32,
            "接收并校验远端修订",
        )?;
        dav.check()?;
        let ready = remote.iter().position(|item| {
            (item.parent.is_none() || item.parent.as_ref().is_some_and(|id| parents.contains(id)))
                && !remote
                    .iter()
                    .any(|base| base.id == item.id && item.base.as_ref() == Some(&base.revision))
        });
        let index = ready
            .ok_or_else(|| cloud_error("invalid_sync_data", "远端修订或目录依赖缺失、存在循环"))?;
        let item = remote.remove(index);
        if verified.contains(&item.name) && !legacy_names.contains(&item.name) {
            let source = item.clone();
            if service
                .run(None, move |files| files.has_sync_source(&source))
                .await?
            {
                if item.folder {
                    parents.insert(item.id);
                }
                continue;
            }
        }
        let url = if internal_names.contains(&item.name) {
            dav.file_url(&item.name)?
        } else {
            dav.path_url(std::slice::from_ref(&item.name), false)?
        };
        let (status, data) = dav
            .request(Method::GET, url, None, None, MAX_ENVELOPE)
            .await?;
        expected(status, &[200], "远端修订未完整到达，请稍后重试")?;
        let protect = item.folder
            && catalog.iter().any(|meta| {
                !meta.deleted
                    && !known.contains(&(meta.id.clone(), meta.revision.clone()))
                    && is_descendant(meta, &item.id, &catalog)
            });
        let parent_item = item.clone();
        let applied = service
            .run(None, move |files| {
                let envelope: SyncEnvelope = serde_json::from_slice(&data)
                    .map_err(|_| cloud_error("invalid_sync_data", "远端同步文档格式无效"))?;
                if envelope.schema_version != 1
                    || RemoteRevision::from_meta(&envelope.document.meta) != item
                {
                    return Err(cloud_error(
                        "invalid_sync_data",
                        "远端文件名和修订清单不匹配",
                    ));
                }
                let applied = files.receive_sync(envelope.document, protect)?;
                Ok((applied, format!("{:x}", Sha256::digest(&data))))
            })
            .await?;
        report.downloaded += u32::from(applied.0.0);
        report.conflicts += u32::from(applied.0.1);
        validated_legacy.insert(parent_item.name.clone(), applied.1);
        verified.insert(parent_item.name.clone());
        service
            .sync_cache(namespace.clone(), Some(verified.clone()))
            .await?;
        if parent_item.folder {
            parents.insert(parent_item.id);
        }
    }
    // Only validated application envelopes are relocated; ordinary remote files
    // and folders are never treated as transport records based on their suffix.
    for item in legacy {
        projection::migrate_legacy(
            service,
            &mut dav,
            &item,
            internal_names.contains(&item.name),
            validated_legacy.get(&item.name).map(String::as_str),
        )
        .await?;
    }
    projection
        .receive_edits(service, &mut dav, &mut report)
        .await?;
    let catalog = service.run(None, |files| files.catalog()).await?;
    if catalog.len() > MAX_REVISIONS {
        return Err(cloud_error(
            "sync_budget",
            "合并后超过本次 200 项预算，已完成修改保留",
        ));
    }
    if names.len()
        + catalog
            .iter()
            .filter(|meta| !names.contains(&RemoteRevision::from_meta(meta).name))
            .count()
        > MAX_REVISIONS
    {
        return Err(cloud_error(
            "sync_budget",
            "同步历史将超过 200 个修订，请在设置中使用新的同步目录继续；本地内容已保留",
        ));
    }
    let upload_total = catalog.len().max(1);
    for (upload_index, meta) in catalog.into_iter().enumerate() {
        dav.emit(
            45 + (upload_index * 45 / upload_total) as u32,
            "上传并校验本地修订",
        )?;
        dav.check()?;
        let name = RemoteRevision::from_meta(&meta).name;
        if names.contains(&name) {
            continue;
        }
        let (name, body) = service
            .run(None, move |files| {
                let document = files.read(&meta.id)?;
                if document.waiting_for_sync {
                    return Err(cloud_error(
                        "sync_incomplete",
                        "本地修订尚未完整到齐，未上传不完整文档",
                    ));
                }
                let name = RemoteRevision::from_meta(&document.meta).name;
                let body = serde_json::to_vec(&SyncEnvelope {
                    schema_version: 1,
                    document,
                })
                .map_err(|_| cloud_error("invalid_sync_data", "无法序列化同步修订"))?;
                Ok((name, body))
            })
            .await?;
        if body.len() > MAX_ENVELOPE {
            return Err(cloud_error("sync_budget", "单个同步修订超过大小限制"));
        }
        let url = dav.file_url(&name)?;
        // A fresh UUID names an immutable revision. A lost response can be retried
        // by re-listing; never PUT to an existing remote object or shared head.
        let (status, _) = dav
            .request(
                Method::PUT,
                url.clone(),
                Some(body.clone()),
                None,
                64 * 1024,
            )
            .await?;
        expected(status, &[201], "远端修订已存在或上传失败，请重新同步确认")?;
        let (status, saved) = dav
            .request(Method::GET, url, None, None, MAX_ENVELOPE)
            .await?;
        expected(status, &[200], "无法确认已上传的修订")?;
        if saved != body {
            return Err(cloud_error(
                "invalid_sync_data",
                "上传后校验失败，本地内容已保留",
            ));
        }
        report.uploaded += 1;
        verified.insert(name.clone());
        service
            .sync_cache(namespace.clone(), Some(verified.clone()))
            .await?;
        names.insert(name);
    }
    let latest = service.run(None, |files| files.catalog()).await?;
    if latest
        .iter()
        .any(|meta| !names.contains(&RemoteRevision::from_meta(meta).name))
    {
        return Err(cloud_error(
            "sync_modified",
            "同步期间有新的本地修改，请再次同步",
        ));
    }
    dav.emit(90, "发布文档目录")?;
    projection
        .publish(service, &mut dav, latest.clone(), &verified)
        .await?;
    let root = service.app_data.clone();
    service
        .run(None, move |files| {
            crate::infrastructure::cloud_document_activity::update(
                &root,
                &files.library.id,
                &latest,
                None,
                true,
            )
        })
        .await?;
    dav.emit(100, "同步完成")?;
    Ok(report)
}

fn is_descendant(meta: &CloudDocumentMeta, id: &str, catalog: &[CloudDocumentMeta]) -> bool {
    let by_id = catalog
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect::<HashMap<_, _>>();
    let mut parent = meta.parent_id.as_deref();
    for _ in 0..MAX_DEPTH {
        match parent {
            Some(value) if value == id => return true,
            Some(value) => parent = by_id.get(value).and_then(|item| item.parent_id.as_deref()),
            None => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests;
