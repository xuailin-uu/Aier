//! Account-scoped pacing survives library changes, manual retries and restarts.
//! Reserve before sending, so a crash cannot give the next process a free burst.
use super::cloud_document_files::{atomic_json, ensure_safe_path};
use crate::error::AppResult;
use crate::modules::cloud_documents::domain::cloud_error;
use serde::{Deserialize, Serialize};
use std::{io::Read, path::Path};

pub(crate) const REQUEST_INTERVAL_MS: i64 = 4_000; // 450 / 30 min: 75% of the free tier.
const WINDOW_MS: i64 = 30 * 60 * 1_000;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct State {
    version: u32,
    scope: String,
    next_request_ms: i64,
    cooldown_until_ms: i64,
}
fn load(root: &Path, scope: &str) -> AppResult<State> {
    let path = root.join("cloud-sync-rate-limit.json");
    ensure_safe_path(&path)?;
    if path.exists() {
        let metadata = std::fs::symlink_metadata(&path)
            .map_err(|_| cloud_error("sync_config_io", "无法读取同步限流记录"))?;
        if !metadata.is_file() || metadata.len() > 1024 {
            return Err(cloud_error(
                "sync_config_io",
                "同步限流记录无效，已停止远端请求",
            ));
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|_| cloud_error("sync_config_io", "无法读取同步限流记录"))?
            .take(1025)
            .read_to_end(&mut bytes)
            .map_err(|_| cloud_error("sync_config_io", "无法读取同步限流记录"))?;
        if bytes.len() > 1024 {
            return Err(cloud_error("sync_config_io", "同步限流记录超过限制"));
        }
        let state: State = serde_json::from_slice(&bytes)
            .map_err(|_| cloud_error("sync_config_io", "同步限流记录损坏，已停止远端请求"))?;
        if state.version != 1 || state.next_request_ms < 0 || state.cooldown_until_ms < 0 {
            return Err(cloud_error("sync_config_io", "同步限流记录版本或时间无效"));
        }
        if state.scope == scope {
            return Ok(state);
        }
    }
    Ok(State {
        version: 1,
        scope: scope.into(),
        next_request_ms: 0,
        cooldown_until_ms: 0,
    })
}
fn save(root: &Path, state: &State) -> AppResult<()> {
    atomic_json(&root.join("cloud-sync-rate-limit.json"), state)
}
fn lock(root: &Path) -> AppResult<std::fs::File> {
    ensure_safe_path(root)?;
    std::fs::create_dir_all(root)
        .map_err(|_| cloud_error("sync_config_io", "无法创建同步限流目录"))?;
    let path = root.join("cloud-sync-rate-limit.lock");
    ensure_safe_path(&path)?;
    let file = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|_| cloud_error("sync_config_io", "无法锁定同步限流记录"))?;
    file.try_lock()
        .map_err(|_| cloud_error("sync_busy", "另一个应用实例正在更新同步限流记录").retryable())?;
    Ok(file)
}
pub(crate) fn reserve(root: &Path, scope: &str, now_ms: i64) -> AppResult<u64> {
    let _lock = lock(root)?;
    let mut state = load(root, scope)?;
    if state.cooldown_until_ms > now_ms {
        let seconds = (state.cooldown_until_ms - now_ms).saturating_add(999) / 1000;
        return Err(cloud_error(
            "sync_rate_limit",
            &format!("远端请求正在冷却，约 {seconds} 秒后可继续；本地文件已保留"),
        ));
    }
    let at = state.next_request_ms.max(now_ms);
    // A backward clock jump must not reset the rate budget.
    if at.saturating_sub(now_ms) > WINDOW_MS {
        return Err(cloud_error(
            "sync_rate_limit",
            "同步限流时间尚未到达，请检查系统时间后稍后重试",
        ));
    }
    state.next_request_ms = at.saturating_add(REQUEST_INTERVAL_MS);
    save(root, &state)?;
    Ok(at.saturating_sub(now_ms) as u64)
}
pub(crate) fn defer(root: &Path, scope: &str, now_ms: i64, seconds: u64) -> AppResult<()> {
    let _lock = lock(root)?;
    let mut state = load(root, scope)?;
    let delay = i64::try_from(seconds.saturating_mul(1000)).unwrap_or(i64::MAX);
    state.cooldown_until_ms = state.cooldown_until_ms.max(now_ms.saturating_add(delay));
    save(root, &state)
}
pub(crate) fn complete(root: &Path, scope: &str, now_ms: i64) -> AppResult<()> {
    let _lock = lock(root)?;
    let mut state = load(root, scope)?;
    state.next_request_ms = state
        .next_request_ms
        .max(now_ms.saturating_add(REQUEST_INTERVAL_MS));
    save(root, &state)
}
pub(crate) fn retry_after(value: Option<&str>, now_ms: i64, fallback: u64) -> u64 {
    let Some(value) = value.filter(|value| value.len() <= 128) else {
        return fallback;
    };
    if let Ok(seconds) = value.trim().parse::<u64>() {
        return seconds.max(1);
    }
    chrono::DateTime::parse_from_rfc2822(value)
        .ok()
        .map(|date| {
            (date.timestamp_millis().saturating_sub(now_ms).max(1000) as u64).div_ceil(1000)
        })
        .unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_sync_and_restart_share_the_same_account_spacing() {
        let dir = tempfile::tempdir().expect("fixture");
        assert_eq!(reserve(dir.path(), "account-a", 1000).expect("first"), 0);
        assert_eq!(
            reserve(dir.path(), "account-a", 1000).expect("next job"),
            4000
        );
        assert_eq!(
            reserve(dir.path(), "account-a", 1000).expect("reloaded"),
            8000
        );
        assert_eq!(
            reserve(dir.path(), "account-b", 1000).expect("other account"),
            0
        );
    }
    #[test]
    fn remote_cooldown_is_persistent_and_never_shortened() {
        let dir = tempfile::tempdir().expect("fixture");
        defer(dir.path(), "a", 1000, 1800).expect("cooldown");
        defer(dir.path(), "a", 2000, 1).expect("shorter response");
        assert_eq!(
            reserve(dir.path(), "a", 1_800_999)
                .expect_err("still cooling")
                .code,
            "cloud_document.sync_rate_limit"
        );
        assert_eq!(reserve(dir.path(), "a", 1_801_000).expect("resume"), 0);
    }
    #[test]
    fn retry_after_accepts_delta_and_http_date_and_rejects_invalid_values() {
        assert_eq!(retry_after(Some("120"), 0, 1800), 120);
        assert_eq!(
            retry_after(Some("Thu, 01 Jan 1970 00:02:00 GMT"), 0, 1800),
            120
        );
        assert_eq!(retry_after(Some("nonsense"), 0, 1800), 1800);
        assert_eq!(retry_after(None, 0, 1800), 1800);
    }
    #[test]
    fn corrupt_state_and_clock_rollback_fail_closed() {
        let dir = tempfile::tempdir().expect("fixture");
        reserve(dir.path(), "a", WINDOW_MS * 2).expect("reserve");
        assert!(reserve(dir.path(), "a", 1).is_err());
        std::fs::write(dir.path().join("cloud-sync-rate-limit.json"), b"broken").expect("fixture");
        assert!(reserve(dir.path(), "a", WINDOW_MS * 3).is_err());
    }
    #[test]
    fn a_slow_request_cannot_turn_the_next_reservation_into_a_burst() {
        let dir = tempfile::tempdir().expect("fixture");
        reserve(dir.path(), "a", 1000).expect("before send");
        complete(dir.path(), "a", 9000).expect("slow completion");
        assert_eq!(reserve(dir.path(), "a", 9000).expect("next request"), 4000);
    }
}
