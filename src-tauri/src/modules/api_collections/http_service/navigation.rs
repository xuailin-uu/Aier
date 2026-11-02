use super::*;

impl CollectionHttpService {
    pub async fn mutate_navigation(
        &self,
        request: MutateCollectionNavigationRequest,
    ) -> AppResult<CollectionNavigationResult> {
        validate_id(&request.mutation_id)?;
        validate_id(&request.node_id)?;
        if request.watched_ids.len() > 32 {
            return Err(error("tab_limit", "最多关联 32 个打开的标签"));
        }
        for id in &request.watched_ids {
            validate_id(id)?;
        }
        let (permit, tracked) = {
            let _admission = self.inner.admission.lock();
            if self.inner.closed.is_cancelled() {
                return Err(error("closing", "接口工作区正在关闭"));
            }
            let permit = self
                .inner
                .navigation
                .clone()
                .try_acquire_owned()
                .map_err(|_| error("busy", "目录正在更新，请稍后重试").retryable())?;
            (permit, self.inner.jobs.token())
        };
        let service = self.clone();
        // IPC disconnect cannot abandon a database mutation with a retired
        // environment. Shutdown waits for this one bounded owner as well.
        self.inner
            .jobs
            .spawn(async move {
                let (_permit, _tracked) = (permit, tracked);
                service.navigation_owned(request).await
            })
            .await
            .map_err(|_| error("worker_failed", "目录更新异常结束，请重新读取目录"))?
    }

    async fn navigation_owned(
        &self,
        request: MutateCollectionNavigationRequest,
    ) -> AppResult<CollectionNavigationResult> {
        let _structure = if matches!(
            request.action,
            CollectionNavigationAction::Delete { .. } | CollectionNavigationAction::Move { .. }
        ) {
            Some(self.structure_change().await?)
        } else {
            None
        };
        let CollectionNavigationAction::Delete { expected_count } = request.action else {
            return self.inner.repository.mutate_navigation(request).await;
        };
        let preview = match self
            .inner
            .repository
            .deletion_preview(&request.node_id)
            .await
        {
            Ok(preview) => preview,
            Err(cause) if cause.code == "collection.not_found" => {
                let result = self
                    .inner
                    .repository
                    .mutate_navigation(request.clone())
                    .await?;
                // Replay the exact committed mutation before retrying cleanup.
                // A forged/new operation must not remove a cached environment.
                if result.deleted_count > 0
                    && let Some(python) = &self.inner.python
                {
                    python
                        .remove_deleted(&request.node_id)
                        .await
                        .map_err(|_| cleanup_pending())?;
                }
                return Ok(result);
            }
            Err(cause) => return Err(cause),
        };
        if preview.node.revision != request.expected_revision {
            return Err(error("revision_conflict", "目录已经更新，请刷新后重试"));
        }
        if preview.count != expected_count {
            return Err(error("revision_conflict", "目录内容已变化，请重新确认删除"));
        }
        let ids = self
            .inner
            .repository
            .descendant_ids(&request.node_id)
            .await?;
        self.stop_nodes(&ids).await?;
        let environment =
            if preview.node.kind == super::super::domain::CollectionNodeKind::Collection {
                if let Some(python) = &self.inner.python {
                    Some(python.stage_deleted(&request.node_id).await?)
                } else {
                    None
                }
            } else {
                None
            };
        match self.inner.repository.mutate_navigation(request).await {
            Ok(result) => {
                self.release_nodes(&ids);
                if let Some(environment) = environment {
                    environment
                        .finish(true)
                        .await
                        .map_err(|_| cleanup_pending())?;
                }
                Ok(result)
            }
            Err(cause) => {
                if let Some(environment) = environment {
                    environment.finish(false).await?;
                }
                Err(cause)
            }
        }
    }
}
fn cleanup_pending() -> crate::error::AppErrorDto {
    error(
        "cleanup_pending",
        "集合已删除，Python 环境清理尚未完成；请重试原删除操作",
    )
    .retryable()
}
