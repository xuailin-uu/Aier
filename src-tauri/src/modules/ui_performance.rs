use std::sync::OnceLock;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

const MAX_BATCH: usize = 16;
const MAX_SAMPLES_PER_SECOND: usize = 64;
static PROCESS_STARTED: OnceLock<Instant> = OnceLock::new();

pub fn process_started_at() -> Instant {
    *PROCESS_STARTED.get_or_init(Instant::now)
}

pub fn native_stage(stage: &'static str, started: Instant) {
    tracing::info!(target: "app::performance", stage,
        duration_ms = started.elapsed().as_millis() as u64,
        process_elapsed_ms = process_started_at().elapsed().as_millis() as u64,
        "native startup stage");
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum UiPerformancePhase {
    StartupEntry,
    StartupPresented,
    RouteModule,
    RouteCommit,
    RouteReady,
    RouteTimeout,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UiPerformanceSample {
    pub phase: UiPerformancePhase,
    pub route: String,
    pub duration_ms: f64,
    pub long_task_ms: f64,
    pub resource_count: u32,
    pub transfer_bytes: u32,
    pub succeeded: bool,
}

struct LogBudget {
    window: Instant,
    samples: usize,
}

pub struct UiPerformanceService {
    budget: Mutex<LogBudget>,
}

impl Default for UiPerformanceService {
    fn default() -> Self {
        Self {
            budget: Mutex::new(LogBudget {
                window: Instant::now(),
                samples: 0,
            }),
        }
    }
}

fn valid_route(route: &str) -> bool {
    matches!(
        route,
        "/workspace/empty"
            | "/overview"
            | "/settings/ai/usage"
            | "/api"
            | "/database"
            | "/ai/chat"
            | "/ai/knowledge"
            | "/ai/prompt"
            | "/files/explorer"
            | "/files/drafts"
            | "/schedule"
            | "/terminal/local"
            | "/system/ports"
            | "/system/network"
            | "/system/environment"
            | "/settings"
            | "/settings/appearance"
            | "/settings/sync"
            | "/settings/notifications"
            | "/settings/about"
            | "/settings/developer"
            | "/settings/ai/general"
            | "/settings/ai/agent"
            | "/settings/ai/providers"
            | "/settings/ai/models"
            | "/settings/ai/mcp-market"
            | "/settings/ai/plugins"
            | "/settings/ai/web-search"
            | "/settings/ai/translation"
            | "/settings/ai/vector-databases"
            | "/settings/ai/parser-engines"
    )
}

impl UiPerformanceService {
    pub fn record(&self, owner: &str, samples: &[UiPerformanceSample]) -> AppResult<()> {
        self.record_at(owner, samples, Instant::now())
    }

    fn record_at(
        &self,
        owner: &str,
        samples: &[UiPerformanceSample],
        now: Instant,
    ) -> AppResult<()> {
        if owner != "main" {
            return Err(AppErrorDto::new(
                "app.owner_mismatch",
                "仅主窗口可记录界面耗时",
            ));
        }
        if samples.is_empty()
            || samples.len() > MAX_BATCH
            || samples.iter().any(|sample| {
                !valid_route(&sample.route)
                    || !sample.duration_ms.is_finite()
                    || !(0.0..=3_600_000.0).contains(&sample.duration_ms)
                    || !sample.long_task_ms.is_finite()
                    || !(0.0..=86_400_000.0).contains(&sample.long_task_ms)
                    || sample.resource_count > 1_000_000
            })
        {
            return Err(AppErrorDto::new(
                "app.invalid_performance_sample",
                "界面耗时记录无效或超过上限",
            ));
        }
        {
            let mut budget = self.budget.lock();
            if now.saturating_duration_since(budget.window) >= Duration::from_secs(1) {
                budget.window = now;
                budget.samples = 0;
            }
            if budget.samples + samples.len() > MAX_SAMPLES_PER_SECOND {
                return Err(AppErrorDto::new(
                    "app.performance_rate_limit",
                    "界面耗时记录过于频繁",
                ));
            }
            budget.samples += samples.len();
        }
        for sample in samples {
            let budget_ms = match sample.phase {
                UiPerformancePhase::StartupPresented => 1000,
                UiPerformancePhase::RouteReady | UiPerformancePhase::RouteTimeout => 500,
                _ => 0,
            };
            tracing::info!(target: "app::performance", phase = ?sample.phase, route = %sample.route,
                duration_ms = sample.duration_ms, budget_ms,
                within_budget = sample.succeeded && (budget_ms == 0 || sample.duration_ms <= f64::from(budget_ms)),
                succeeded = sample.succeeded, long_task_ms = sample.long_task_ms,
                resource_count = sample.resource_count, transfer_bytes = sample.transfer_bytes,
                process_elapsed_ms = process_started_at().elapsed().as_millis() as u64,
                "frontend performance sample");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> UiPerformanceSample {
        UiPerformanceSample {
            phase: UiPerformancePhase::RouteReady,
            route: "/api".into(),
            duration_ms: 40.0,
            long_task_ms: 0.0,
            resource_count: 3,
            transfer_bytes: 100,
            succeeded: true,
        }
    }
    #[test]
    fn validates_owner_routes_numbers_and_batch_before_logging() {
        let service = UiPerformanceService::default();
        assert!(valid_route("/schedule"));
        assert!(service.record("other", &[sample()]).is_err());
        assert!(service.record("main", &[]).is_err());
        assert!(
            service
                .record("main", &vec![sample(); MAX_BATCH + 1])
                .is_err()
        );
        for route in ["/api?token=secret", "file:///private", "/unknown"] {
            let mut value = sample();
            value.route = route.into();
            assert!(service.record("main", &[value]).is_err());
        }
        for duration in [f64::NAN, f64::INFINITY, -1.0, 3_600_001.0] {
            let mut value = sample();
            value.duration_ms = duration;
            assert!(service.record("main", &[value]).is_err());
        }
        assert!(service.record("main", &[sample()]).is_ok());
    }
    #[test]
    fn logging_budget_is_bounded_and_recovers_without_a_worker_or_timer() {
        let service = UiPerformanceService::default();
        let now = Instant::now();
        let batch = vec![sample(); MAX_BATCH];
        for _ in 0..4 {
            assert!(service.record_at("main", &batch, now).is_ok());
        }
        assert_eq!(
            service
                .record_at("main", &[sample()], now)
                .unwrap_err()
                .code,
            "app.performance_rate_limit"
        );
        assert!(
            service
                .record_at("main", &batch, now + Duration::from_secs(1))
                .is_ok()
        );
    }
}
