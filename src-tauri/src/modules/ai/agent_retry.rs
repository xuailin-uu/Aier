//! Bounded retries for host-owned, read-only network steps.
use std::{future::Future, time::Duration};

use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;

use crate::error::{AppErrorDto, AppResult};

fn transient(code: &str) -> bool {
    matches!(
        code,
        "web_search.timeout"
            | "web_search.network_failed"
            | "web_search.response_read_failed"
            | "mcp_plugin.connection_failed"
            | "mcp_plugin.connection_timeout"
    )
}

pub(super) fn timeout() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_dependency_timeout",
        "等待网络服务恢复已超时，请检查连接后重新生成",
    )
    .retryable()
}

pub(super) async fn read<T, F, Fut>(
    params: super::agent_settings::HostParameters,
    cancellation: &CancellationToken,
    mut progress: impl FnMut(u8) -> AppResult<()>,
    mut request: F,
) -> AppResult<T>
where
    F: FnMut(Instant) -> Fut,
    Fut: Future<Output = AppResult<T>>,
{
    let deadline = Instant::now() + Duration::from_secs(params.dependency_timeout_s.into());
    let mut attempt = 0;
    let result = async {
        loop {
            if cancellation.is_cancelled() {
                return Err(AppErrorDto::new("ai.cancelled", "本轮已取消"));
            }
            if Instant::now() >= deadline { return Err(timeout()); }
            // The owner enforces this deadline and waits for cleanup before returning.
            let result = request(deadline).await;
            let error = match result {
                Err(error) if transient(&error.code) && u32::from(attempt) < params.dependency_retries => error,
                other => return other,
            };
            let delay = Duration::from_millis(u64::from(params.retry_base_ms) << attempt);
            if Instant::now() + delay >= deadline {
                return Err(error);
            }
            attempt += 1;
            progress(attempt)?;
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(AppErrorDto::new("ai.cancelled", "本轮已取消")),
                _ = sleep(delay) => {}
            }
        }
    }.await;
    if attempt > 0 && !cancellation.is_cancelled() {
        progress(0)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    #[tokio::test]
    async fn t11_search_and_mcp_read_retry_on_the_same_deadline() {
        for code in ["web_search.network_failed", "mcp_plugin.connection_failed"] {
            let mut deadlines = Vec::new();
            let mut events = Vec::new();
            let value = read(
                super::super::agent_settings::AiAgentSettings::default()
                    .host_parameters()
                    .unwrap(),
                &CancellationToken::new(),
                |n| {
                    events.push(n);
                    Ok(())
                },
                |until| {
                    deadlines.push(until);
                    ready(if deadlines.len() == 1 {
                        Err(AppErrorDto::new(code, "offline"))
                    } else {
                        Ok(42)
                    })
                },
            )
            .await
            .unwrap();
            assert_eq!(value, 42);
            assert_eq!(deadlines, [deadlines[0]; 2]);
            assert_eq!(events, [1, 0]);
        }
    }

    #[tokio::test]
    async fn t11_search_cancel_or_invalid_configuration_stops_dispatch() {
        for cancel in [true, false] {
            let token = CancellationToken::new();
            let mut calls = 0;
            let error = read(
                super::super::agent_settings::AiAgentSettings::default()
                    .host_parameters()
                    .unwrap(),
                &token,
                |_| {
                    assert!(cancel);
                    token.cancel();
                    Ok(())
                },
                |_| {
                    calls += 1;
                    let code = if cancel {
                        "web_search.network_failed"
                    } else {
                        "web_search.default_provider_missing"
                    };
                    ready(Err::<(), _>(AppErrorDto::new(code, "search")))
                },
            )
            .await
            .unwrap_err();
            assert_eq!(calls, 1);
            assert_eq!(
                error.code,
                if cancel {
                    "ai.cancelled"
                } else {
                    "web_search.default_provider_missing"
                }
            );
        }
    }
}
