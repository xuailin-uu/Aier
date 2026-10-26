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
const MAX_REQUESTS: usize = 450;
const MAX_TRANSFER: usize = 64 * 1024 * 1024;
// Native JSON strings may double when escaped inside the transport envelope;
// plain text's worst-case escaping (6x 2 MiB) also fits within this bound.
const MAX_ENVELOPE: usize = MAX_SNAPSHOT_BYTES * 2 + 16 * 1024;
const METADATA_FOLDER: &str = ".developer-toolbox";

mod projection;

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
    async fn sync_job<T, F, Fut>(&self, action: F) -> AppResult<T>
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
        let registration = self
            .tasks
            .register("cloud-documents", "cloud-document-sync");
        self.tasks.set_state(&registration.id, TaskState::Running);
        let completion = Completion {
            tasks: self.tasks.clone(),
            id: registration.id,
        };
        self.tracker
            .spawn(async move {
                let _permit = permit;
                let _completion = completion;
                let result = action(registration.cancellation).await;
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
            .sync_job(move |_| async move {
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
        self.sync_job(move |cancel| async move {
            let (settings, password) = service.sync_credentials(Some(request)).await?;
            let mut dav = Dav::new(settings, password, cancel, service.shutdown.clone())?;
            let base = Url::parse("https://dav.jianguoyun.com/dav/")
                .map_err(|_| cloud_error("invalid_sync_config", "服务器地址无效"))?;
            let (status, _) = dav
                .request(
                    Method::from_bytes(b"PROPFIND")
                        .map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
                    base,
                    None,
                    Some("0"),
                    64 * 1024,
                )
                .await?;
            expected(status, &[207], "无法连接坚果云，请检查账号和应用密码")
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
            .sync_job(move |cancel| async move {
                let (settings, password) = service.sync_credentials(None).await?;
                let dav = Dav::new(settings, password, cancel, service.shutdown.clone())?;
                exchange_with_progress(&service, dav, progress).await
            })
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
    let (code, text) = match status.as_u16() {
        401 | 403 => (
            "sync_auth",
            "坚果云认证或目录权限不足，请检查账号、应用密码和同步目录",
        ),
        429 => ("sync_rate_limit", "坚果云请求频率已达上限，请稍后再同步"),
        507 => ("sync_quota", "坚果云空间或流量不足，本地内容已保留"),
        _ => ("sync_protocol", message),
    };
    Err(cloud_error(code, text))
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
        })
    }
    fn check(&self) -> AppResult<()> {
        if self.cancel.is_cancelled() || self.shutdown.is_cancelled() {
            return Err(cloud_error("cancelled", "同步已取消，已完成修订保留"));
        }
        if Instant::now() >= self.deadline {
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
            .request_details(method, url, body, limit, headers)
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
        self.check()?;
        self.requests += 1;
        self.transferred += body.as_ref().map_or(0, Vec::len);
        if self.requests > MAX_REQUESTS || self.transferred > MAX_TRANSFER {
            return Err(cloud_error(
                "sync_budget",
                "本次同步达到请求或 64 MiB 流量上限，请重试继续",
            ));
        }
        let request = self
            .client
            .request(method, url)
            .basic_auth(&self.account, Some(self.password.as_str()))
            .headers(headers)
            .body(body.unwrap_or_default());
        let operation = async {
            let mut response = request
                .send()
                .await
                .map_err(|_| cloud_error("sync_network", "无法连接坚果云，请检查网络后重试"))?;
            let status = response.status();
            let etag = response
                .headers()
                .get(reqwest::header::ETAG)
                .and_then(|value| value.to_str().ok())
                .filter(|value| {
                    // Nutstore also returns bare strong validators. Preserve
                    // the exact server token for If-Match; reject weak ones.
                    !value.is_empty() && value.len() <= 512 && !value.starts_with("W/")
                })
                .map(str::to_owned);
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
            Ok((status, bytes, etag))
        };
        let cancel = self.cancel.clone();
        let shutdown = self.shutdown.clone();
        let deadline = self.deadline;
        tokio::select! {
            result = operation => result,
            () = cancel.cancelled() => Err(cloud_error("cancelled", "同步已取消")),
            () = shutdown.cancelled() => Err(cloud_error("shutting_down", "应用正在退出")),
            () = tokio::time::sleep_until(deadline) => Err(cloud_error("sync_timeout", "同步超时，本地内容已保留")),
        }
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
// At most 200 remote + 200 local revisions and 5 phase updates per operation.
// No timer or producer queue; a disconnected consumer fails the next checkpoint.
#[cfg(test)]
async fn exchange(service: &CloudDocumentService, dav: Dav) -> AppResult<CloudSyncReport> {
    exchange_with_progress(service, dav, None).await
}
async fn exchange_with_progress(
    service: &CloudDocumentService,
    mut dav: Dav,
    progress: Option<SyncProgressSink>,
) -> AppResult<CloudSyncReport> {
    let emit = |percent, phase: &str| -> AppResult<()> {
        if let Some(sink) = &progress {
            sink(CloudSyncProgress {
                percent,
                phase: phase.into(),
            })?;
        }
        Ok(())
    };
    emit(0, "检查同步目录")?;
    let propfind =
        Method::from_bytes(b"PROPFIND").map_err(|_| cloud_error("sync_protocol", "协议无效"))?;
    let (status, mut bytes) = dav
        .request(
            propfind.clone(),
            dav.base.clone(),
            None,
            Some("1"),
            2 * 1024 * 1024,
        )
        .await?;
    if status == StatusCode::NOT_FOUND {
        let (status, _) = dav
            .request(
                Method::from_bytes(b"MKCOL")
                    .map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
                dav.base.clone(),
                None,
                None,
                64 * 1024,
            )
            .await?;
        expected(status, &[201, 405], "无法创建同步目录")?;
        let (status, data) = dav
            .request(propfind, dav.base.clone(), None, Some("1"), 2 * 1024 * 1024)
            .await?;
        expected(status, &[207], "无法读取同步目录")?;
        bytes = data;
    } else {
        expected(status, &[207], "无法读取同步目录")?;
    }
    let legacy = service.run(None, move |_| listing(&bytes)).await?;
    let metadata = dav.path_url(&[METADATA_FOLDER.into()], true)?;
    let (status, _) = dav
        .request(
            Method::from_bytes(b"MKCOL").map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
            metadata.clone(),
            None,
            None,
            64 * 1024,
        )
        .await?;
    expected(status, &[201, 405], "无法创建同步元数据目录")?;
    let (status, bytes) = dav
        .request(
            Method::from_bytes(b"PROPFIND")
                .map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
            metadata,
            None,
            Some("1"),
            2 * 1024 * 1024,
        )
        .await?;
    expected(status, &[207], "无法读取同步元数据目录")?;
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
        emit(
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
        emit(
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
    emit(90, "发布文档目录")?;
    projection
        .publish(service, &mut dav, latest.clone())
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
    emit(100, "同步完成")?;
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
