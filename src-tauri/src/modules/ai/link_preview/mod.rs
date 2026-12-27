//! A hover reads only a public page's metadata. No browser session, web search,
//! external scraping service, conversation content or persistent URL history.
mod html;
mod transport;

use crate::{
    error::{AppErrorDto, AppResult},
    tasks::{TaskRegistry, TaskState},
};
use parking_lot::Mutex;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

#[derive(serde::Serialize, specta::Type, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct MessageLinkPreview {
    title: Option<String>,
    description: Option<String>,
    pub(crate) image_data_url: Option<String>,
    icon_data_url: Option<String>,
}

#[derive(Default)]
pub struct LinkPreviews {
    active: Mutex<HashMap<String, CancellationToken>>,
    tracker: TaskTracker,
}

struct Registration<'a> {
    owner: &'a LinkPreviews,
    tasks: &'a TaskRegistry,
    key: String,
    task_id: String,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.owner.active.lock().remove(&self.key);
        self.tasks.remove(&self.task_id);
    }
}

fn unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "ai.link_preview_unavailable",
        "未能读取网页预览，仍可打开原链接",
    )
}

impl LinkPreviews {
    // The tray uses the same pinned public HTTPS hops and bounded icon decode as
    // a hover. No browser session, cookies, conversation or other host metadata.
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) async fn tray_icon(
        &self,
        raw: &str,
        slots: Arc<Semaphore>,
    ) -> Option<image::RgbaImage> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let url = reqwest::Url::parse(raw).ok()?;
        if url.scheme() != "https" || self.tracker.is_closed() {
            return None;
        }
        let data = transport::image(Some(url), true, slots.clone(), &self.tracker).await?;
        let permit = slots.acquire_owned().await.ok()?;
        let token = self.tracker.token();
        tokio::task::spawn_blocking(move || {
            let _resources = (permit, token);
            let bytes = STANDARD.decode(data.split_once(',')?.1).ok()?;
            let icon = image::load_from_memory(&bytes).ok()?;
            Some(
                icon.resize(36, 36, image::imageops::FilterType::Triangle)
                    .into_rgba8(),
            )
        })
        .await
        .ok()?
    }

    pub fn cancel(&self, key: &str) {
        if let Some(cancel) = self.active.lock().get(key) {
            cancel.cancel();
        }
    }

    pub fn shutdown(&self) {
        let active = self.active.lock();
        self.tracker.close();
        for token in active.values() {
            token.cancel();
        }
    }

    pub async fn wait_for_shutdown(&self) {
        self.tracker.wait().await;
    }

    pub async fn preview(
        &self,
        tasks: &TaskRegistry,
        slots: Arc<Semaphore>,
        key: String,
        raw: String,
    ) -> AppResult<MessageLinkPreview> {
        self.load_registered(tasks, slots, key, raw, false).await
    }

    pub(crate) async fn load_registered(
        &self,
        tasks: &TaskRegistry,
        slots: Arc<Semaphore>,
        key: String,
        raw: String,
        image_only: bool,
    ) -> AppResult<MessageLinkPreview> {
        let mut url = super::message_links::validate_link(&raw)?;
        if image_only && url.scheme() != "https" {
            return Err(unavailable());
        }
        url.set_fragment(None);
        if uuid::Uuid::parse_str(&key).is_err()
            || !transport::allowed(&url)
            || url.query_pairs().any(|(key, _)| {
                matches!(
                    key.to_ascii_lowercase().as_str(),
                    "token"
                        | "access_token"
                        | "auth"
                        | "authorization"
                        | "api_key"
                        | "apikey"
                        | "password"
                        | "signature"
                        | "x-amz-signature"
                        | "sig"
                        | "code"
                        | "ticket"
                )
            })
        {
            return Err(unavailable());
        }
        let (_tracked, task) = {
            let mut active = self.active.lock();
            // Allow concurrent source icon and hover preview loads; blocking CPU work is bounded by `slots`.
            if self.tracker.is_closed() || active.contains_key(&key) {
                return Err(unavailable());
            }
            let task = tasks.register("main", "ai_link_preview");
            active.insert(key.clone(), task.cancellation.clone());
            (self.tracker.token(), task)
        };
        let _guard = Registration {
            owner: self,
            tasks,
            key,
            task_id: task.id.clone(),
        };
        tasks.set_state(&task.id, TaskState::Running);
        let result = tokio::select! {
            biased;
            _ = task.cancellation.cancelled() => None,
            result = async {
                if !image_only { return self.load(url, slots).await; }
                let image = transport::attachment_image(url, slots, &self.tracker).await?;
                Some(MessageLinkPreview { image_data_url: Some(image), ..Default::default() })
            } => result,
        };
        tasks.set_state(
            &task.id,
            if task.cancellation.is_cancelled() {
                TaskState::Cancelled
            } else if result.is_some() {
                TaskState::Completed
            } else {
                TaskState::Failed
            },
        );
        result.ok_or_else(unavailable)
    }

    async fn load(&self, url: reqwest::Url, slots: Arc<Semaphore>) -> Option<MessageLinkPreview> {
        let (page, bytes) = tokio::time::timeout(Duration::from_secs(6), transport::head(url))
            .await
            .ok()??;
        let permit = tokio::time::timeout(Duration::from_secs(6), slots.clone().acquire_owned())
            .await
            .ok()?
            .ok()?;
        let token = self.tracker.token();
        let meta = tokio::task::spawn_blocking(move || {
            let _resources = (permit, token);
            html::parse(&bytes, &page)
        })
        .await
        .ok()?;
        let (image_data_url, icon_data_url) = tokio::join!(
            transport::image(meta.image, false, slots.clone(), &self.tracker),
            transport::image(meta.icon, true, slots, &self.tracker)
        );
        Some(MessageLinkPreview {
            title: meta.title,
            description: meta.description,
            image_data_url,
            icon_data_url,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejects_secrets_and_stops_admitting_after_shutdown() {
        let service = LinkPreviews::default();
        let tasks = TaskRegistry::default();
        let slots = Arc::new(Semaphore::new(1));
        let id = uuid::Uuid::new_v4().to_string();
        for link in [
            "http://localhost/",
            "https://example.org/?access_token=secret",
        ] {
            assert!(
                service
                    .preview(&tasks, slots.clone(), id.clone(), link.into())
                    .await
                    .is_err()
            );
        }
        let token = CancellationToken::new();
        service.active.lock().insert(id.clone(), token.clone());
        service.cancel(&id);
        assert!(token.is_cancelled());
        service.shutdown();
        service.wait_for_shutdown().await;
        assert!(
            service
                .preview(&tasks, slots, id, "https://example.org/".into())
                .await
                .is_err()
        );
        assert!(tasks.active_counts().is_empty());
    }
}
