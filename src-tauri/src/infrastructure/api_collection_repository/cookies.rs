use super::*;
use cookie_store::{Cookie, CookieDomain, CookieStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAX_COOKIES: usize = 1000;
const MAX_COOKIE_BYTES: usize = 4096;
const MAX_COOKIE_ENVELOPE: usize = 32768;
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredCookie {
    schema_version: u8,
    cookie: Cookie<'static>,
}

fn cookie_id(collection: &str, cookie: &Cookie<'_>) -> String {
    let mut hash = Sha256::new();
    for value in [
        collection,
        cookie.domain.as_cow().as_deref().unwrap_or(""),
        cookie.path.as_ref(),
        cookie.name(),
    ] {
        hash.update(value.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

fn insert_cookie(store: &mut CookieStore, raw: &str, url: &reqwest::Url) {
    if raw.len() > MAX_COOKIE_BYTES || raw.chars().any(char::is_control) {
        return;
    }
    let Ok(mut cookie) = Cookie::parse(raw.to_owned(), url).map(Cookie::into_owned) else {
        return;
    };
    if let CookieDomain::Suffix(domain) = &cookie.domain
        && psl::suffix_str(domain).is_some_and(|suffix| suffix == domain)
    {
        if Some(domain.as_str()) != url.host_str() {
            return;
        }
        cookie.domain = CookieDomain::HostOnly(domain.clone());
    }
    if !cookie.domain.matches(url) {
        return;
    }
    if url.scheme() != "https"
        && (cookie.secure().unwrap_or(false)
            || store.iter_unexpired().any(|old| {
                old.secure().unwrap_or(false)
                    && old.name() == cookie.name()
                    && old.domain.matches(url)
            }))
    {
        return;
    }
    let secure = cookie.secure().unwrap_or(false) && url.scheme() == "https";
    if cookie.name().starts_with("__Secure-") && !secure {
        return;
    }
    if cookie.name().starts_with("__Host-")
        && (!secure || cookie.domain().is_some() || cookie.path() != Some("/"))
    {
        return;
    }
    if !cookie.is_expired()
        && !store.contains_any(
            cookie.domain.as_cow().as_deref().unwrap_or(""),
            cookie.path.as_ref(),
            cookie.name(),
        )
        && store.iter_unexpired().count() >= MAX_COOKIES
    {
        let oldest = store
            .iter_unexpired()
            .min_by_key(|item| {
                (
                    item.domain.as_cow().map(std::borrow::Cow::into_owned),
                    item.path.as_ref().to_owned(),
                    item.name().to_owned(),
                )
            })
            .map(|item| {
                (
                    item.domain
                        .as_cow()
                        .map(std::borrow::Cow::into_owned)
                        .unwrap_or_default(),
                    item.path.as_ref().to_owned(),
                    item.name().to_owned(),
                )
            });
        if let Some((domain, path, name)) = oldest {
            store.remove(&domain, &path, &name);
        }
    }
    let _ = store.insert(cookie, url);
}

impl ApiCollectionRepository {
    async fn cookie_store(&self, collection: &str) -> AppResult<CookieStore> {
        let rows=sqlx::query("SELECT protected_payload FROM api_collection_cookies WHERE collection_id=? ORDER BY updated_at,id LIMIT 1000")
            .bind(collection).fetch_all(self.pool()?).await.map_err(storage)?;
        let mut cookies = Vec::with_capacity(rows.len());
        for row in rows {
            let stored: StoredCookie = self
                .unprotect_record(
                    row.try_get("protected_payload").map_err(storage)?,
                    MAX_COOKIE_ENVELOPE,
                )
                .await?;
            if stored.schema_version != 1
                || stored.cookie.to_string().len() > MAX_COOKIE_BYTES + 512
            {
                return Err(error("invalid_data", "Cookie 记录无效"));
            }
            cookies.push(Ok::<_, crate::error::AppErrorDto>(stored.cookie));
        }
        CookieStore::from_cookies(cookies, false)
    }

    pub(crate) async fn request_cookies(
        &self,
        collection: &str,
        url: &reqwest::Url,
    ) -> AppResult<Option<String>> {
        let _operation = self.admit()?;
        validate_id(collection)?;
        let store = self.cookie_store(collection).await?;
        let mut cookies = store.matches(url);
        cookies.sort_by(|a, b| {
            b.path
                .as_ref()
                .len()
                .cmp(&a.path.as_ref().len())
                .then_with(|| a.name().cmp(b.name()))
        });
        let mut value = String::new();
        for cookie in cookies {
            let extra = cookie.name().len() + cookie.value().len() + 3;
            if value.len() + extra > 24 * 1024 {
                return Err(error(
                    "cookie_header_limit",
                    "匹配 Cookie 超过请求头预算，请清空集合 Cookie 或关闭自动使用 Cookie",
                ));
            }
            if !value.is_empty() {
                value.push_str("; ");
            }
            value.push_str(cookie.name());
            value.push('=');
            value.push_str(cookie.value());
        }
        Ok((!value.is_empty()).then_some(value))
    }

    pub(crate) async fn store_cookies(
        &self,
        collection: &str,
        url: &reqwest::Url,
        values: Vec<String>,
    ) -> AppResult<()> {
        if values.is_empty() {
            return Ok(());
        }
        let _operation = self.finalizer_permit().await?;
        validate_id(collection)?;
        if values.len() > 128 || values.iter().map(String::len).sum::<usize>() > 32768 {
            return Err(error("cookie_limit", "响应 Cookie 超过请求头预算"));
        }
        let _mutation = self.mutations.lock().await;
        let mut store = self.cookie_store(collection).await?;
        for raw in values {
            insert_cookie(&mut store, &raw, url);
        }
        let mut records = Vec::new();
        for cookie in store.iter_unexpired().take(MAX_COOKIES) {
            let id = cookie_id(collection, cookie);
            let bytes = self
                .protect_record(
                    StoredCookie {
                        schema_version: 1,
                        cookie: cookie.clone(),
                    },
                    MAX_COOKIE_ENVELOPE - 4096,
                    MAX_COOKIE_ENVELOPE,
                )
                .await?;
            records.push((id, bytes));
        }
        let mut tx = self.pool()?.begin().await.map_err(storage)?;
        sqlx::query("DELETE FROM api_collection_cookies WHERE collection_id=?")
            .bind(collection)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        sqlx::query("DELETE FROM api_collection_cookies WHERE id IN (SELECT id FROM api_collection_cookies ORDER BY updated_at DESC,id DESC LIMIT -1 OFFSET ?)")
            .bind((MAX_COOKIES-records.len()) as i64).execute(&mut *tx).await.map_err(storage)?;
        let now = chrono::Utc::now().to_rfc3339();
        for (id, bytes) in records {
            sqlx::query("INSERT INTO api_collection_cookies(id,collection_id,updated_at,schema_version,protected_payload) VALUES(?,?,?,1,?)")
                .bind(id).bind(collection).bind(&now).bind(bytes).execute(&mut *tx).await.map_err(storage)?;
        }
        tx.commit().await.map_err(storage)?;
        Ok(())
    }

    pub async fn clear_cookies(&self, collection: String) -> AppResult<()> {
        let _operation = self.admit()?;
        validate_id(&collection)?;
        if self.node(&collection).await?.kind != CollectionNodeKind::Collection {
            return Err(error("invalid_parent", "请选择集合清空 Cookie"));
        }
        let _mutation = self
            .mutations
            .try_lock()
            .map_err(|_| error("busy", "集合存储正在更新，请稍后重试"))?;
        sqlx::query("DELETE FROM api_collection_cookies WHERE collection_id=?")
            .bind(collection)
            .execute(self.pool()?)
            .await
            .map_err(storage)?;
        Ok(())
    }
}
