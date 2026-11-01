use super::domain::*;
use parking_lot::Mutex;
use std::{collections::VecDeque, sync::Arc, time::Instant};

pub const MAX_RECORDS: usize = 300;
pub const MAX_PREVIEW: usize = 32 * 1024;
// The ring owns at most 300 records. At most 16 connections can retain an evicted
// record until their body is dropped. Each direction retains only 32 KiB.
pub struct StoredRecord {
    pub data: CaptureRecord,
    pub request: Vec<u8>,
    pub request_complete: bool,
    pub response: Vec<u8>,
    pub started: Instant,
}
pub type Record = Arc<Mutex<StoredRecord>>;
pub struct CaptureStore {
    pub status: CaptureStatus,
    pub records: VecDeque<Record>,
    pub next_id: u32,
}
impl Default for CaptureStore {
    fn default() -> Self {
        Self {
            status: CaptureStatus::default(),
            records: VecDeque::new(),
            next_id: 1,
        }
    }
}
impl CaptureStore {
    pub fn changed(&mut self) {
        self.status.revision = self.status.revision.wrapping_add(1);
        self.status.count = self.records.len() as u32;
    }
    pub fn insert(&mut self, mut data: CaptureRecord) -> Record {
        data.summary.id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let record = Arc::new(Mutex::new(StoredRecord {
            data,
            request: vec![],
            request_complete: false,
            response: vec![],
            started: Instant::now(),
        }));
        if self.records.len() == MAX_RECORDS {
            // Favorites are a view on this bounded session, not an unbounded archive.
            self.records.pop_front();
            self.status.evicted = self.status.evicted.saturating_add(1);
        }
        self.records.push_back(record.clone());
        self.changed();
        record
    }
    pub fn clear(&mut self) {
        self.records.clear();
        self.status.evicted = 0;
        self.changed();
    }
}
impl StoredRecord {
    pub fn append(&mut self, response: bool, bytes: &[u8]) {
        let target = if response {
            &mut self.response
        } else {
            &mut self.request
        };
        let remaining = MAX_PREVIEW.saturating_sub(target.len());
        target.extend_from_slice(&bytes[..bytes.len().min(remaining)]);
        if response {
            self.data.response_truncated |= bytes.len() > remaining;
            self.data.summary.size = self
                .data
                .summary
                .size
                .saturating_add(bytes.len().min(u32::MAX as usize) as u32);
        } else {
            self.data.request_truncated |= bytes.len() > remaining;
        }
        self.data.summary.duration_ms =
            self.started.elapsed().as_millis().min(u32::MAX as u128) as u32;
    }
    pub fn snapshot(&self) -> CaptureRecord {
        let mut result = self.data.clone();
        result.request_binary = is_binary(&self.request);
        result.response_binary = is_binary(&self.response);
        result.request_body = preview(&self.request, result.request_binary);
        result.response_body = preview(&self.response, result.response_binary);
        result
    }
}
fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(1024).any(|b| *b == 0)
        || std::str::from_utf8(bytes).is_err_and(|e| e.error_len().is_some())
}
fn preview(bytes: &[u8], binary: bool) -> String {
    if binary {
        bytes
            .iter()
            .take(4096)
            .map(|b| format!("{b:02x} "))
            .collect()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_and_binary_are_distinguished() {
        assert!(!is_binary("中文 JSON".as_bytes()));
        assert!(is_binary(&[0, 1, 2]));
        assert_eq!(preview(&[0xff, 0x00], true), "ff 00 ");
    }
}
