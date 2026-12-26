use super::cloud_document_files::{atomic_json, ensure_safe_path};
use crate::{
    error::{AppErrorDto, AppResult},
    tasks::{TaskCompletionTarget, TaskNotificationSettings},
};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    version: u32,
    settings: TaskNotificationSettings,
}

pub(crate) struct NotificationSettingsFile {
    path: PathBuf,
    current: RwLock<AppResult<TaskNotificationSettings>>,
    writer: Mutex<()>,
}

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "notifications.unreadable",
        "无法读取通知设置，已暂停发送任务通知",
    )
}

fn load(path: &Path) -> AppResult<TaskNotificationSettings> {
    ensure_safe_path(path).map_err(|_| invalid())?;
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Ok(meta) if meta.is_file() => {}
        _ => return Err(invalid()),
    }
    let stored: Stored = serde_json::from_reader(std::io::BufReader::new(
        File::open(path).map_err(|_| invalid())?,
    ))
    .map_err(|_| invalid())?;
    if stored.version != 1 {
        return Err(invalid());
    }
    Ok(stored.settings)
}

impl NotificationSettingsFile {
    pub(crate) fn open(root: &Path) -> Arc<Self> {
        let path = root.join("task-notifications.json");
        Arc::new(Self {
            current: RwLock::new(load(&path)),
            path,
            writer: Mutex::new(()),
        })
    }

    pub(crate) fn get(&self) -> AppResult<TaskNotificationSettings> {
        self.current.read().clone()
    }

    pub(crate) fn enabled(&self, target: &TaskCompletionTarget) -> bool {
        self.current
            .read()
            .as_ref()
            .is_ok_and(|settings| settings.enabled(target))
    }

    pub(crate) fn save(
        &self,
        settings: TaskNotificationSettings,
    ) -> AppResult<TaskNotificationSettings> {
        // Readers keep the last committed policy while the atomic replacement is in progress.
        let _writer = self.writer.lock();
        atomic_json(
            &self.path,
            &Stored {
                version: 1,
                settings,
            },
        )
        .map_err(|_| AppErrorDto::new("notifications.save_failed", "无法保存通知设置"))?;
        *self.current.write() = Ok(settings);
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::{TaskRegistry, TaskState};

    #[test]
    fn completion_respects_each_saved_switch_even_for_running_tasks() {
        let dir = tempfile::tempdir().unwrap();
        let file = NotificationSettingsFile::open(dir.path());
        let registry = TaskRegistry::default();
        let delivered = Arc::new(Mutex::new(Vec::new()));
        let seen = delivered.clone();
        let policy = file.clone();
        registry.set_completion_sink(move |item| {
            if policy.enabled(&item.target) {
                seen.lock().push(item.target);
            }
        });
        let targets = [
            TaskCompletionTarget::Agent {
                conversation_id: "chat".into(),
            },
            TaskCompletionTarget::CloudDocuments,
            TaskCompletionTarget::KnowledgeDocument {
                knowledge_base_id: "kb".into(),
                document_id: "doc".into(),
            },
        ];
        assert!(targets.iter().all(|target| file.enabled(target)));
        for bits in 0..8 {
            let tasks = targets
                .iter()
                .map(|target| {
                    let task = registry.register("main", "fixture");
                    registry.set_completion_target(&task.id, target.clone());
                    task
                })
                .collect::<Vec<_>>();
            let settings = TaskNotificationSettings {
                agent: bits & 1 != 0,
                cloud_documents: bits & 2 != 0,
                knowledge_document: bits & 4 != 0,
            };
            file.save(settings).unwrap();
            assert_eq!(
                NotificationSettingsFile::open(dir.path()).get().unwrap(),
                settings
            );
            for task in tasks {
                registry.set_state(&task.id, TaskState::Completed);
                registry.set_state(&task.id, TaskState::Completed);
            }
            let expected = targets
                .iter()
                .enumerate()
                .filter(|(i, _)| bits & (1 << i) != 0)
                .map(|(_, v)| v.clone())
                .collect::<Vec<_>>();
            assert_eq!(std::mem::take(&mut *delivered.lock()), expected);
        }
    }

    #[test]
    fn invalid_settings_stay_quiet_until_explicit_recovery() {
        let dir = tempfile::tempdir().unwrap();
        for invalid in [
            r#"{"version":2,"settings":{"agent":true,"cloudDocuments":true,"knowledgeDocument":true}}"#,
            r#"{"version":1,"settings":{"agent":true,"cloudDocuments":true,"knowledgeDocument":true,"unknown":true}}"#,
            r#"{"version":1,"settings":{"agent":"false"}}"#,
        ] {
            std::fs::write(dir.path().join("task-notifications.json"), invalid).unwrap();
            let file = NotificationSettingsFile::open(dir.path());
            assert!(file.get().is_err());
            assert!(!file.enabled(&TaskCompletionTarget::CloudDocuments));
            file.save(Default::default()).unwrap();
            assert!(file.enabled(&TaskCompletionTarget::CloudDocuments));
        }
    }

    #[test]
    fn failed_save_keeps_committed_policy() {
        let dir = tempfile::tempdir().unwrap();
        let file = NotificationSettingsFile::open(dir.path());
        std::fs::create_dir(&file.path).unwrap();
        assert!(
            file.save(TaskNotificationSettings {
                agent: false,
                ..Default::default()
            })
            .is_err()
        );
        assert_eq!(file.get().unwrap(), TaskNotificationSettings::default());
    }
}
