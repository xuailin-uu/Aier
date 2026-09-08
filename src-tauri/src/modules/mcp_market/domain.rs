use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub const MAX_ITEMS: usize = 200_000;
pub const MAX_COLLECTION_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_PAGES: u32 = 10_000;
pub const MAX_PAGE_SIZE: u32 = 40;

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpMarketSearchRequest {
    pub owner_id: String,
    pub category: Option<String>,
    pub q: Option<String>,
    pub page: u32,
    pub page_size: u32,
}

impl McpMarketSearchRequest {
    pub fn validate(&self) -> AppResult<()> {
        validate_owner(&self.owner_id)?;
        if self.page == 0 || !(1..=MAX_PAGE_SIZE).contains(&self.page_size) {
            return Err(invalid("页码须大于等于 1，每页数量须为 1–40"));
        }
        for value in [&self.category, &self.q].into_iter().flatten() {
            if value.len() > 256 || value.chars().any(char::is_control) {
                return Err(invalid("分类和关键词最多 256 字节，且不得包含控制字符"));
            }
        }
        Ok(())
    }

    pub fn query_params(&self) -> Vec<(String, String)> {
        let mut query = vec![
            ("page".into(), self.page.to_string()),
            ("pageSize".into(), self.page_size.to_string()),
            ("locale".into(), "zh-CN".into()),
        ];
        // An absent/empty category means all categories. Reqwest encodes values.
        if let Some(category) = self.category.as_ref().filter(|value| !value.is_empty()) {
            query.push(("category".into(), category.clone()));
        }
        if let Some(q) = self.q.as_ref().filter(|value| !value.trim().is_empty()) {
            query.push(("q".into(), q.clone()));
        }
        query
    }
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpMarketDetailRequest {
    pub owner_id: String,
    pub identifier: String,
}

impl McpMarketDetailRequest {
    pub fn validate(&self) -> AppResult<()> {
        validate_owner(&self.owner_id)?;
        if self.identifier.is_empty()
            || self.identifier.len() > 256
            || self.identifier.starts_with('-')
            || self.identifier.chars().any(char::is_control)
        {
            return Err(invalid("服务标识无效"));
        }
        Ok(())
    }
}

// Unknown market metadata may evolve independently; only these discovery fields cross IPC.
#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketItem {
    pub identifier: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub category: Option<String>,
    pub connection_type: Option<String>,
    pub rating_average: Option<f64>,
    pub install_count: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketPage {
    pub items: Vec<McpMarketItem>,
    pub categories: Vec<String>,
    pub current_page: u32,
    pub total_pages: u32,
    pub total_count: u32,
    pub page_size: u32,
}

impl McpMarketPage {
    pub fn validate(&self, request: &McpMarketSearchRequest) -> AppResult<()> {
        if self.current_page != request.page
            || self.page_size != request.page_size
            || self.items.len() > request.page_size as usize
            || self.categories.len() > 512
            || (self.total_count > 0
                && self.total_pages != self.total_count.div_ceil(self.page_size))
            || (self.total_count == 0 && self.total_pages > 1)
            || self
                .categories
                .iter()
                .any(|s| s.is_empty() || s.len() > 256 || s.chars().any(char::is_control))
            || (self.total_count > 0
                && (self.total_pages == 0 || self.current_page > self.total_pages))
            || (self.total_count == 0 && !self.items.is_empty())
            || (self.items.is_empty() && self.total_count > 0)
        {
            return Err(invalid_response());
        }
        for item in &self.items {
            validate_item(item)?;
            if let Some(category) = request.category.as_ref().filter(|value| !value.is_empty())
                && item.category.as_ref() != Some(category)
            {
                return Err(invalid_response());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketDetail {
    #[serde(flatten)]
    pub service: McpMarketItem,
    pub version: Option<String>,
    pub homepage: Option<String>,
    pub overview: Option<McpMarketOverview>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketOverview {
    pub summary: Option<String>,
    pub readme: Option<String>,
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketCollection {
    pub items: Vec<McpMarketItem>,
    pub categories: Vec<String>,
    pub source_total_count: u32,
    pub fetched_pages: u32,
}

pub fn validate_owner(owner: &str) -> AppResult<()> {
    uuid::Uuid::parse_str(owner).map_err(|_| invalid("请求所有者标识无效"))?;
    Ok(())
}

pub fn validate_item(item: &McpMarketItem) -> AppResult<()> {
    if item.identifier.is_empty()
        || item.identifier.len() > 256
        || item.identifier.starts_with('-')
        || item.identifier.chars().any(char::is_control)
        || item.name.is_empty()
        || item.name.len() > 4096
        || item.description.len() > 64 * 1024
        || item.category.as_ref().is_some_and(|s| s.len() > 256)
        || item.connection_type.as_ref().is_some_and(|s| s.len() > 256)
        || item
            .rating_average
            .is_some_and(|rating| !rating.is_finite() || !(0.0..=5.0).contains(&rating))
    {
        return Err(invalid_response());
    }
    Ok(())
}

pub fn invalid_response() -> AppErrorDto {
    AppErrorDto::new(
        "mcp_market.invalid_response",
        "市场返回的数据格式或分页信息无效",
    )
}

fn invalid(message: &str) -> AppErrorDto {
    AppErrorDto::new("mcp_market.invalid_input", message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> McpMarketSearchRequest {
        McpMarketSearchRequest {
            owner_id: uuid::Uuid::new_v4().to_string(),
            category: None,
            q: None,
            page: 1,
            page_size: 20,
        }
    }

    #[test]
    fn all_omits_category_and_preserves_literal_query_values() {
        let mut req = request();
        assert!(
            !req.query_params()
                .iter()
                .any(|(name, _)| name == "category")
        );
        req.category = Some("Health & Wellness".into());
        req.q = Some("--page=99 & calc.exe".into());
        assert!(req.validate().is_ok());
        assert!(
            req.query_params()
                .contains(&("category".into(), "Health & Wellness".into()))
        );
        assert!(
            req.query_params()
                .contains(&("q".into(), "--page=99 & calc.exe".into()))
        );
    }

    #[test]
    fn validates_limits_and_unknown_fields() {
        let mut req = request();
        for size in [0, 41, 100, u32::MAX] {
            req.page_size = size;
            assert!(req.validate().is_err());
        }
        req.page_size = MAX_PAGE_SIZE;
        assert!(req.validate().is_ok());
        req.page = 0;
        assert!(req.validate().is_err());
        assert!(
            serde_json::from_str::<McpMarketSearchRequest>(
                r#"{"ownerId":"x","page":1,"pageSize":20,"shell":"cmd"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn does_not_accept_empty_success_or_wrong_page() {
        let req = request();
        let mut page = McpMarketPage {
            items: vec![],
            categories: vec![],
            current_page: 1,
            total_pages: 2,
            total_count: 30,
            page_size: 20,
        };
        assert!(page.validate(&req).is_err());
        page.total_count = 0;
        page.total_pages = 0;
        assert!(page.validate(&req).is_ok());
        page.current_page = 2;
        assert!(page.validate(&req).is_err());
    }
    #[test]
    fn page_size_one_supports_the_real_market_page_count() {
        let mut req = request();
        req.page_size = 1;
        req.page = 96038;
        assert!(req.validate().is_ok());
        let page = McpMarketPage {
            items: vec![McpMarketItem {
                identifier: "example".into(),
                name: "Example".into(),
                description: String::new(),
                category: None,
                connection_type: None,
                rating_average: None,
                install_count: None,
            }],
            categories: vec![],
            current_page: 96038,
            total_pages: 96038,
            total_count: 96038,
            page_size: 1,
        };
        assert!(page.validate(&req).is_ok());
    }
}
