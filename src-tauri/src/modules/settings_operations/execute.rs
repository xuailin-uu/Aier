use super::*;
use crate::modules::{
    ai::{AiService, service::MAX_CONCURRENT_MODEL_TESTS},
    cloud_documents::service::CloudDocumentService,
    mcp_plugins::McpPluginService,
    parser_engines::ParserEngineService,
    translation::TranslationService,
    vector_databases::VectorDatabaseService,
    web_search::WebSearchService,
};
use crate::tasks::TaskRegistry;
use futures::{StreamExt, stream};
use std::collections::HashSet;
use std::future::Future;
use tokio::sync::Semaphore;

pub(super) struct Services {
    ai: Arc<AiService>,
    search: Arc<WebSearchService>,
    translation: Arc<TranslationService>,
    vector: Arc<VectorDatabaseService>,
    mcp: McpPluginService,
    parser: Arc<ParserEngineService>,
    cloud: CloudDocumentService,
    tasks: TaskRegistry,
    slots: Arc<Semaphore>,
}

impl From<&AppState> for Services {
    fn from(state: &AppState) -> Self {
        Self {
            ai: state.ai.clone(),
            search: state.web_search.clone(),
            translation: state.translation.clone(),
            vector: state.vector_databases.clone(),
            mcp: state.mcp_plugins.clone(),
            parser: state.parser_engines.clone(),
            cloud: state.cloud_documents.clone(),
            tasks: state.tasks.clone(),
            slots: state.blocking_slots.clone(),
        }
    }
}

async fn probe<T>(
    cancel: &CancellationToken,
    work: impl Future<Output = AppResult<T>>,
) -> AppResult<T> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(cancelled()),
        value = work => value,
    }
}

impl Services {
    pub(super) async fn execute(
        self,
        request: SettingsOperationRequest,
        receipt: Arc<Receipt>,
    ) -> AppResult<SettingsOperationResult> {
        use SettingsOperationProgress as Progress;
        use SettingsOperationRequest as Action;
        use SettingsOperationResult as Result;
        let token = receipt.cancellation.clone();
        if token.is_cancelled() {
            return Err(cancelled());
        }
        // Pure probes are cancellation safe. Writers, process owners and
        // OAuth callback listeners must drain in their own service first.
        Ok(match request {
            Action::ModelBatch(targets) => {
                run_batch(&self.ai, targets, &receipt).await?;
                Result::ModelBatch
            }
            Action::ModelTest(request) => {
                Result::ModelTest(probe(&token, self.ai.test_model(request)).await?)
            }
            Action::ProviderProbe(request) => {
                Result::ProviderProbe(probe(&token, self.ai.probe_provider(request)).await?)
            }
            Action::ProviderLogin(request) => {
                let provider = self
                    .ai
                    .authorize_provider_with_device(request, &self.tasks, self.slots, move |code| {
                        receipt.progress(Progress::DeviceCode(code));
                        Ok(())
                    })
                    .await?;
                Result::ProviderLogin(provider.id)
            }
            Action::McpInstall(request) => {
                Result::McpInstall(self.mcp.install(request).await?.summary.id)
            }
            Action::McpTest(request) => {
                Result::McpTest(Box::new(self.mcp.test_connection(request).await?))
            }
            Action::McpLogin(request) => {
                let plugin = self
                    .mcp
                    .authorize(
                        request,
                        Some(Box::new(move |link| {
                            if receipt.cancellation.is_cancelled() {
                                return false;
                            }
                            receipt.progress(Progress::LoginLink(link));
                            true
                        })),
                    )
                    .await?;
                Result::McpLogin(plugin.summary.id)
            }
            Action::MarkitdownTest(request) => {
                Result::MarkitdownTest(self.parser.test_markitdown(request).await?)
            }
            Action::MarkitdownInstall(request) => Result::MarkitdownInstall(
                self.parser
                    .install_and_test_markitdown(request, &token)
                    .await?,
            ),
            Action::MarkitdownSamples(request) => {
                Result::MarkitdownSamples(self.parser.run_markitdown_samples(request).await?)
            }
            Action::MineruTest(request) => {
                Result::MineruTest(self.parser.test_mineru(request).await?)
            }
            Action::MineruSample(request) => Result::MineruSample(Box::new(
                self.parser
                    .test_mineru_sample(request, &token, move |event| {
                        receipt.progress(Progress::Mineru(event))
                    })
                    .await?,
            )),
            Action::SearchTest(request) => {
                Result::SearchTest(probe(&token, self.search.test_provider(request)).await?)
            }
            Action::FirecrawlTest(request) => {
                Result::FirecrawlTest(probe(&token, self.search.test_firecrawl(request)).await?)
            }
            Action::TranslationTest(request) => Result::TranslationTest(
                probe(&token, self.translation.test_provider(request)).await?,
            ),
            Action::VectorTest(request) => {
                Result::VectorTest(probe(&token, self.vector.test_connection(*request)).await?)
            }
            Action::SyncTest(request) => {
                self.cloud.test_sync_connection(*request).await?;
                Result::SyncTest
            }
            Action::CloudBatch(batch) => {
                let action = batch.request.action.clone();
                let report = self
                    .cloud
                    .batch_in_library(batch.library_id, batch.request)
                    .await?;
                Result::CloudBatch(HostedCloudBatchResult { action, report })
            }
            Action::CloudUpload(upload) => {
                let report = self
                    .cloud
                    .upload_in_library(Some(upload.library_id), upload.request, move |frame| {
                        receipt.upload(frame);
                        Ok(())
                    })
                    .await?;
                Result::CloudUpload(report.map(Box::new))
            }
            Action::CloudSync => Result::CloudSync(
                self.cloud
                    .sync_documents_with_progress(Some(Arc::new(move |event| {
                        receipt.progress(Progress::Cloud(event));
                        Ok(())
                    })))
                    .await?,
            ),
        })
    }
}

fn valid_batch<'a>(
    targets: &[SettingsModelTarget],
    available: impl Iterator<Item = &'a str>,
) -> bool {
    // Bound per-probe entries by the actual model pool, without adding a
    // second model count limit or silently truncating the requested batch.
    let mut ids: HashSet<_> = available.collect();
    !targets.is_empty() && targets.iter().all(|target| ids.remove(target.id.as_str()))
}

async fn run_batch(
    ai: &AiService,
    targets: Vec<SettingsModelTarget>,
    receipt: &Receipt,
) -> AppResult<()> {
    let cancel = &receipt.cancellation;
    if !valid_batch(
        &targets,
        probe(cancel, ai.list_models())
            .await?
            .iter()
            .map(|model| model.id.as_str()),
    ) {
        return Err(AppErrorDto::new(
            "settings.model_batch_invalid",
            "测试范围已变化，请刷新模型列表",
        ));
    }
    receipt
        .update(|value| value.model_ids = targets.iter().map(|target| target.id.clone()).collect());
    let mut pending = stream::iter(targets)
        .map(|target| async move {
            let request = AiModelIdRequest {
                model_id: target.id.clone(),
            };
            receipt.update(|value| value.testing.push(target.id.clone()));
            let result = ai
                .test_model_at_version(
                    request,
                    Some((&target.model_version, &target.provider_version)),
                )
                .await;
            SettingsModelOutcome {
                id: target.id,
                failure: result.err().map(|error| error.message),
            }
        })
        .buffer_unordered(MAX_CONCURRENT_MODEL_TESTS);
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(cancelled()),
            output = pending.next() => match output {
                Some(output) => receipt.update(|value| {
                    value.testing.retain(|id| id != &output.id);
                    value.models.push(output);
                }),
                None => return Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_pool_cannot_be_replayed_inside_a_batch() {
        let target = |id: &str| SettingsModelTarget {
            id: id.into(),
            model_version: "a".into(),
            provider_version: "b".into(),
        };
        assert!(!valid_batch(&[], ["a"].into_iter()));
        assert!(!valid_batch(&[target("b")], ["a"].into_iter()));
        assert!(!valid_batch(
            &[target("a"), target("a")],
            ["a", "b"].into_iter()
        ));
        assert!(valid_batch(
            &[target("b"), target("a")],
            ["a", "b"].into_iter()
        ));
    }
}
