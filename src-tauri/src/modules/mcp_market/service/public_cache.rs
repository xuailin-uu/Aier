use super::*;
use base64::Engine;
use sha2::{Digest, Sha256};

fn allowed(url: &str) -> bool {
    url.len() <= 2048
        && reqwest::Url::parse(url).is_ok_and(|u| {
            u.scheme() == "https"
                && u.port().is_none()
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
                && matches!(
                    u.host_str(),
                    Some(
                        "market.lobehub.com"
                            | "registry.npmmirror.com"
                            | "cdn.jsdelivr.net"
                            | "raw.githubusercontent.com"
                            | "avatars.githubusercontent.com"
                            | "lobehub.com"
                            | "unpkg.com"
                            | "assets.lobehub.com"
                    )
                )
        })
}

fn as_image(bytes: &[u8]) -> Option<String> {
    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "jpeg"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else {
        return None;
    };
    let size = imagesize::blob_size(bytes).ok()?;
    if size.width > 512 || size.height > 512 {
        return None;
    }
    Some(format!(
        "data:image/{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

async fn download(url: String) -> Option<Vec<u8>> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(6))
        .build()
        .ok()?;
    let mut response = client.get(url).send().await.ok()?.error_for_status().ok()?;
    if !response.status().is_success() || response.content_length().is_some_and(|len| len > 262144)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > 262144 {
            return None;
        }
        bytes.extend(chunk);
    }
    Some(bytes)
}

impl McpMarketService {
    pub(super) fn remember_icons(&self, page: &McpMarketPage) {
        let mut icons = self.inner.icons.lock();
        if icons.len() + page.items.len() > 160 {
            icons.clear();
        }
        for item in &page.items {
            if let Some(url) = item.icon.as_ref().filter(|url| allowed(url)) {
                icons.insert(item.identifier.clone(), url.clone());
            } else {
                icons.remove(&item.identifier);
            }
        }
    }
    pub async fn cached_page(&self) -> AppResult<Option<(McpMarketPage, u32)>> {
        let operation = self.start(&uuid::Uuid::new_v4().to_string())?;
        let result = self
            .category_cache_io(&operation.cancellation, |cache| Ok(cache.load_public()))
            .await;
        if let Ok(Some((page, _))) = &result {
            self.remember_icons(page);
        }
        operation.finish(result)
    }
    pub async fn icon(&self, owner: String, identifier: String) -> AppResult<Option<String>> {
        let Some(url) = self.inner.icons.lock().get(&identifier).cloned() else {
            return Ok(None);
        };
        let Ok(_slot) = self.inner.icon_slots.try_acquire() else {
            return Ok(None);
        };
        let operation = self.start(&owner)?;
        let token = &operation.cancellation;
        let result=async{
            let key:[u8;32]=Sha256::digest(url.as_bytes()).into();
            if let Some(image)=self.category_cache_io(token,move|cache|Ok(cache.read_icon(&key).and_then(|bytes|as_image(&bytes)))).await?{return Ok(Some(image));}
            let bytes=tokio::select!{_=token.cancelled()=>return Err(cancelled()),bytes=download(url)=>bytes};
            let Some(bytes)=bytes else{return Ok(None)};
            let Some(image)=as_image(&bytes) else{return Ok(None)};
            self.category_cache_io(token,move|cache|{cache.save_icon(&key,&bytes);Ok(())}).await?;
            Ok(Some(image))
        }.await;
        operation.finish(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_untrusted_icons() {
        assert!(allowed(
            "https://raw.githubusercontent.com/example/icon.png"
        ));
        for url in [
            "http://market.lobehub.com",
            "https://localhost",
            "https://market.lobehub.com.evil.com",
            "https://market.lobehub.com/?token=x",
            "https://user@lobehub.com",
        ] {
            assert!(!allowed(url));
        }
        assert!(as_image(b"<svg/>").is_none());
    }
}
