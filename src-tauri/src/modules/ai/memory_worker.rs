use super::{AiService, memory::*, memory_files::MemoryFiles};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::ai_memory_repository::Memories,
    tasks::{TaskRegistry, TaskState},
};
use parking_lot::Mutex;
use sqlx::SqlitePool;
use std::{sync::Arc, time::Duration};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub(super) struct MemoryWorker {
    wake: Arc<Notify>,
    done: Arc<Notify>,
    shutdown: CancellationToken,
    current: Arc<Mutex<Option<CancellationToken>>>,
    handle: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}
impl MemoryWorker {
    pub fn start(
        &self,
        pool: SqlitePool,
        ai: Arc<AiService>,
        tasks: TaskRegistry,
        files: MemoryFiles,
    ) {
        let mut handle = self.handle.lock();
        if handle.is_some() || self.shutdown.is_cancelled() {
            return;
        }
        let wake = self.wake.clone();
        let done = self.done.clone();
        let current = self.current.clone();
        let stop = self.shutdown.clone();
        let registration = tasks.register_background_service("ai-memory", "memory-session");
        tasks.set_state(&registration.id, TaskState::Running);
        files.begin_loading();
        *handle = Some(tauri::async_runtime::spawn(async move {
            let repo = Memories(&pool);
            if let Err(error) = repo.refresh_files(&files, false).await {
                tracing::warn!(code=%error.code, "memory file startup deferred");
            }
            files.end_loading();
            loop {
                if stop.is_cancelled() || registration.cancellation.is_cancelled() {
                    break;
                }
                if let Err(error) = repo.refresh_files(&files, false).await {
                    tracing::warn!(code=%error.code, "memory file refresh deferred");
                }
                if let Err(error) = repo.withdraw_files(&files).await {
                    tracing::warn!(code=%error.code, "memory source withdrawal deferred");
                }
                let sleep = match repo.claim().await {
                    Ok(Some(job)) => {
                        // Waiting for queued work is a service. Only a claimed
                        // job has user work to protect through commit or release.
                        let operation = tasks.register_hosted("ai-memory", "memory-judgment");
                        tasks.set_state(&operation.id, TaskState::Running);
                        let cancel = stop.child_token();
                        *current.lock() = Some(cancel.clone());
                        let result = tokio::select! {
                            biased;
                            _=registration.cancellation.cancelled()=>None,
                            _=operation.cancellation.cancelled()=>None,
                            _=cancel.cancelled()=>None,
                            result=judge(&ai,&repo,&files,&job,&cancel)=>Some(result)
                        };
                        *current.lock() = None;
                        match result {
                            None => {
                                let _ = repo.release(&job.lease).await;
                            }
                            Some(Err(e)) => {
                                tracing::warn!(code=%e.code,"memory decision deferred or failed");
                                let _ = repo.fail(&job, &e).await;
                            }
                            Some(Ok(())) => {}
                        }
                        tasks.remove(&operation.id);
                        done.notify_waiters();
                        continue;
                    }
                    Ok(None) => repo.next_delay().await.unwrap_or(Some(30)).unwrap_or(3600),
                    Err(_) => 30,
                };
                tokio::select! {
                    _=wake.notified()=>{},
                    _=tokio::time::sleep(Duration::from_secs(sleep))=>{},
                    _=stop.cancelled()=>break,
                    _=registration.cancellation.cancelled()=>break,
                }
            }
            tasks.remove(&registration.id);
        }));
    }
    pub fn wake(&self) {
        self.wake.notify_one()
    }
    pub fn cancel_current(&self) {
        if let Some(token) = self.current.lock().as_ref() {
            token.cancel()
        }
        self.done.notify_waiters();
    }
    pub fn shutdown(&self) {
        self.shutdown.cancel()
    }
    pub async fn join(&self) {
        self.shutdown();
        let handle = self.handle.lock().take();
        if let Some(h) = handle {
            let _ = h.await;
        }
    }
    pub async fn receipt(&self, pool: &SqlitePool, source: &str) -> AppResult<String> {
        tokio::time::timeout(Duration::from_secs(32), async {
            loop {
                let done = self.done.notified();
                if let Some(text) = Memories(pool).receipt(source).await? {
                    return Ok(text);
                }
                tokio::select! {_=done=>{},_=self.shutdown.cancelled()=>return Err(conflict())}
            }
        })
        .await
        .unwrap_or_else(|_| Ok("记忆仍在后台判断，请在 AI 通用设置中查看结果。".into()))
    }
}
impl Drop for MemoryWorker {
    fn drop(&mut self) {
        self.shutdown()
    }
}
async fn judge(
    ai: &AiService,
    repo: &Memories<'_>,
    files: &MemoryFiles,
    j: &Job,
    cancel: &CancellationToken,
) -> AppResult<()> {
    if j.content.trim().is_empty() || sensitive(&j.content) || prohibited(&j.content) {
        return repo
            .file_commit(
                files,
                j,
                vec![],
                Judgment {
                    items: vec![],
                    ignore: Some("private".into()),
                },
                None,
            )
            .await;
    }
    let remaining = j.content.get(j.cursor as usize..).ok_or_else(invalid)?;
    let mut end = remaining.floor_char_boundary(2700.min(remaining.len()));
    if end < remaining.len()
        && let Some((at, ch)) = remaining[..end]
            .rmatch_indices(['\n', '。', '；', '！'])
            .next()
        && at > 900
    {
        end = at + ch.len()
    }
    let text = &remaining[..end];
    let next = (end < remaining.len()).then_some(j.cursor + end as i64);
    let previous = if sensitive(&j.previous) {
        ""
    } else {
        &j.previous
    };
    let mut peers = files.peers(&j.scope, text);
    let mut input = prompt(text, previous, &peers, !j.scope.is_empty());
    while input.len() > 9000 && !peers.is_empty() {
        peers.pop();
        input = prompt(text, previous, &peers, !j.scope.is_empty());
    }
    let result = tokio::time::timeout(
        Duration::from_secs(30),
        ai.judge_memory(&j.model, &j.provider, &input, cancel),
    )
    .await
    .map_err(|_| AppErrorDto::new("ai.memory_timeout", "记忆判断超时").retryable())??;
    repo.record_cost(
        result.usage.input_tokens.unwrap_or_default(),
        result.usage.output_tokens.unwrap_or_default(),
    )
    .await?;
    let output = result
        .text
        .trim()
        .trim_start_matches("```json")
        .trim_end_matches("```")
        .trim();
    let judgment: Judgment = serde_json::from_str(output).map_err(|_| invalid())?;
    judgment.validate(text, &peers)?;
    repo.file_commit(files, j, peers, judgment, next).await
}
