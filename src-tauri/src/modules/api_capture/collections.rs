//! Private routing lease shared with collection HTTP/WS. No WebView endpoint,
//! proxy credentials, certificate key or injectable correlation header is used.
use super::{
    CaptureService, Inner, certificate::Authority, domain::CollectionCaptureSource, system_proxy,
};
use crate::{error::AppResult, modules::api_collections::domain::error};
use std::{net::SocketAddr, sync::Arc};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(super) struct SessionRoute {
    pub address: SocketAddr,
    pub authority: Option<Arc<Authority>>,
    pub upstream: system_proxy::Upstream,
    pub cancel: CancellationToken,
    pub system_proxy: bool,
}

pub(super) struct FollowInfo {
    pub source: CollectionCaptureSource,
    pub verify_ssl: bool,
    pub tunnel_only: bool,
    pub redactor: Option<Arc<aho_corasick::AhoCorasick>>,
    pub authority: Option<Arc<Authority>>,
}

#[derive(Clone)]
pub(crate) struct CollectionRoute {
    pub proxy: Option<reqwest::Url>,
    pub cancel: CancellationToken,
    pub ca: Option<rustls::pki_types::CertificateDer<'static>>,
    follow: Option<(Arc<Inner>, Arc<FollowInfo>)>,
}

pub(crate) struct FollowRegistration {
    inner: Arc<Inner>,
    peer: SocketAddr,
    info: Arc<FollowInfo>,
}
impl Drop for FollowRegistration {
    fn drop(&mut self) {
        let mut entries = self.inner.follows.lock();
        if entries
            .get(&self.peer)
            .is_some_and(|entry| Arc::ptr_eq(entry, &self.info))
        {
            entries.remove(&self.peer);
        }
    }
}
impl CollectionRoute {
    pub fn following(&self) -> bool {
        self.follow.is_some()
    }
    pub fn register(&self, peer: SocketAddr) -> AppResult<Option<FollowRegistration>> {
        let Some((inner, info)) = &self.follow else {
            return Ok(None);
        };
        // Four HTTP plus four WS handshakes; entries live until their actual
        // connection destructor. A bound ephemeral port cannot be spoofed.
        let mut entries = inner.follows.lock();
        if self.cancel.is_cancelled() || !inner.store.lock().status.running {
            return Err(error("capture_stopped", "调试捕获已停止，请重新启动捕获"));
        }
        if inner.store.lock().status.paused {
            return Err(error("capture_paused", "调试捕获已暂停，请先恢复捕获"));
        }
        if entries.len() >= 8 || entries.contains_key(&peer) {
            return Err(error("capture_busy", "跟随调试连接已达上限"));
        }
        entries.insert(peer, info.clone());
        Ok(Some(FollowRegistration {
            inner: inner.clone(),
            peer,
            info: info.clone(),
        }))
    }
}

impl CaptureService {
    #[cfg(test)]
    pub(crate) fn collection_fixture_blocking(&self) -> Arc<tokio::sync::Semaphore> {
        self.inner.blocking.clone()
    }

    /// Isolated listener with an in-memory CA and upstream; never reads/writes
    /// Windows proxy settings or installs a certificate in the test process.
    #[cfg(test)]
    pub(crate) async fn collection_fixture(
        path: &std::path::Path,
        upstream: Option<String>,
        bypass: &str,
        root: Option<reqwest::Certificate>,
    ) -> Self {
        let service = Self::new(
            path,
            crate::tasks::TaskRegistry::default(),
            Arc::new(tokio::sync::Semaphore::new(4)),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let authority = Arc::new(Authority::generate().unwrap());
        let upstream = system_proxy::Upstream::from_settings(
            &system_proxy::Settings {
                flags: if upstream.is_some() { 3 } else { 1 },
                server: upstream.unwrap_or_default(),
                bypass: bypass.into(),
                pac: String::new(),
            },
            address,
        )
        .unwrap();
        let mut client = super::connection::ClientFactory::new(upstream.clone());
        if let Some(root) = root {
            client = client.with_root(root);
        }
        let registration = service.tasks.register("capture-test", "capture-listener");
        let cancel = registration.cancellation.clone();
        let route = SessionRoute {
            address,
            authority: Some(authority),
            upstream: upstream.clone(),
            cancel: cancel.clone(),
            system_proxy: true,
        };
        {
            let mut store = service.inner.store.lock();
            store.status.running = true;
            store.status.address = address.to_string();
        }
        let inner = service.inner.clone();
        let stopped = cancel.clone();
        let task = tokio::spawn(async move {
            super::proxy::run(listener, client, None, upstream, inner.clone(), stopped).await;
            inner.store.lock().status.running = false;
            Ok(())
        });
        *service.running.lock().await = Some(super::Running {
            task,
            cancel,
            task_id: registration.id,
            route,
        });
        service
    }

    #[cfg(test)]
    pub(crate) fn collection_fixture_connections(&self) -> usize {
        self.inner.follows.lock().len()
    }

    pub(crate) async fn collection_route(
        &self,
        url: &reqwest::Url,
        follow: bool,
        source: CollectionCaptureSource,
        verify_ssl: bool,
        tunnel_only: bool,
        redactor: Option<Arc<aho_corasick::AhoCorasick>>,
    ) -> AppResult<CollectionRoute> {
        let running = self.running.lock().await;
        let session = running
            .as_ref()
            .filter(|run| !run.task.is_finished() && !run.cancel.is_cancelled())
            .map(|run| run.route.clone());
        let status = self.status();
        if follow {
            let session =
                session.ok_or_else(|| error("capture_stopped", "请先在调试页面启动捕获"))?;
            if status.paused {
                return Err(error("capture_paused", "调试捕获已暂停，请先恢复捕获"));
            }
            if url.scheme() == "https" && session.authority.is_none() {
                return Err(error(
                    "capture_certificate_required",
                    "本机调试证书不可用，请先在调试设置中创建证书",
                ));
            }
            let mut address = session.address;
            // A listener may bind a LAN adapter. A local client must still bind
            // the same adapter for peer attribution and capture admission.
            if address.ip().is_unspecified() {
                address.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
            }
            let proxy = reqwest::Url::parse(&format!("http://{address}"))
                .map_err(|_| error("capture_unavailable", "调试代理地址无效"))?;
            let ca = session
                .authority
                .as_ref()
                .map(|ca| rustls::pki_types::CertificateDer::from(ca.der.clone()));
            let info = Arc::new(FollowInfo {
                source,
                verify_ssl,
                tunnel_only,
                redactor,
                authority: session.authority,
            });
            return Ok(CollectionRoute {
                proxy: Some(proxy),
                cancel: session.cancel,
                ca,
                follow: Some((self.inner.clone(), info)),
            });
        }
        // During our global lease, use its original upstream. Otherwise read
        // current settings and preserve changes made by the user/another app.
        let upstream =
            if let Some(session) = session.as_ref().filter(|session| session.system_proxy) {
                session.upstream.clone()
            } else {
                let address = session.map(|s| s.address);
                self.blocking(move || system_proxy::read_upstream(address))
                    .await?
            };
        let proxy = upstream
            .endpoint(url.scheme(), url.host_str().unwrap_or(""))
            .map(reqwest::Url::parse)
            .transpose()
            .map_err(|_| error("proxy_upstream_invalid", "现有系统代理地址无效"))?;
        Ok(CollectionRoute {
            proxy,
            cancel: CancellationToken::new(),
            ca: None,
            follow: None,
        })
    }
}
