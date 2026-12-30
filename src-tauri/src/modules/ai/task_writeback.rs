//! Net changes between the task's project baseline and its successful command.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Entry {
    Directory,
    File(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Change {
    pub path: String,
    pub before: Option<Entry>,
    pub after: Option<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied_from: Option<String>,
    #[serde(skip)]
    pub bytes: Vec<u8>,
}
impl Change {
    #[cfg(all(test, windows))]
    fn directory(path: &str) -> Self {
        Self {
            path: path.into(),
            before: None,
            after: Some(Entry::Directory),
            moved_from: None,
            copied_from: None,
            bytes: Vec::new(),
        }
    }
    pub fn audit(&self) -> serde_json::Value {
        let action = match (&self.before, &self.after) {
            (_, Some(_)) if self.moved_from.is_some() => "move",
            (_, Some(_)) if self.copied_from.is_some() => "copy",
            (None, Some(Entry::Directory)) => "mkdir",
            (Some(Entry::Directory), None) => "rmdir",
            (_, None) => "delete",
            (None, Some(_)) => "create",
            (Some(Entry::File(_)), Some(Entry::File(_))) => "modify",
            _ => "replace",
        };
        let mut value = serde_json::json!({"operation":action, "path":self.path});
        if let Some(from) = self.moved_from.as_ref().or(self.copied_from.as_ref()) {
            value["from"] = serde_json::json!(from);
        }
        value
    }
}
pub(crate) type Tree = BTreeMap<String, Entry>;

pub(crate) fn differences(
    before: &Tree,
    after: &Tree,
    moves: &BTreeMap<String, String>,
) -> Vec<Change> {
    let keys: BTreeSet<_> = before.keys().chain(after.keys()).collect();
    let mut changes = Vec::new();
    for path in keys {
        let old = before.get(path);
        let new = after.get(path);
        if old == new {
            continue;
        }
        // Correlate supervisor-observed file identities, never matching by content alone.
        let moved_from = moves
            .get(path)
            .filter(|source| {
                matches!(new, Some(Entry::File(_)))
                    && old.is_none()
                    && before.get(*source) == new
                    && !after.contains_key(*source)
                    && source.split('/').nth(1) == path.split('/').nth(1)
            })
            .cloned();
        changes.push(Change {
            path: path.clone(),
            before: old.cloned(),
            after: new.cloned(),
            moved_from,
            copied_from: None,
            bytes: Vec::new(),
        });
    }
    changes
}
#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct WritebackBudget {
    cancellation: tokio_util::sync::CancellationToken,
    deadline: std::time::Instant,
}

#[cfg(windows)]
impl WritebackBudget {
    pub fn new(cancellation: tokio_util::sync::CancellationToken) -> Self {
        Self {
            cancellation,
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(12),
        }
    }

    pub async fn publication<T>(
        &self,
        gate: std::sync::Arc<tokio::sync::Mutex<T>>,
    ) -> crate::error::AppResult<tokio::sync::OwnedMutexGuard<T>> {
        tokio::select! {
            biased;
            _ = self.cancellation.cancelled() => Err(crate::error::AppErrorDto::new("ai.cancelled", "任务已取消")),
            result = tokio::time::timeout_at(self.deadline.into(), gate.lock_owned()) => {
                result.map_err(|_| crate::error::AppErrorDto::new("ai.task_file_timeout", "等待项目写回超时"))
            }
        }
    }

    pub fn check(&self) -> crate::error::AppResult<()> {
        use crate::error::AppErrorDto;
        if self.cancellation.is_cancelled() {
            return Err(AppErrorDto::new("ai.cancelled", "任务已取消"));
        }
        if std::time::Instant::now() >= self.deadline {
            return Err(AppErrorDto::new("ai.task_file_timeout", "本批文件验证超时"));
        }
        Ok(())
    }

    pub fn digest(&self, file: &mut std::fs::File) -> crate::error::AppResult<String> {
        use sha2::{Digest, Sha256};
        use std::io::Read;
        let mut hash = Sha256::new();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            self.check()?;
            let n = file.read(&mut buffer).map_err(|_| {
                crate::error::AppErrorDto::new("ai.task_writeback_conflict", "读取文件摘要失败")
            })?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
        Ok(format!("{:x}", hash.finalize()))
    }
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::infrastructure::platform::windows::ai_project_files::commit_candidates;
    use sha2::{Digest, Sha256};
    use tokio_util::sync::CancellationToken;
    fn change(path: &str, old: Option<&str>, new: &str) -> Change {
        Change {
            path: format!("/project/{path}"),
            before: old.map(|s| Entry::File(format!("{:x}", Sha256::digest(s.as_bytes())))),
            after: Some(Entry::File(format!("{:x}", Sha256::digest(new.as_bytes())))),
            bytes: new.as_bytes().to_vec(),
            moved_from: None,
            copied_from: None,
        }
    }
    #[test]
    fn ntfs_verifies_existing_and_new_targets_and_rolls_back_as_a_set() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let token = CancellationToken::new();
        std::fs::write(path.join("a.py"), "before").unwrap();
        std::fs::write(path.join("other"), "untouched").unwrap();
        let changes = [
            change("a.py", Some("before"), "after"),
            change("b.py", None, "new"),
        ];
        // A late occupant at the second target rolls back the first staged write.
        std::fs::write(path.join("b.py"), "external").unwrap();
        let conflict = commit_candidates(&changes, path, &token).unwrap_err();
        assert_eq!(conflict.code, "ai.task_writeback_conflict");
        assert!(
            conflict.message.contains("/project/b.py"),
            "{}",
            conflict.message
        );
        assert_eq!(std::fs::read(path.join("a.py")).unwrap(), b"before");
        assert_eq!(std::fs::read(path.join("b.py")).unwrap(), b"external");
        let changes = [
            change("a.py", Some("before"), "after"),
            Change::directory("/project/nested"),
            Change::directory("/project/nested/deep"),
            change("nested/deep/new.py", None, "new"),
        ];
        let stop = CancellationToken::new();
        stop.cancel();
        assert!(commit_candidates(&changes, path, &stop).is_err());
        assert!(!path.join("nested/deep/new.py").exists());
        commit_candidates(&changes, path, &token).unwrap();
        assert_eq!(std::fs::read(path.join("a.py")).unwrap(), b"after");
        assert_eq!(
            std::fs::read(path.join("nested/deep/new.py")).unwrap(),
            b"new"
        );
        assert_eq!(std::fs::read(path.join("other")).unwrap(), b"untouched");
        assert!(commit_candidates(&changes, path, &token).is_err());
    }
}
