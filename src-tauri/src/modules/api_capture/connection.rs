//! Bounded browser connections: active exchanges are protected; idle keep-alives
//! can be retired gracefully to admit another origin without raising the limit.
use super::{Inner, error, system_proxy::Upstream};
use crate::error::AppResult;
use parking_lot::Mutex;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Notify;

pub struct Activity {
    state: Mutex<ActivityState>,
    changed: Arc<Notify>,
}
struct ActivityState {
    active: usize,
    idle_since: Instant,
    closing: bool,
}
pub struct Exchange {
    activity: Arc<Activity>,
}
impl Activity {
    pub fn new(changed: Arc<Notify>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(ActivityState {
                active: 0,
                idle_since: Instant::now(),
                closing: false,
            }),
            changed,
        })
    }
    pub fn enter(self: &Arc<Self>) -> Option<Exchange> {
        let mut state = self.state.lock();
        if state.closing {
            return None;
        }
        state.active += 1;
        Some(Exchange {
            activity: self.clone(),
        })
    }
    pub fn idle_since(&self) -> Option<Instant> {
        let state = self.state.lock();
        (state.active == 0 && !state.closing).then_some(state.idle_since)
    }
    pub fn retire_idle(&self) -> bool {
        let mut state = self.state.lock();
        if state.active != 0 || state.closing {
            return false;
        }
        state.closing = true;
        true
    }
}
impl Drop for Exchange {
    fn drop(&mut self) {
        let mut state = self.activity.state.lock();
        state.active -= 1;
        if state.active == 0 {
            state.idle_since = Instant::now();
            self.activity.changed.notify_one();
        }
    }
}

#[derive(Clone)]
pub struct ClientFactory {
    verify_ssl: bool,
    upstream: Upstream,
    #[cfg(test)]
    roots: Vec<reqwest::Certificate>,
}
impl Default for ClientFactory {
    fn default() -> Self {
        Self::new(Upstream::default())
    }
}
impl ClientFactory {
    pub(super) fn verification(mut self, verify: bool) -> Self {
        self.verify_ssl = verify;
        self
    }
    pub fn new(upstream: Upstream) -> Self {
        Self {
            upstream,
            verify_ssl: true,
            #[cfg(test)]
            roots: Vec::new(),
        }
    }
    #[cfg(test)]
    pub fn with_root(mut self, root: reqwest::Certificate) -> Self {
        self.roots.push(root);
        self
    }
    pub fn build(&self, http1_only: bool) -> AppResult<reqwest::Client> {
        let mut builder = self
            .upstream
            .configure(reqwest::Client::builder().no_proxy())
            .danger_accept_invalid_certs(!self.verify_ssl)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(1)
            .pool_idle_timeout(Duration::from_secs(15))
            .tcp_nodelay(true)
            .http2_max_header_list_size(32 * 1024);
        if http1_only {
            builder = builder.http1_only();
        }
        #[cfg(test)]
        for root in &self.roots {
            builder = builder.add_root_certificate(root.clone());
        }
        builder
            .build()
            .map_err(|_| error("client_failed", "无法初始化代理客户端"))
    }
}

pub struct ConnectionClient {
    state: Mutex<ClientState>,
}
struct ClientState {
    factory: ClientFactory,
    current: Option<(String, bool, reqwest::Client)>,
}
impl ConnectionClient {
    pub fn new(factory: ClientFactory) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(ClientState {
                factory,
                current: None,
            }),
        })
    }
    pub async fn for_target(
        self: &Arc<Self>,
        url: &reqwest::Url,
        http1_only: bool,
        inner: &Arc<Inner>,
    ) -> AppResult<reqwest::Client> {
        let origin = url.origin().ascii_serialization();
        if let Some(client) = self.state.lock().cached(&origin, http1_only) {
            return Ok(client);
        }
        // Initializing the platform TLS verifier may read the OS trust store.
        // Keep that work within the existing four-slot blocking budget.
        let permit = inner
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| error("closing", "应用正在退出"))?;
        let connection = self.clone();
        inner
            .tls_jobs
            .spawn_blocking(move || {
                let _permit = permit;
                let mut state = connection.state.lock();
                if let Some(client) = state.cached(&origin, http1_only) {
                    return Ok(client);
                }
                // A downstream HTTP/1 connection serves one exchange at a time.
                // Retire the old origin's pool before opening a different origin.
                state.current.take();
                let client = state.factory.build(http1_only)?;
                state.current = Some((origin, http1_only, client.clone()));
                Ok(client)
            })
            .await
            .map_err(|_| error("worker_failed", "代理客户端初始化失败"))?
    }
}
impl ClientState {
    fn cached(&self, origin: &str, http1_only: bool) -> Option<reqwest::Client> {
        self.current
            .as_ref()
            .filter(|(key, h1, _)| key == origin && *h1 == http1_only)
            .map(|(_, _, client)| client.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn active_exchange_and_stream_cannot_be_retired() {
        let activity = Activity::new(Arc::new(Notify::new()));
        let request = activity.enter().unwrap();
        let tunnel = activity.enter().unwrap();
        assert!(activity.idle_since().is_none());
        assert!(!activity.retire_idle());
        drop(request);
        assert!(!activity.retire_idle());
        drop(tunnel);
        assert!(activity.idle_since().is_some());
        assert!(activity.retire_idle());
        assert!(activity.enter().is_none());
        assert!(!activity.retire_idle());
    }
}
