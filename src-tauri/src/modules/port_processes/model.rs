use std::time::Instant;

use super::domain::{SourceHealthState, SystemSourceKind, TransportProtocol};

#[derive(Debug, Clone)]
pub struct ProcessRecord {
    pub application_name: Option<String>,
    pub usage: super::domain::ProcessUsage,
    pub key: String,
    pub source_kind: SystemSourceKind,
    pub source_label: String,
    pub fingerprint: String,
    pub pid: Option<u32>,
    pub parent_pid: Option<u32>,
    pub container_id: Option<String>,
    pub name: String,
    pub command: Option<String>,
    pub executable_path: Option<String>,
    pub application_icon_key: Option<String>,
    pub project_path: Option<String>,
    pub project_path_source: Option<String>,
    pub access_limited: bool,
    pub has_top_level_window: bool,
}

#[derive(Debug, Clone)]
pub struct ListenerRecord {
    pub owner_key: String,
    pub protocol: TransportProtocol,
    pub port: u16,
    pub bind_address: String,
    pub forwarded: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SourceCollection {
    pub memory_load_percent: Option<f64>,
    pub tcp_endpoints: std::collections::HashMap<String, Vec<String>>,
    pub processes: Vec<ProcessRecord>,
    pub listeners: Vec<ListenerRecord>,
    pub application_icons: std::collections::HashMap<String, String>,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct CachedSource {
    pub kind: SystemSourceKind,
    pub label: String,
    pub collection: SourceCollection,
    pub state: SourceHealthState,
    pub captured_at: Option<String>,
    pub captured_instant: Option<Instant>,
    pub attempted_instant: Option<Instant>,
    pub message: Option<String>,
}

impl CachedSource {
    pub fn empty(kind: SystemSourceKind, label: impl Into<String>) -> Self {
        Self {
            kind,
            label: label.into(),
            collection: SourceCollection::default(),
            state: SourceHealthState::Unavailable,
            captured_at: None,
            captured_instant: None,
            attempted_instant: None,
            message: Some("尚未采集".to_string()),
        }
    }
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Default)]
pub struct ProcessCounters {
    pub cpu_ms: u64,
    pub read: Option<u64>,
    pub written: Option<u64>,
    pub io: Option<u64>,
    pub network: Option<u64>,
}

#[cfg(any(windows, test))]
impl ProcessCounters {
    pub fn rates(
        self,
        previous: Self,
        elapsed: std::time::Duration,
        cores: usize,
    ) -> super::domain::ProcessUsage {
        let seconds = elapsed.as_secs_f64();
        if !(0.1..=30.0).contains(&seconds) {
            return Default::default();
        }
        let rate = |now: Option<u64>, last: Option<u64>| {
            now?.checked_sub(last?)
                .map(|bytes| (bytes as f64 / seconds).round() as u64)
        };
        super::domain::ProcessUsage {
            cpu_percent: self
                .cpu_ms
                .checked_sub(previous.cpu_ms)
                .map(|ms| (ms as f64 / (10.0 * seconds * cores.max(1) as f64)).min(100.0)),
            io_bytes_per_second: rate(self.io, previous.io),
            read_bytes_per_second: rate(self.read, previous.read),
            write_bytes_per_second: rate(self.written, previous.written),
            network_bytes_per_second: rate(self.network, previous.network),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ProcessCounters;
    use std::time::Duration;
    #[test]
    fn rates_account_for_processor_count_and_sampling_interval() {
        let before = ProcessCounters {
            cpu_ms: 100,
            io: Some(10),
            read: Some(7),
            ..Default::default()
        };
        let now = ProcessCounters {
            cpu_ms: 1100,
            io: Some(4106),
            read: Some(19),
            network: Some(5),
            ..Default::default()
        };
        let rate = now.rates(before, Duration::from_secs(2), 4);
        assert_eq!(rate.cpu_percent, Some(12.5));
        assert_eq!(rate.io_bytes_per_second, Some(2048));
        assert_eq!(rate.read_bytes_per_second, Some(6));
        assert_eq!(rate.network_bytes_per_second, None);
        assert_eq!(
            before
                .rates(now, Duration::from_secs(2), 4)
                .io_bytes_per_second,
            None
        );
        assert_eq!(
            now.rates(before, Duration::from_secs(60), 4).cpu_percent,
            None
        );
        assert_eq!(now.rates(before, Duration::ZERO, 4).cpu_percent, None);
    }
}
