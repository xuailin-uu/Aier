//! Libraries may spawn stream/socket futures through their executor. Track and
//! bound those futures as part of their request rather than detaching them.
use parking_lot::Mutex;
use std::{future::Future, sync::Arc};
use tokio::task::JoinHandle;
use tokio_util::task::TaskTracker;
#[derive(Debug, Default)]
struct State {
    closed: bool,
    jobs: Vec<JoinHandle<()>>,
}
#[derive(Clone, Debug)]
pub(super) struct Drivers {
    state: Arc<Mutex<State>>,
    tracker: TaskTracker,
}
impl Drivers {
    pub fn new(tracker: TaskTracker) -> Self {
        Self {
            state: Arc::default(),
            tracker,
        }
    }
    pub fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) {
        let mut state = self.state.lock();
        state.jobs.retain(|job| !job.is_finished());
        if state.closed || state.jobs.len() >= 4 {
            return;
        }
        state.jobs.push(self.tracker.spawn(future));
    }
    pub fn abort(&self) -> Vec<JoinHandle<()>> {
        let mut state = self.state.lock();
        state.closed = true;
        let jobs = std::mem::take(&mut state.jobs);
        for job in &jobs {
            job.abort();
        }
        jobs
    }
    pub async fn close(&self) {
        for job in self.abort() {
            let _ = job.await;
        }
    }
}
impl<F: Future<Output = ()> + Send + 'static> hyper::rt::Executor<F> for Drivers {
    fn execute(&self, future: F) {
        self.spawn(future);
    }
}
