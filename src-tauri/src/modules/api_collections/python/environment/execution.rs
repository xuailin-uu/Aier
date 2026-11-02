use super::*;

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) struct Running {
    pub owner: String,
    pub node: String,
    pub cancel: CancellationToken,
    pub done: CancellationToken,
    lease: Arc<std::fs::File>,
}

impl PythonEnvironmentService {
    #[cfg(windows)]
    async fn automatic_environment(&self, owner: Owner) -> AppResult<CollectionPythonEnvironment> {
        let service = self.clone();
        let collection = owner.collection.clone();
        match self
            .operation(
                format!("auto:{collection}"),
                "auto-v1".into(),
                owner,
                move |context| async move {
                    let root = service.inner.root.clone();
                    let read_collection = collection.clone();
                    let stored = context
                        .blocking(move || read_environment(&root, &read_collection))
                        .await?;
                    if let Some((manifest, bytes)) = stored {
                        #[cfg(windows)]
                        {
                            let output = process::run(
                                process::executable(
                                    &service.inner.root.join(environment_name(&collection)),
                                ),
                                vec!["-I".into(), "-c".into(), PROBE.into()],
                                service.inner.root.clone(),
                                vec![],
                                Duration::from_secs(3),
                                16 * 1024,
                                &context,
                            )
                            .await?;
                            process::validate_probe(&output, true)?;
                        }
                        return Ok(Outcome::Environment(service.describe(manifest, bytes)));
                    }
                    let cache = service
                        .inner
                        .cache
                        .lock()
                        .as_ref()
                        .filter(|cache| cache.at.elapsed() < Duration::from_secs(300))
                        .cloned();
                    let cache = if let Some(cache) = cache {
                        cache
                    } else {
                        service.probe(context.clone()).await?;
                        service.inner.cache.lock().clone().ok_or_else(|| {
                            error("python_probe_failed", "无法读取 Python 检测结果")
                        })?
                    };
                    let candidate = cache
                        .candidates
                        .into_iter()
                        .find(|candidate| candidate.dto.usable)
                        .ok_or_else(|| {
                            error(
                                "python_missing",
                                "未发现通过自检的 Python，请在脚本的 Python 环境中检测并选择解释器",
                            )
                        })?;
                    if !cache.uv.dto.usable {
                        return Err(error(
                            "uv_missing",
                            "未发现可用 uv，请在 Python 环境中重新检测",
                        ));
                    }
                    service
                        .create_environment(&collection, candidate, cache.uv, false, context)
                        .await
                        .map(Outcome::Environment)
                },
            )
            .await?
        {
            Outcome::Environment(value) => Ok(value),
            _ => Err(error("python_worker_failed", "Python 环境结果无效")),
        }
    }

    #[cfg(not(windows))]
    pub(crate) async fn run_code(
        &self,
        _owner: Owner,
        _input: Vec<u8>,
    ) -> AppResult<super::super::process::Output> {
        Err(error(
            "python_windows_required",
            "请在 Windows 桌面应用中执行 Python 脚本",
        ))
    }

    #[cfg(windows)]
    pub(crate) async fn run_code(
        &self,
        owner: Owner,
        input: Vec<u8>,
    ) -> AppResult<super::super::process::Output> {
        let owner_id = owner.id.clone();
        let node = owner.node.clone();
        let collection = owner.collection.clone();
        let owner_cancel = owner.cancel.clone();
        // Fast reuse while another script holds a runtime lease needs no environment
        // mutation. Otherwise the existing environment operation owns self-test/create.
        let already_running = !self.inner.running.lock().is_empty();
        if !already_running {
            self.automatic_environment(owner).await?;
        } else {
            drop(owner.reservation);
        }
        let serial = self
            .inner
            .serial
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("python_busy", "Python 环境正在变更，请稍后发送").retryable())?;
        let slot = self
            .inner
            .script_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                error("python_execution_limit", "最多同时执行两个 Python 脚本请求").retryable()
            })?;
        if self.inner.closed.is_cancelled() || owner_cancel.is_cancelled() {
            return Err(error("python_cancelled", "Python 执行已取消"));
        }
        let context = Context {
            cancel: CancellationToken::new(),
            jobs: TaskTracker::new(),
            blocking: self.inner.blocking.clone(),
        };
        let root = self.inner.root.clone();
        let check_collection = collection.clone();
        // Serialize admission with environment operations and pin a shared cross-process
        // lease until the last actual process tree and its pipes have been reaped.
        context
            .blocking(move || {
                read_environment(&root, &check_collection)?.ok_or_else(|| {
                    error("python_environment_missing", "请先创建此集合的 Python 环境")
                })
            })
            .await?;
        let lease = self
            .inner
            .running
            .lock()
            .values()
            .next()
            .map(|run| run.lease.clone());
        let lease = if let Some(lease) = lease {
            lease
        } else {
            let root = self.inner.root.clone();
            Arc::new(context.blocking(move || runtime_lease(&root)).await?)
        };
        let registration = self.inner.tasks.register(&node, "collection-python-script");
        self.inner
            .tasks
            .set_state(&registration.id, TaskState::Running);
        let context = Context {
            cancel: registration.cancellation.clone(),
            ..context
        };
        let id = registration.id.clone();
        let done = CancellationToken::new();
        self.inner.running.lock().insert(
            id.clone(),
            Running {
                owner: owner_id,
                node,
                cancel: context.cancel.clone(),
                done: done.clone(),
                lease,
            },
        );
        drop(serial);
        let service = self.clone();
        self.inner
            .jobs
            .spawn(async move {
                let work = process::run_script(
                    process::executable(&service.inner.root.join(environment_name(&collection))),
                    service.inner.root.clone(),
                    input,
                    &context,
                );
                tokio::pin!(work);
                let result = tokio::select! {biased;
                    _=owner_cancel.cancelled()=>{context.cancel.cancel();work.await},
                    _=service.inner.closed.cancelled()=>{context.cancel.cancel();work.await},
                    result=&mut work=>result,
                };
                context.jobs.close();
                context.jobs.wait().await;
                service.inner.tasks.set_state(
                    &id,
                    if context.cancel.is_cancelled() {
                        TaskState::Cancelled
                    } else if result.is_ok() {
                        TaskState::Completed
                    } else {
                        TaskState::Failed
                    },
                );
                service.inner.tasks.remove(&id);
                service.inner.running.lock().remove(&id);
                drop(slot);
                done.cancel();
                result
            })
            .await
            .map_err(|_| error("python_worker_failed", "Python 执行任务异常结束"))?
    }
}
