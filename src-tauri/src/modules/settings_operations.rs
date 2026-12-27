//! One process-owned receipt per settings action. The request (including
//! secret changes) moves directly into the original service. Only the
//! current status and the result needed by the original caller are retained.
mod execute;

// A scope follows this future across Tokio workers and cannot accidentally
// authorize a separate operation using the same plugin or settings service.
tokio::task_local! {
    static ACTIVE_OPERATION: CancellationToken;
}

pub(crate) fn active_cancellation() -> Option<CancellationToken> {
    ACTIVE_OPERATION
        .try_with(CancellationToken::child_token)
        .ok()
}

use crate::app::AppState;
use crate::error::{AppErrorDto, AppResult};
use crate::modules::ai::domain::{
    AiModelIdRequest, AiProviderTestResult, FetchAiModelsResponse, ProbeAiProviderRequest,
    ProviderOAuthRequest,
};
use crate::modules::cloud_documents::domain::{
    CloudBatchAction, CloudBatchReport, CloudBatchRequest, CloudUploadProgress, CloudUploadReport,
    UploadCloudDocumentsRequest,
};
use crate::modules::cloud_documents::sync_domain::{
    CloudSyncProgress, CloudSyncReport, SaveCloudSyncSettingsRequest,
};
use crate::modules::mcp_plugins::domain::{
    AuthorizeMcpPluginRequest, InstallMcpPluginRequest, McpAuthorizationLink,
    McpPluginOperationRequest, McpPluginTestResult,
};
use crate::modules::parser_engines::domain::{
    MarkItDownSampleSuiteResult, MinerUSampleProgressEvent, MinerUSampleTestResult,
    ParserEngineTestResult, RunMarkItDownSamplesRequest, TestMarkItDownRequest, TestMinerURequest,
    TestMinerUSampleRequest,
};
use crate::modules::translation::domain::{
    TestTranslationProviderRequest, TranslationProviderTestResult,
};
use crate::modules::vector_databases::domain::{
    TestVectorDatabaseConnectionRequest, VectorDatabaseTestResult,
};
use crate::modules::web_search::domain::{
    FirecrawlTestResult, TestFirecrawlRequest, TestWebSearchProviderRequest,
    WebSearchProviderTestResult,
};
use crate::tasks::TaskState;
use futures::FutureExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

#[derive(Deserialize, Type)]
#[serde(
    rename_all = "camelCase",
    tag = "kind",
    content = "request",
    deny_unknown_fields
)]
pub enum SettingsOperationRequest {
    ModelBatch(Vec<SettingsModelTarget>),
    ModelTest(AiModelIdRequest),
    ProviderProbe(ProbeAiProviderRequest),
    ProviderLogin(ProviderOAuthRequest),
    McpInstall(InstallMcpPluginRequest),
    McpTest(McpPluginOperationRequest),
    McpLogin(AuthorizeMcpPluginRequest),
    MarkitdownTest(TestMarkItDownRequest),
    MarkitdownInstall(TestMarkItDownRequest),
    MarkitdownSamples(RunMarkItDownSamplesRequest),
    MineruTest(TestMinerURequest),
    MineruSample(TestMinerUSampleRequest),
    SearchTest(TestWebSearchProviderRequest),
    FirecrawlTest(Option<TestFirecrawlRequest>),
    TranslationTest(TestTranslationProviderRequest),
    VectorTest(Box<TestVectorDatabaseConnectionRequest>),
    SyncTest(Box<SaveCloudSyncSettingsRequest>),
    CloudSync,
    CloudUpload(HostedCloudUpload),
    CloudBatch(HostedCloudBatch),
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostedCloudUpload {
    library_id: String,
    request: UploadCloudDocumentsRequest,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostedCloudBatch {
    library_id: String,
    request: CloudBatchRequest,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostedCloudBatchResult {
    action: CloudBatchAction,
    report: CloudBatchReport,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsModelTarget {
    id: String,
    model_version: String,
    provider_version: String,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum SettingsOperationResult {
    ModelBatch,
    ModelTest(AiProviderTestResult),
    ProviderProbe(FetchAiModelsResponse),
    ProviderLogin(String),
    McpInstall(String),
    McpTest(Box<McpPluginTestResult>),
    McpLogin(String),
    MarkitdownTest(ParserEngineTestResult),
    MarkitdownInstall(ParserEngineTestResult),
    MarkitdownSamples(MarkItDownSampleSuiteResult),
    MineruTest(ParserEngineTestResult),
    MineruSample(Box<MinerUSampleTestResult>),
    SearchTest(WebSearchProviderTestResult),
    FirecrawlTest(FirecrawlTestResult),
    TranslationTest(TranslationProviderTestResult),
    VectorTest(VectorDatabaseTestResult),
    SyncTest,
    CloudSync(CloudSyncReport),
    CloudUpload(Option<Box<CloudUploadReport>>),
    CloudBatch(HostedCloudBatchResult),
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SettingsModelOutcome {
    id: String,
    failure: Option<String>,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum SettingsOperationProgress {
    Mineru(MinerUSampleProgressEvent),
    Cloud(CloudSyncProgress),
    Upload(Box<CloudUploadProgress>),
    // The one-time browser fallback belongs only to a live authorization.
    // It never enters the navigation checkpoint or a terminal result.
    LoginLink(McpAuthorizationLink),
    DeviceCode(String),
}

#[derive(Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SettingsOperationStatus {
    Running,
    Cancelling,
    Cancelled,
    Failed,
    Completed,
}

impl SettingsOperationStatus {
    fn active(self) -> bool {
        matches!(self, Self::Running | Self::Cancelling)
    }
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SettingsOperationSnapshot {
    revision: u32,
    status: SettingsOperationStatus,
    model_ids: Vec<String>,
    testing: Vec<String>,
    models: Vec<SettingsModelOutcome>,
    progress: Option<SettingsOperationProgress>,
    result: Option<SettingsOperationResult>,
    error: Option<AppErrorDto>,
}

#[derive(Clone, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsOperationKey {
    id: String,
    token: String,
}

impl SettingsOperationKey {
    fn valid(&self) -> bool {
        self.id != self.token
            && [&self.id, &self.token].iter().all(|value| {
                uuid::Uuid::parse_str(value)
                    .is_ok_and(|id| id.get_version_num() == 4 && id.to_string() == value.as_str())
            })
    }
}

fn stale() -> AppErrorDto {
    AppErrorDto::new(
        "settings.operation_stale",
        "此操作已结束或归属已更改，请刷新实际状态",
    )
}

fn cancelled() -> AppErrorDto {
    AppErrorDto::new("settings.operation_cancelled", "操作已取消")
}

struct Receipt {
    key: SettingsOperationKey,
    cancellation: CancellationToken,
    latest: watch::Sender<SettingsOperationSnapshot>,
    reader: Mutex<CancellationToken>,
    partial_upload: Mutex<Option<CloudUploadReport>>,
}

impl Receipt {
    fn new(key: SettingsOperationKey, cancellation: CancellationToken) -> Self {
        Self {
            key,
            cancellation,
            reader: Mutex::default(),
            partial_upload: Mutex::default(),
            latest: watch::channel(SettingsOperationSnapshot {
                revision: 1,
                status: SettingsOperationStatus::Running,
                model_ids: Vec::new(),
                testing: Vec::new(),
                models: Vec::new(),
                progress: None,
                result: None,
                error: None,
            })
            .0,
        }
    }

    fn update(&self, apply: impl FnOnce(&mut SettingsOperationSnapshot)) {
        self.latest.send_if_modified(|snapshot| {
            if !snapshot.status.active() {
                return false;
            }
            apply(snapshot);
            snapshot.revision = snapshot.revision.wrapping_add(1);
            true
        });
    }

    fn progress(&self, progress: SettingsOperationProgress) {
        self.update(|value| {
            if value.status == SettingsOperationStatus::Running {
                value.progress = Some(progress);
            }
        });
    }

    // The native upload planner enforces MAX_UPLOAD_ENTRIES. Preserve
    // committed item metadata until a terminal report supersedes it, even
    // when cancellation races the final write or the consumer is absent.
    fn upload(&self, frame: CloudUploadProgress) {
        self.update(|snapshot| {
            let mut partial = self.partial_upload.lock();
            let report = partial.get_or_insert_with(|| CloudUploadReport {
                progress: CloudUploadProgress::default(),
                items: Vec::new(),
            });
            if let Some(item) = frame.item.as_ref()
                && item.index as usize == report.items.len()
            {
                report.items.push(item.clone());
            }
            report.progress = frame.clone();
            snapshot.progress = Some(SettingsOperationProgress::Upload(Box::new(frame)));
        });
    }

    fn cancel(&self) {
        self.update(|value| {
            value.status = SettingsOperationStatus::Cancelling;
            value.progress = None;
            self.cancellation.cancel();
        });
    }

    fn finish(&self, outcome: AppResult<SettingsOperationResult>) -> TaskState {
        // Successful side effects that raced cancellation must be reported as such.
        let mut state = TaskState::Failed;
        self.update(|value| {
            value.progress = None;
            value.testing.clear();
            let partial = self.partial_upload.lock().take();
            match outcome {
                Ok(result) => {
                    value.result = Some(result);
                    value.status = SettingsOperationStatus::Completed;
                    state = TaskState::Completed;
                }
                Err(error) => {
                    if let Some(report) = partial {
                        value.result =
                            Some(SettingsOperationResult::CloudUpload(Some(Box::new(report))));
                    }
                    if self.cancellation.is_cancelled() || error.code.ends_with("cancelled") {
                        value.status = SettingsOperationStatus::Cancelled;
                        state = TaskState::Cancelled;
                    } else {
                        value.status = SettingsOperationStatus::Failed;
                    }
                    value.error = Some(error);
                }
            }
        });
        state
    }
}

#[derive(Clone, Copy, Deserialize, Serialize, Type, Eq, PartialEq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum SettingsOperationKind {
    ModelBatch,
    ModelTest,
    ProviderProbe,
    ProviderLogin,
    McpInstall,
    McpTest,
    McpLogin,
    MarkitdownTest,
    MarkitdownInstall,
    MarkitdownSamples,
    MineruTest,
    MineruSample,
    SearchTest,
    FirecrawlTest,
    TranslationTest,
    VectorTest,
    SyncTest,
    CloudSync,
    CloudUpload,
    CloudBatch,
}

impl SettingsOperationRequest {
    fn kind(&self) -> SettingsOperationKind {
        match self {
            Self::ModelBatch(_) => SettingsOperationKind::ModelBatch,
            Self::ModelTest(_) => SettingsOperationKind::ModelTest,
            Self::ProviderProbe(_) => SettingsOperationKind::ProviderProbe,
            Self::ProviderLogin(_) => SettingsOperationKind::ProviderLogin,
            Self::McpInstall(_) => SettingsOperationKind::McpInstall,
            Self::McpTest(_) => SettingsOperationKind::McpTest,
            Self::McpLogin(_) => SettingsOperationKind::McpLogin,
            Self::MarkitdownTest(_) => SettingsOperationKind::MarkitdownTest,
            Self::MarkitdownInstall(_) => SettingsOperationKind::MarkitdownInstall,
            Self::MarkitdownSamples(_) => SettingsOperationKind::MarkitdownSamples,
            Self::MineruTest(_) => SettingsOperationKind::MineruTest,
            Self::MineruSample(_) => SettingsOperationKind::MineruSample,
            Self::SearchTest(_) => SettingsOperationKind::SearchTest,
            Self::FirecrawlTest(_) => SettingsOperationKind::FirecrawlTest,
            Self::TranslationTest(_) => SettingsOperationKind::TranslationTest,
            Self::VectorTest(_) => SettingsOperationKind::VectorTest,
            Self::SyncTest(_) => SettingsOperationKind::SyncTest,
            Self::CloudSync => SettingsOperationKind::CloudSync,
            Self::CloudUpload(_) => SettingsOperationKind::CloudUpload,
            Self::CloudBatch(_) => SettingsOperationKind::CloudBatch,
        }
    }
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsOperationHandoff {
    entries: Vec<SettingsOperationPosition>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsOperationPosition {
    target: Option<SettingsOperationTarget>,
    kind: SettingsOperationKind,
    key: SettingsOperationKey,
    subject: Option<String>,
    open: bool,
    notified: bool,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(
    rename_all = "camelCase",
    tag = "kind",
    content = "value",
    deny_unknown_fields
)]
pub enum SettingsOperationTarget {
    Translation(crate::modules::translation::domain::TranslationProviderKind),
    Search(crate::modules::web_search::domain::WebSearchProviderKind),
    Vector(crate::modules::vector_databases::domain::VectorDatabaseEngine),
}

impl SettingsOperationHandoff {
    pub(crate) fn valid(&self) -> bool {
        let mut kinds = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        self.entries.iter().all(|entry| {
            kinds.insert(entry.kind)
                && ids.insert(&entry.key.id)
                && entry.key.valid()
                && entry.target.as_ref().is_none_or(|target| {
                    matches!(
                        (target, entry.kind),
                        (
                            SettingsOperationTarget::Translation(_),
                            SettingsOperationKind::TranslationTest
                        ) | (
                            SettingsOperationTarget::Search(_),
                            SettingsOperationKind::SearchTest
                        ) | (
                            SettingsOperationTarget::Vector(_),
                            SettingsOperationKind::VectorTest
                        )
                    )
                })
                && entry.subject.as_ref().is_none_or(|value| {
                    uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string() == *value)
                })
        })
    }
}

#[derive(Default)]
pub struct SettingsOperations {
    entries: Mutex<HashMap<SettingsOperationKind, Arc<Receipt>>>,
    retired: Mutex<HashMap<SettingsOperationKind, String>>,
    tracker: TaskTracker,
}

impl SettingsOperations {
    pub(crate) fn shutdown(&self) {
        // Serialize shutdown with admission (including spawning the worker).
        let entries = self.entries.lock();
        self.tracker.close();
        for receipt in entries.values() {
            receipt.cancel();
        }
    }

    pub(crate) async fn wait_for_idle(&self) {
        self.tracker.wait().await;
        self.entries.lock().clear();
    }

    pub(crate) fn start(
        &self,
        state: &AppState,
        key: SettingsOperationKey,
        request: SettingsOperationRequest,
    ) -> AppResult<()> {
        if !key.valid() {
            return Err(stale());
        }
        if state.blocking_slots.is_closed() {
            return Err(AppErrorDto::new("settings.shutting_down", "应用正在退出"));
        }
        let slot = request.kind();
        let mut entries = self.entries.lock();
        if self.tracker.is_closed() {
            return Err(AppErrorDto::new("settings.shutting_down", "应用正在退出"));
        }
        if self.retired.lock().values().any(|id| id == &key.id) {
            return Err(stale());
        }
        if let Some((prior, receipt)) = entries.iter().find(|(_, entry)| entry.key.id == key.id) {
            return if prior == &slot && receipt.key == key {
                Ok(())
            } else {
                Err(stale())
            };
        }
        if entries.contains_key(&slot) {
            return Err(AppErrorDto::new(
                "settings.operation_busy",
                "上一操作仍在执行或等待确认，请先查看结果",
            ));
        }
        let tasks = state.tasks.clone();
        let task = tasks.register_hosted("settings", "settings.operation");
        let receipt = Arc::new(Receipt::new(key, task.cancellation));
        entries.insert(slot, receipt.clone());
        tasks.set_state(&task.id, TaskState::Running);
        let services = execute::Services::from(state);
        self.tracker.spawn(async move {
            let work = ACTIVE_OPERATION.scope(
                receipt.cancellation.clone(),
                services.execute(request, receipt.clone()),
            );
            let outcome = AssertUnwindSafe(work)
                .catch_unwind()
                .await
                .unwrap_or_else(|_| {
                    Err(AppErrorDto::new(
                        "settings.worker_failed",
                        "操作未正常结束，请核对实际状态",
                    ))
                });
            tasks.set_state(&task.id, receipt.finish(outcome));
            tasks.remove(&task.id);
        });
        Ok(())
    }

    fn lookup(&self, key: &SettingsOperationKey) -> AppResult<Arc<Receipt>> {
        self.entries
            .lock()
            .values()
            .find(|entry| &entry.key == key)
            .cloned()
            .ok_or_else(stale)
    }

    pub(crate) async fn read(
        &self,
        key: SettingsOperationKey,
        after: Option<u32>,
    ) -> AppResult<SettingsOperationSnapshot> {
        let receipt = self.lookup(&key)?;
        // There is at most one main WebView. Hand a single in-flight
        // notification over to the next reader even across reconstruction.
        let reader = CancellationToken::new();
        std::mem::replace(&mut *receipt.reader.lock(), reader.clone()).cancel();
        let mut latest = receipt.latest.subscribe();
        let waiting = {
            let value = latest.borrow_and_update();
            value.status.active() && after == Some(value.revision)
        };
        if waiting {
            tokio::select! {
                biased;
                _ = reader.cancelled() => return Err(AppErrorDto::new(
                    "settings.operation_detached", "此操作已由新窗口接管",
                )),
                outcome = latest.changed() => outcome.map_err(|_| stale())?,
            }
        }
        let current = self.lookup(&key)?;
        if !Arc::ptr_eq(&current, &receipt) {
            return Err(stale());
        }
        let value = latest.borrow();
        let mut response = value.clone();
        // A slow or newly attached reader may have missed multiple frames.
        // Send that reader a bounded snapshot of all committed items once.
        // A sequential reader only receives the next small progress frame.
        if value.status.active()
            && matches!(value.progress, Some(SettingsOperationProgress::Upload(_)))
            && after != value.revision.checked_sub(1)
            && let Some(report) = receipt.partial_upload.lock().as_ref()
        {
            response.result = Some(SettingsOperationResult::CloudUpload(Some(Box::new(
                report.clone(),
            ))));
        }
        Ok(response)
    }

    pub(crate) fn cancel(&self, key: SettingsOperationKey) -> AppResult<()> {
        self.lookup(&key)?.cancel();
        Ok(())
    }

    pub(crate) fn release(&self, key: SettingsOperationKey, revision: u32) -> bool {
        let mut entries = self.entries.lock();
        let before = entries.len();
        entries.retain(|slot, entry| {
            if entry.key != key {
                return true;
            }
            let value = entry.latest.borrow();
            if value.status.active() || value.revision != revision {
                return true;
            }
            self.retired.lock().insert(*slot, key.id.clone());
            false
        });
        entries.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SettingsOperationKey {
        SettingsOperationKey {
            id: uuid::Uuid::new_v4().to_string(),
            token: uuid::Uuid::new_v4().to_string(),
        }
    }

    fn fixture() -> (SettingsOperations, Arc<Receipt>) {
        let operations = SettingsOperations::default();
        let entry = Arc::new(Receipt::new(key(), CancellationToken::new()));
        operations
            .entries
            .lock()
            .insert(SettingsOperationKind::ProviderLogin, entry.clone());
        (operations, entry)
    }

    #[tokio::test]
    async fn receipt_does_not_cancel_on_disconnect_or_expose_code_after_completion() {
        let (operations, entry) = fixture();
        let id = entry.key.clone();
        let initial = operations.read(id.clone(), None).await.unwrap();
        assert!(initial.status == SettingsOperationStatus::Running);
        let wait = operations.read(id.clone(), Some(initial.revision));
        tokio::pin!(wait);
        assert!(futures::poll!(wait.as_mut()).is_pending());
        entry.progress(SettingsOperationProgress::DeviceCode("dummy".into()));
        let code = wait.await.unwrap();
        assert!(matches!(
            code.progress,
            Some(SettingsOperationProgress::DeviceCode(_))
        ));
        let stale = operations.read(id.clone(), Some(code.revision));
        tokio::pin!(stale);
        assert!(futures::poll!(stale.as_mut()).is_pending());
        let current = operations.read(id.clone(), None).await.unwrap();
        assert_eq!(current.revision, code.revision);
        assert!(stale.await.is_err());
        assert!(!entry.cancellation.is_cancelled());
        assert!(!operations.release(id.clone(), code.revision));
        entry.finish(Ok(SettingsOperationResult::ProviderLogin("p".into())));
        entry.progress(SettingsOperationProgress::DeviceCode("late".into()));
        entry.finish(Err(cancelled()));
        let result = operations
            .read(id.clone(), Some(code.revision))
            .await
            .unwrap();
        assert!(result.status == SettingsOperationStatus::Completed);
        assert!(
            matches!(result.result, Some(SettingsOperationResult::ProviderLogin(ref id)) if id == "p")
        );
        let json = serde_json::to_string(&result).unwrap();
        assert!(!json.contains("dummy") && !json.contains("late"));
        assert!(!operations.release(id.clone(), code.revision));
        assert!(operations.release(id.clone(), result.revision));
        assert!(!operations.release(id.clone(), result.revision));
        assert!(operations.read(id, None).await.is_err());
    }

    #[tokio::test]
    async fn stale_token_cannot_control_another_receipt_and_success_wins_the_cancel_race() {
        let (operations, entry) = fixture();
        let mut forged = entry.key.clone();
        forged.token = key().token;
        assert!(operations.cancel(forged.clone()).is_err());
        assert!(operations.read(forged.clone(), None).await.is_err());
        assert!(!entry.cancellation.is_cancelled());
        operations.cancel(entry.key.clone()).unwrap();
        assert!(entry.cancellation.is_cancelled());
        let cancelling = operations.read(entry.key.clone(), None).await.unwrap();
        assert!(cancelling.status == SettingsOperationStatus::Cancelling);
        assert!(!operations.release(entry.key.clone(), cancelling.revision));
        assert_eq!(
            entry.finish(Ok(SettingsOperationResult::ProviderLogin("p".into()))),
            TaskState::Completed
        );
        let saved = operations.read(entry.key.clone(), None).await.unwrap();
        assert!(!operations.release(forged, saved.revision));
        assert!(operations.release(entry.key.clone(), saved.revision));
    }

    #[tokio::test]
    async fn interrupted_upload_retains_completed_items_without_replaying_a_picker() {
        use crate::modules::cloud_documents::domain::CloudUploadItem;
        let (operations, entry) = fixture();
        let item = CloudUploadItem {
            index: 0,
            name: "fixture".to_owned(),
            bytes: 0,
            document: None,
            error: Some(cancelled()),
        };
        entry.upload(CloudUploadProgress {
            total: 2,
            completed: 1,
            failed: 1,
            item: Some(item),
            ..Default::default()
        });
        let resumed = operations.read(entry.key.clone(), None).await.unwrap();
        assert!(resumed.status == SettingsOperationStatus::Running);
        assert!(
            matches!(resumed.result, Some(SettingsOperationResult::CloudUpload(Some(report))) if report.items.len() == 1)
        );
        let incremental = operations
            .read(entry.key.clone(), Some(resumed.revision - 1))
            .await
            .unwrap();
        assert!(incremental.result.is_none());
        entry.cancel();
        entry.finish(Err(cancelled()));
        let value = operations.read(entry.key.clone(), None).await.unwrap();
        assert!(value.status == SettingsOperationStatus::Cancelled);
        let Some(SettingsOperationResult::CloudUpload(Some(report))) = value.result else {
            panic!("missing partial upload")
        };
        assert_eq!(report.items.len(), 1);
        assert_eq!(report.progress.completed, 1);
        assert!(entry.partial_upload.lock().is_none());
        assert!(operations.release(entry.key.clone(), value.revision));
    }

    #[tokio::test]
    async fn shutdown_drains_scoped_children_before_releasing_owned_receipts() {
        let (operations, entry) = fixture();
        let worker = entry.clone();
        operations.tracker.spawn(
            ACTIVE_OPERATION.scope(entry.cancellation.clone(), async move {
                let child = active_cancellation().unwrap();
                child.cancelled().await;
                worker.finish(Err(cancelled()));
            }),
        );
        assert!(active_cancellation().is_none());
        operations.shutdown();
        operations.wait_for_idle().await;
        assert!(entry.latest.borrow().status == SettingsOperationStatus::Cancelled);
        assert!(operations.read(entry.key.clone(), None).await.is_err());
    }

    #[test]
    fn malformed_and_duplicate_handoff_entries_fail_closed() {
        let operation = SettingsOperationPosition {
            target: None,
            kind: SettingsOperationKind::McpLogin,
            key: key(),
            subject: None,
            open: false,
            notified: false,
        };
        let mut handoff = SettingsOperationHandoff {
            entries: vec![operation.clone()],
        };
        assert!(handoff.valid());
        handoff.entries[0].subject = Some("raw input".into());
        assert!(!handoff.valid());
        handoff.entries[0].subject = Some(key().id);
        assert!(handoff.valid());
        handoff.entries.push(operation);
        assert!(!handoff.valid());
        handoff.entries.pop();
        handoff.entries[0].key.token = handoff.entries[0].key.id.clone();
        assert!(!handoff.valid());
    }
}
