use super::*;

#[derive(Default)]
pub(super) struct CategoryCountCache {
    complete: Option<McpMarketCategoryCounts>,
    partial: HashMap<String, u32>,
}

impl McpMarketService {
    pub async fn category_counts(
        &self,
        request: McpMarketCategoryCountsRequest,
    ) -> AppResult<McpMarketCategoryCounts> {
        request.validate()?;
        let operation = self.start(&request.owner_id)?;
        let deadline =
            InteractiveDeadline::with_timeout(&operation.cancellation, Duration::from_secs(120));
        let cancellation = &deadline.cancellation;
        let mut completed = 0;
        let category_total = request.categories.len();
        let result = async {
            let mut cache = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(cancelled()),
                guard = self.inner.category_counts.lock() => guard,
            };
            if let Some(cached) = &cache.complete {
                return Ok(cached.clone());
            }
            match self.category_cache_io(cancellation, |repository| repository.load()).await {
                Ok(Some(cached)) => {
                    cache.complete = Some(cached.clone());
                    return Ok(cached);
                }
                Ok(None) => {}
                Err(error) if error.code == "mcp_market.cache_unavailable" => {
                    tracing::warn!(target: "mcp_market::performance", stage = "category_cache_read", request_id = %error.request_id, "MCP category cache read failed");
                }
                Err(error) => return Err(error),
            }
            // Keep successful reads across retries without publishing a partial disk snapshot.
            let current = request.categories.iter().collect::<HashSet<_>>();
            cache.partial.retain(|category, _| current.contains(category));
            completed = cache.partial.len();
            for category in &request.categories {
                if cancellation.is_cancelled() {
                    return Err(cancelled());
                }
                if cache.partial.contains_key(category) {
                    continue;
                }
                let page = self
                    .page(
                        &McpMarketSearchRequest {
                            owner_id: request.owner_id.clone(),
                            category: Some(category.clone()),
                            q: None,
                            page: 1,
                            page_size: 1,
                            sort: Some(McpMarketSort::InstallCount),
                            order: Some(McpMarketSortOrder::Desc),
                        },
                        cancellation,
                    )
                    .await?;
                cache.partial.insert(category.clone(), page.total_count);
                completed += 1;
            }
            let counts = std::mem::take(&mut cache.partial);
            let data = McpMarketCategoryCounts {
                source_total_count: request.source_total_count,
                counts: request.categories.into_iter().filter_map(|category| {
                    counts.get(&category).map(|&count| McpMarketCategoryCount { category, count })
                }).collect(),
            };
            cache.complete = Some(data.clone());
            let stored = data.clone();
            match self.category_cache_io(cancellation, move |repository| repository.save(stored)).await {
                Err(error) if error.code == "mcp_market.cache_unavailable" => {
                    tracing::warn!(target: "mcp_market::performance", stage = "category_cache_write", request_id = %error.request_id, "MCP category cache write failed");
                }
                result => result?,
            }
            Ok(data)
        }
        .await;
        let result = deadline.finish(&operation.cancellation, result);
        tracing::info!(target: "mcp_market::performance", owner_id = %request.owner_id, completed, category_total,
            error_code = result.as_ref().err().map(|error| error.code.as_str()), "MCP market category counts finished");
        operation.finish(result)
    }

    pub(super) async fn category_cache_io<T: Send + 'static>(
        &self,
        cancellation: &CancellationToken,
        action: impl FnOnce(McpMarketCacheRepository) -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let permit = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(cancelled()),
            permit = self.inner.blocking_slots.clone().acquire_owned() => permit.map_err(|_| cancelled())?,
        };
        let repository = self.inner.category_cache.clone();
        let token = cancellation.clone();
        // Keep the permit and await completion even on cancellation; no detached file writes.
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if token.is_cancelled() {
                return Err(cancelled());
            }
            action(repository)
        })
        .await
        .map_err(|_| AppErrorDto::new("mcp_market.cache_unavailable", "分类缓存处理失败"))?;
        if cancellation.is_cancelled() {
            return Err(cancelled());
        }
        result
    }
}
