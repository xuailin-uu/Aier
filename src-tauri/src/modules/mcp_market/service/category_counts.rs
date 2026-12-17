use super::*;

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
        let result = async {
            // A second view waits for the first cache fill; it must not issue the same 65 queries.
            let _guard = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(cancelled()),
                guard = self.inner.category_counts_lock.lock() => guard,
            };
            if let Some(cached) = self
                .category_cache_io(cancellation, |repository| repository.load())
                .await?
            {
                // Approximate counts intentionally survive changes to totals and category metadata.
                return Ok(cached);
            }
            let mut counts = Vec::with_capacity(request.categories.len());
            for category in &request.categories {
                if cancellation.is_cancelled() {
                    return Err(cancelled());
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
                counts.push(McpMarketCategoryCount {
                    category: category.clone(),
                    count: page.total_count,
                });
            }
            let data = McpMarketCategoryCounts {
                source_total_count: request.source_total_count,
                counts,
            };
            let stored = data.clone();
            self.category_cache_io(cancellation, move |repository| repository.save(stored))
                .await?;
            Ok(data)
        }
        .await;
        let result = deadline.finish(&operation.cancellation, result);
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
