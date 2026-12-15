use super::{
    cloud_document_files::{atomic_json, ensure_safe_path},
    protection::DataProtector,
};
use crate::error::{AppErrorDto, AppResult, ResultExt};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};
use zeroize::Zeroizing;

const MAX_BYTES: u64 = 4 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u8,
    protected: String,
}

pub(crate) struct ScheduleFile {
    path: PathBuf,
    protector: Arc<dyn DataProtector>,
    // A single dispatcher owns this user's file, including during app startup.
    _lease: File,
}
fn invalid() -> AppErrorDto {
    AppErrorDto::new("ai.schedule_storage", "定时任务文件无法读取，已保留原文件")
}
impl ScheduleFile {
    pub fn open(root: &Path, protector: Arc<dyn DataProtector>) -> AppResult<Self> {
        let lock = root.join("ai-schedules.lock");
        ensure_safe_path(&lock)?;
        let lease = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock)
            .map_err(|_| invalid())?;
        lease
            .try_lock()
            .app_error("ai.schedule_busy", "另一个应用实例正在管理定时任务")?;
        Ok(Self {
            path: root.join("ai-schedules.json"),
            protector,
            _lease: lease,
        })
    }
    pub fn load<T: DeserializeOwned + Default>(&self) -> AppResult<T> {
        ensure_safe_path(&self.path)?;
        let file = match File::open(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
            f => f.map_err(|_| invalid())?,
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| invalid())?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(invalid());
        }
        let envelope: Envelope = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        if envelope.version != 1 {
            return Err(invalid());
        }
        let clear = Zeroizing::new(
            self.protector
                .unprotect(&STANDARD.decode(envelope.protected).map_err(|_| invalid())?)?,
        );
        serde_json::from_slice(&clear).map_err(|_| invalid())
    }
    pub fn save(&self, data: &impl Serialize) -> AppResult<()> {
        let clear = Zeroizing::new(serde_json::to_vec(data).map_err(|_| invalid())?);
        let protected = STANDARD.encode(self.protector.protect(&clear)?);
        if protected.len() + 128 > MAX_BYTES as usize {
            return Err(AppErrorDto::new("ai.schedule_limit", "定时任务存储已满"));
        }
        atomic_json(
            &self.path,
            &Envelope {
                version: 1,
                protected,
            },
        )
        .app_error("ai.schedule_write", "无法保存定时任务")
    }
}
