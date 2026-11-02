use super::protection::{DataProtector, UserDataProtector};
use crate::{
    error::{AppErrorDto, AppResult},
    modules::api_capture::history::*,
};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::Semaphore;
use tokio_util::task::TaskTracker;

// One owner, no background polling or in-memory archive cache. File operations
// are serialized with fail-fast admission and share the four global I/O slots.
const MAX_SESSIONS: usize = 30;
const MAX_PLAIN: usize = 24 * 1024 * 1024;
const MAX_FILE: usize = 32 * 1024 * 1024;
const MAX_OPERATIONS: u32 = 8;
#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Archive {
    version: u8,
    settings: CaptureHistorySettings,
    sessions: Vec<CaptureHistorySession>,
}
fn error() -> AppErrorDto {
    AppErrorDto::new("capture.history_storage", "无法读取或保存调试历史，请重试")
}
fn validate_days(days: u16) -> AppResult<()> {
    if !(1..=3650).contains(&days) {
        return Err(AppErrorDto::new(
            "capture.invalid_retention",
            "缓存时间须为 1–3650 天",
        ));
    }
    Ok(())
}
#[derive(Clone)]
pub struct CaptureHistoryRepository {
    path: PathBuf,
    protector: Arc<dyn DataProtector>,
    gate: Arc<Semaphore>,
    serial: Arc<tokio::sync::Mutex<()>>,
    closed: Arc<AtomicBool>,
    blocking: Arc<Semaphore>,
    jobs: TaskTracker,
}
impl CaptureHistoryRepository {
    pub fn new(path: &Path, blocking: Arc<Semaphore>) -> Self {
        Self {
            path: path.join("capture-history.dpapi"),
            protector: Arc::new(UserDataProtector),
            gate: Arc::new(Semaphore::new(MAX_OPERATIONS as usize)),
            serial: Arc::default(),
            closed: Arc::default(),
            blocking,
            jobs: TaskTracker::new(),
        }
    }
    #[cfg(test)]
    pub(crate) fn for_test(path: &Path, blocking: Arc<Semaphore>) -> Self {
        Self {
            protector: Arc::new(super::protection::TestDataProtector),
            ..Self::new(path, blocking)
        }
    }
    fn read(&self) -> AppResult<Archive> {
        let file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Archive {
                    version: 1,
                    ..Default::default()
                });
            }
            Err(_) => return Err(error()),
        };
        let metadata = file.metadata().map_err(|_| error())?;
        if !metadata.is_file() || metadata.len() > MAX_FILE as u64 {
            return Err(error());
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| error())?;
        if bytes.len() > MAX_FILE {
            return Err(error());
        }
        let plain = zeroize::Zeroizing::new(self.protector.unprotect(&bytes)?);
        if plain.len() > MAX_PLAIN {
            return Err(error());
        }
        let archive: Archive = serde_json::from_slice(&plain).map_err(|_| error())?;
        validate_days(archive.settings.retention_days)?;
        if archive.version != 1
            || archive.sessions.len() > MAX_SESSIONS
            || archive.sessions.iter().any(|s| {
                s.records.len() > 300
                    || s.entry.count as usize != s.records.len()
                    || uuid::Uuid::parse_str(&s.entry.id).is_err()
                    || s.entry.name.len() > 512
                    || chrono::DateTime::parse_from_rfc3339(&s.entry.started_at).is_err()
            })
        {
            return Err(error());
        }
        Ok(archive)
    }
    fn write(&self, archive: &Archive) -> AppResult<()> {
        let plain = zeroize::Zeroizing::new(crate::modules::api_collections::body::encode_bounded(
            archive, MAX_PLAIN,
        )?);
        let protected = self.protector.protect(&plain)?;
        if protected.len() > MAX_FILE {
            return Err(error());
        }
        let parent = self.path.parent().ok_or_else(error)?;
        std::fs::create_dir_all(parent).map_err(|_| error())?;
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|_| error())?;
        temp.write_all(&protected).map_err(|_| error())?;
        temp.as_file().sync_all().map_err(|_| error())?;
        temp.persist(&self.path).map_err(|_| error())?;
        Ok(())
    }
    async fn access<T: Send + 'static>(
        &self,
        action: impl FnOnce(&mut Archive) -> AppResult<(T, bool)> + Send + 'static,
    ) -> AppResult<T> {
        self.access_inner(false, action).await
    }
    async fn access_inner<T: Send + 'static>(
        &self,
        finalizing: bool,
        action: impl FnOnce(&mut Archive) -> AppResult<(T, bool)> + Send + 'static,
    ) -> AppResult<T> {
        if !finalizing && self.closed.load(Ordering::Acquire) {
            return Err(AppErrorDto::new("capture.closing", "调试历史正在关闭"));
        }
        // Eight admitted UI reads/writes plus one lifecycle finalizer may wait
        // for the same file lock. Excess WebView requests never form a queue.
        let gate = if finalizing {
            None
        } else {
            Some(self.gate.clone().try_acquire_owned().map_err(|_| {
                AppErrorDto::new("capture.history_busy", "调试历史正在保存，请稍后重试").retryable()
            })?)
        };
        if !finalizing && self.closed.load(Ordering::Acquire) {
            return Err(AppErrorDto::new("capture.closing", "调试历史正在关闭"));
        }
        let serial = self.serial.clone().lock_owned().await;
        let permit = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| error())?;
        let repo = self.clone();
        self.jobs
            .spawn_blocking(move || {
                let (_gate, _permit, _serial) = (gate, permit, serial);
                let mut archive = repo.read()?;
                let before = archive.sessions.len();
                let cutoff = chrono::Utc::now()
                    - chrono::Duration::days(i64::from(archive.settings.retention_days));
                archive.sessions.retain(|s| {
                    chrono::DateTime::parse_from_rfc3339(&s.entry.started_at)
                        .is_ok_and(|date| date >= cutoff)
                });
                // Expiration also commits when a requested detail has just
                // expired and the action returns history_not_found.
                if before != archive.sessions.len() {
                    repo.write(&archive)?;
                }
                let (result, changed) = action(&mut archive)?;
                if changed {
                    repo.write(&archive)?;
                }
                Ok(result)
            })
            .await
            .map_err(|_| error())?
    }
    pub async fn list(&self) -> AppResult<Vec<CaptureHistoryEntry>> {
        self.access(|a| {
            Ok((
                a.sessions.iter().rev().map(|s| s.entry.clone()).collect(),
                false,
            ))
        })
        .await
    }
    pub async fn settings(&self) -> AppResult<CaptureHistorySettings> {
        self.access(|a| Ok((a.settings.clone(), false))).await
    }
    pub async fn save_settings(
        &self,
        settings: CaptureHistorySettings,
    ) -> AppResult<CaptureHistorySettings> {
        validate_days(settings.retention_days)?;
        self.access(move |a| {
            let cutoff =
                chrono::Utc::now() - chrono::Duration::days(i64::from(settings.retention_days));
            a.sessions.retain(|s| {
                chrono::DateTime::parse_from_rfc3339(&s.entry.started_at).is_ok_and(|d| d >= cutoff)
            });
            a.settings = settings.clone();
            Ok((settings, true))
        })
        .await
    }
    pub async fn detail(&self, id: String) -> AppResult<CaptureHistorySession> {
        validate_id(&id)?;
        self.access(move |a| {
            a.sessions
                .iter()
                .find(|s| s.entry.id == id)
                .cloned()
                .map(|s| (s, false))
                .ok_or_else(|| {
                    AppErrorDto::new("capture.history_not_found", "调试历史已删除或过期")
                })
        })
        .await
    }
    pub async fn mutate(&self, mutation: CaptureHistoryMutation) -> AppResult<()> {
        match &mutation {
            CaptureHistoryMutation::Rename { id, name } => {
                validate_id(id)?;
                if name.trim().is_empty() || name.len() > 512 || name.chars().any(char::is_control)
                {
                    return Err(AppErrorDto::new("capture.invalid_name", "历史名称无效"));
                }
            }
            CaptureHistoryMutation::Delete { ids } => {
                if ids.is_empty() || ids.len() > MAX_SESSIONS {
                    return Err(AppErrorDto::new(
                        "capture.invalid_selection",
                        "请选择 1–30 条历史",
                    ));
                }
                for id in ids {
                    validate_id(id)?;
                }
            }
        }
        self.access(move |a| {
            match mutation {
                CaptureHistoryMutation::Rename { id, name } => {
                    let session = a
                        .sessions
                        .iter_mut()
                        .find(|s| s.entry.id == id)
                        .ok_or_else(|| {
                            AppErrorDto::new("capture.history_not_found", "调试历史已删除或过期")
                        })?;
                    session.entry.name = name.trim().into();
                }
                CaptureHistoryMutation::Delete { ids } => {
                    a.sessions.retain(|s| !ids.contains(&s.entry.id))
                }
            }
            Ok(((), true))
        })
        .await
    }
    #[cfg(test)]
    pub async fn append(&self, session: CaptureHistorySession) -> AppResult<()> {
        self.append_with(move || session).await
    }
    pub(crate) async fn append_with(
        &self,
        snapshot: impl FnOnce() -> CaptureHistorySession + Send + 'static,
    ) -> AppResult<()> {
        if !self.protector.is_available() {
            return Ok(());
        }
        self.access_inner(true, move |a| {
            // Snapshot cloning/redaction and bounded JSON encoding all run on
            // the same admitted blocking job, never a Tokio async worker.
            let session = snapshot();
            if session.records.is_empty() {
                return Ok(((), false));
            }
            // Upsert makes lifecycle retries idempotent without another archive.
            a.sessions.retain(|s| s.entry.id != session.entry.id);
            a.sessions.push(session);
            // Measure each session once. Re-encoding the complete archive on
            // each eviction would multiply work by the number of old sessions.
            let mut sizes = std::collections::VecDeque::with_capacity(a.sessions.len());
            for session in &a.sessions {
                sizes.push_back(
                    crate::modules::api_collections::body::encode_bounded(
                        session,
                        MAX_PLAIN - 1024,
                    )
                    .map_err(|_| {
                        AppErrorDto::new(
                            "capture.history_limit",
                            "本次捕获预览超过历史存储容量，已有历史保留",
                        )
                    })?
                    .len()
                        + 1,
                );
            }
            // Reserve more than the fixed archive/schema/settings envelope.
            let mut total = 1024 + sizes.iter().sum::<usize>();
            while a.sessions.len() > MAX_SESSIONS || total > MAX_PLAIN {
                total = total.saturating_sub(sizes.pop_front().ok_or_else(error)?);
                a.sessions.remove(0);
            }
            Ok(((), true))
        })
        .await
    }
    pub fn shutdown(&self) {
        self.closed.store(true, Ordering::Release);
    }
    pub async fn wait(&self) {
        self.shutdown();
        let _drain = self.gate.acquire_many(MAX_OPERATIONS).await;
        self.jobs.close();
        self.jobs.wait().await;
    }
}
fn validate_id(id: &str) -> AppResult<()> {
    uuid::Uuid::parse_str(id)
        .map(|_| ())
        .map_err(|_| AppErrorDto::new("capture.invalid_history_id", "历史记录标识无效"))
}
#[cfg(test)]
mod tests;
