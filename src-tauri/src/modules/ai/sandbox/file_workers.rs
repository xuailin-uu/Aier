//! Additional slots are restricted to pure file reads, decoding and search.
//! They never authorize general Win32 operations, writes, shell or network work.
//! See the Windows concurrency measurements under docs/measurements/.
use super::*;
use std::sync::LazyLock;

const RESERVED_READS: usize = 4;
static RESERVED: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(RESERVED_READS)));

#[derive(Clone, Copy)]
pub(super) struct FileWorkers<'a> {
    common: &'a Arc<Semaphore>,
    reserved: Option<&'a Arc<Semaphore>>,
}

impl<'a> FileWorkers<'a> {
    pub(super) fn new(common: &'a Arc<Semaphore>) -> Self {
        Self {
            common,
            reserved: Some(&RESERVED),
        }
    }
    #[cfg(all(test, windows))]
    pub(super) fn isolated(common: &'a Arc<Semaphore>) -> Self {
        Self {
            common,
            reserved: None,
        }
    }
    #[cfg(all(test, windows))]
    pub(super) fn available(&self) -> usize {
        self.common.available_permits() + self.reserved.map_or(0, |s| s.available_permits())
    }

    pub(super) async fn run<T: Send + 'static>(
        self,
        stop: CancellationToken,
        work: impl FnOnce() -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let stopped = || AppErrorDto::new("ai.cancelled", "文件读取已取消");
        if stop.is_cancelled() || self.common.is_closed() {
            return Err(stopped());
        }
        let spare = async {
            if let Some(permits) = self.reserved {
                permits.clone().acquire_owned().await
            } else {
                std::future::pending().await
            }
        };
        // Prefer dedicated capacity so that unrelated host calls keep their
        // normal headroom. Closing the application gate wakes both waiters.
        let permit = tokio::select! {
            biased;
            _ = stop.cancelled() => return Err(stopped()),
            result = spare => result,
            result = self.common.clone().acquire_owned() => result,
        }
        .map_err(|_| stopped())?;
        let common = self.common.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if stop.is_cancelled() || common.is_closed() {
                return Err(stopped());
            }
            work()
        })
        .await
        .map_err(|_| AppErrorDto::new("ai.project_io_failed", "文件工作线程中断"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn file_workers_share_permits_and_close_waiters() {
        let common = Arc::new(Semaphore::new(4));
        let reserved = Arc::new(Semaphore::new(RESERVED_READS));
        let first = FileWorkers {
            common: &common,
            reserved: Some(&reserved),
        };
        let second = first;
        let cancel = CancellationToken::new();
        let all_common = common.acquire_many(4).await.unwrap();
        assert_eq!(first.run(cancel.clone(), || Ok(3)).await.unwrap(), 3);
        assert_eq!(reserved.available_permits(), RESERVED_READS);
        let all_reserved = reserved.acquire_many(RESERVED_READS as u32).await.unwrap();
        let waiting = second.run(cancel.clone(), || -> AppResult<()> {
            panic!("cancelled read ran")
        });
        tokio::pin!(waiting);
        assert!(futures::poll!(&mut waiting).is_pending());
        cancel.cancel();
        assert_eq!(waiting.await.unwrap_err().code, "ai.cancelled");
        let shutdown = first.run(CancellationToken::new(), || -> AppResult<()> {
            panic!("late read ran")
        });
        tokio::pin!(shutdown);
        assert!(futures::poll!(&mut shutdown).is_pending());
        common.close();
        assert_eq!(shutdown.await.unwrap_err().code, "ai.cancelled");
        drop((all_common, all_reserved));
        assert_eq!(common.available_permits(), 4);
        assert_eq!(reserved.available_permits(), RESERVED_READS);
        assert!(
            second
                .run(CancellationToken::new(), || Ok(0))
                .await
                .is_err()
        );
    }
}
