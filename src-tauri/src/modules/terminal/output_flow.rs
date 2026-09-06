/*---------------------------------------------------------------------------------------------
 *  Copyright (c) Microsoft Corporation. All rights reserved.
 *  Licensed under the MIT License. See License.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// Flow-control watermarks and acknowledgement chunking follow VS Code
// TerminalInstance at commit 48ac1875628144c02d79ff412e0323af9991dfc7.

use parking_lot::{Condvar, Mutex};
use tokio::sync::Notify;

use crate::error::{AppErrorDto, AppResult};

pub(crate) const FLOW_CONTROL_HIGH_WATERMARK: usize = 100_000;
pub(crate) const FLOW_CONTROL_LOW_WATERMARK: usize = 5_000;
pub(crate) const FLOW_CONTROL_ACK_CHUNK: u32 = 5_000;
pub(crate) const FLOW_CONTROL_MAX_ACK: u32 = 100_000;

#[derive(Default)]
pub(crate) struct OutputFlowControl {
    state: Mutex<OutputFlowState>,
    local_changed: Condvar,
    async_changed: Notify,
}

#[derive(Default)]
struct OutputFlowState {
    unacknowledged_chars: usize,
    paused: bool,
    cancelled: bool,
}

impl OutputFlowControl {
    pub(crate) fn record_output(&self, data: &str) {
        let char_count = data.encode_utf16().count();
        if char_count == 0 {
            return;
        }

        let mut state = self.state.lock();
        if state.cancelled {
            return;
        }
        state.unacknowledged_chars = state.unacknowledged_chars.saturating_add(char_count);
        if state.unacknowledged_chars > FLOW_CONTROL_HIGH_WATERMARK {
            state.paused = true;
        }
    }

    pub(crate) fn acknowledge(&self, char_count: u32) {
        let mut state = self.state.lock();
        state.unacknowledged_chars = state
            .unacknowledged_chars
            .saturating_sub(char_count as usize);
        let resumed = state.paused && state.unacknowledged_chars < FLOW_CONTROL_LOW_WATERMARK;
        if resumed {
            state.paused = false;
        }
        drop(state);

        if resumed {
            self.local_changed.notify_all();
            self.async_changed.notify_waiters();
        }
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.state.lock().paused
    }

    pub(crate) fn wait_for_local_read(&self) -> bool {
        let mut state = self.state.lock();
        while state.paused && !state.cancelled {
            self.local_changed.wait(&mut state);
        }
        !state.cancelled
    }

    pub(crate) async fn wait_for_async_resume(&self) -> bool {
        loop {
            let notified = self.async_changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let state = self.state.lock();
                if state.cancelled {
                    return false;
                }
                if !state.paused {
                    return true;
                }
            }
            notified.await;
        }
    }

    pub(crate) fn cancel(&self) {
        let mut state = self.state.lock();
        if state.cancelled {
            return;
        }
        state.cancelled = true;
        state.paused = false;
        drop(state);
        self.local_changed.notify_all();
        self.async_changed.notify_waiters();
    }

    #[cfg(test)]
    fn unacknowledged_chars(&self) -> usize {
        self.state.lock().unacknowledged_chars
    }
}

pub(crate) fn validate_acknowledgement(char_count: i64) -> AppResult<u32> {
    if char_count <= 0
        || char_count > i64::from(FLOW_CONTROL_MAX_ACK)
        || char_count % i64::from(FLOW_CONTROL_ACK_CHUNK) != 0
    {
        return Err(AppErrorDto::new(
            "terminal.ack_invalid",
            "终端输出确认数量无效",
        ));
    }
    Ok(char_count as u32)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    use super::*;

    #[test]
    fn counts_javascript_utf16_code_units() {
        let flow = OutputFlowControl::default();
        flow.record_output("A😀中");
        assert_eq!(flow.unacknowledged_chars(), 4);
    }

    #[test]
    fn resumes_only_below_the_low_watermark() {
        let flow = OutputFlowControl::default();
        flow.record_output(&"x".repeat(FLOW_CONTROL_HIGH_WATERMARK + 1));
        assert!(flow.is_paused());

        flow.acknowledge(95_000);
        assert!(flow.is_paused());
        flow.acknowledge(5_000);
        assert!(!flow.is_paused());
        assert_eq!(flow.unacknowledged_chars(), 1);
    }

    #[test]
    fn cancellation_wakes_a_paused_local_reader() {
        let flow = Arc::new(OutputFlowControl::default());
        flow.record_output(&"x".repeat(FLOW_CONTROL_HIGH_WATERMARK + 1));
        let waiting = Arc::clone(&flow);
        let worker = thread::spawn(move || waiting.wait_for_local_read());
        thread::sleep(Duration::from_millis(10));
        flow.cancel();
        assert!(!worker.join().expect("reader wait thread should finish"));
    }

    #[tokio::test]
    async fn acknowledgement_wakes_a_paused_async_reader() {
        let flow = Arc::new(OutputFlowControl::default());
        flow.record_output(&"x".repeat(FLOW_CONTROL_HIGH_WATERMARK + 1));
        let waiting = Arc::clone(&flow);
        let worker = tokio::spawn(async move { waiting.wait_for_async_resume().await });
        tokio::task::yield_now().await;
        flow.acknowledge(100_000);
        assert!(worker.await.expect("async reader wait should finish"));
    }

    #[tokio::test]
    async fn paused_output_wait_does_not_block_ssh_control_messages() {
        let flow = OutputFlowControl::default();
        flow.record_output(&"x".repeat(FLOW_CONTROL_HIGH_WATERMARK + 1));
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        sender.send("resize").await.expect("control queue is open");

        let selected = tokio::select! {
            biased;
            command = receiver.recv() => command,
            _ = flow.wait_for_async_resume() => Some("output-resumed"),
        };
        assert_eq!(selected, Some("resize"));
        flow.cancel();
    }

    #[test]
    fn validates_bounded_ack_chunks() {
        assert_eq!(validate_acknowledgement(5_000), Ok(5_000));
        assert_eq!(validate_acknowledgement(100_000), Ok(100_000));
        for invalid in [-5_000, 0, 1, 4_999, 100_001, 105_000] {
            let error = validate_acknowledgement(invalid).expect_err("ack must be rejected");
            assert_eq!(error.code, "terminal.ack_invalid");
        }
    }
}
