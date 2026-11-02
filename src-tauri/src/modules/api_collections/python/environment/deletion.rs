//! Preserve the environment until the database mutation has committed.
use super::*;
use tokio::sync::OwnedSemaphorePermit;

struct Retired {
    original: PathBuf,
    retired: PathBuf,
    removed: PathBuf,
    _lease: std::fs::File,
    _permit: OwnedSemaphorePermit,
}
impl Retired {
    fn finish(self, committed: bool) -> AppResult<()> {
        if committed {
            // Recovery must unlink a committed deletion, never restore a partly
            // removed environment. The marker is an atomic directory rename.
            std::fs::rename(&self.retired, &self.removed)
                .map_err(|_| error("python_recovery_pending", "环境清理标记待恢复"))?;
            remove_owned_tree(&self.removed)
        } else {
            if entry_exists(&self.original)? {
                return Err(error(
                    "python_recovery_pending",
                    "原环境位置已被占用，暂存环境已保留",
                ));
            }
            std::fs::rename(&self.retired, &self.original)
                .map_err(|_| error("python_recovery_pending", "环境待恢复，请重试原操作"))
        }
    }
}

pub(crate) struct DeletionGuard {
    retired: Option<Retired>,
    jobs: TaskTracker,
}
impl DeletionGuard {
    pub(crate) async fn finish(mut self, committed: bool) -> AppResult<()> {
        let Some(retired) = self.retired.take() else {
            return Ok(());
        };
        self.jobs
            .spawn_blocking(move || retired.finish(committed))
            .await
            .map_err(|_| error("python_worker_failed", "Python 环境清理线程异常结束"))?
    }
}
impl Drop for DeletionGuard {
    fn drop(&mut self) {
        if let Some(retired) = self.retired.take() {
            // The HTTP service owns the whole mutation even if its IPC caller
            // disappears. This is also a tracked rollback for unwinding paths.
            self.jobs.spawn_blocking(move || retired.finish(false));
        }
    }
}

impl PythonEnvironmentService {
    pub(crate) async fn stage_deleted(&self, collection: &str) -> AppResult<DeletionGuard> {
        validate_id(collection)?;
        let permit = self
            .inner
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy", "后台操作繁忙，请稍后重试").retryable())?;
        let root = self.inner.root.clone();
        let collection = collection.to_owned();
        let retired = self
            .inner
            .jobs
            .spawn_blocking(move || {
                if !entry_exists(&root)? {
                    return Ok(None);
                }
                let lease = runtime_lease(&root)?;
                let original = root.join(environment_name(&collection));
                if !entry_exists(&original)? {
                    return Ok(None);
                }
                check_directory(&original)?;
                let operation = uuid::Uuid::new_v4();
                let retired = root.join(format!(".retired-{collection}-{operation}"));
                let removed = root.join(format!(".removed-{collection}-{operation}"));
                std::fs::rename(&original, &retired).map_err(|_| {
                    error(
                        "python_directory_unwritable",
                        "无法暂存集合环境，请关闭占用后重试",
                    )
                })?;
                Ok(Some(Retired {
                    original,
                    retired,
                    removed,
                    _lease: lease,
                    _permit: permit,
                }))
            })
            .await
            .map_err(|_| error("python_worker_failed", "Python 环境暂存线程异常结束"))??;
        Ok(DeletionGuard {
            retired,
            jobs: self.inner.jobs.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn abandoned_guards_restore_and_committed_markers_never_restore_partial_environments() {
        let dir = tempfile::tempdir().unwrap();
        let blocking = Arc::new(Semaphore::new(4));
        let service =
            PythonEnvironmentService::new(dir.path(), TaskRegistry::default(), blocking.clone());
        let collection = uuid::Uuid::new_v4().to_string();
        let original = service.inner.root.join(environment_name(&collection));
        std::fs::create_dir_all(&original).unwrap();
        std::fs::write(original.join("original.marker"), b"original").unwrap();
        let guard = service.stage_deleted(&collection).await.unwrap();
        assert!(!original.exists());
        drop(guard);
        service.inner.jobs.close();
        service.inner.jobs.wait().await;
        assert_eq!(
            std::fs::read(original.join("original.marker")).unwrap(),
            b"original"
        );
        let retired = service
            .inner
            .root
            .join(format!(".retired-{collection}-{}", uuid::Uuid::new_v4()));
        let removed = service
            .inner
            .root
            .join(format!(".removed-{collection}-{}", uuid::Uuid::new_v4()));
        std::fs::rename(&original, &removed).unwrap();
        let lease = runtime_lease(&service.inner.root).unwrap();
        drop(lease);
        assert!(!original.exists() && !removed.exists());
        std::fs::create_dir(&retired).unwrap();
        std::fs::write(retired.join("recover.marker"), b"recover").unwrap();
        let lease = runtime_lease(&service.inner.root).unwrap();
        drop(lease);
        assert!(original.join("recover.marker").exists());
        assert_eq!(blocking.available_permits(), 4);
    }
}
