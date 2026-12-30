use super::settings::{
    KnowledgeSettings, KnowledgeSettingsPatch, KnowledgeStorageSettings,
    SaveKnowledgeSettingsRequest, settings_error,
};
use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::error::{AppErrorDto, ResultExt};
use crate::infrastructure::ai_repository::AiRepository;
use crate::infrastructure::knowledge_repository::KnowledgeRepository;
use crate::infrastructure::vector_database_repository::VectorDatabaseRepository;
use crate::modules::ai::domain::AiModelPurpose;
use crate::modules::vector_databases::domain::VectorDatabaseTestStatus;
use std::sync::Arc;
use tokio::sync::Semaphore;

use super::domain::{
    KnowledgeBase, KnowledgeBaseIdRequest, RenameKnowledgeBaseRequest, SaveKnowledgeBaseRequest,
    SetKnowledgeBaseFavoriteRequest, validate_id, validate_input, validate_name,
};

pub struct KnowledgeService {
    repository: KnowledgeRepository,
    models: AiRepository,
    storage: VectorDatabaseRepository,
    blocking_slots: Arc<Semaphore>,
}

impl KnowledgeService {
    pub fn new(
        repository: KnowledgeRepository,
        models: AiRepository,
        storage: VectorDatabaseRepository,
        blocking_slots: Arc<Semaphore>,
    ) -> Self {
        Self {
            repository,
            models,
            storage,
            blocking_slots,
        }
    }

    pub async fn list(&self) -> AppResult<Vec<KnowledgeBase>> {
        self.repository.list().await
    }

    pub async fn create(&self, request: SaveKnowledgeBaseRequest) -> AppResult<KnowledgeBase> {
        self.repository
            .create(self.validate_request(request).await?)
            .await
    }

    pub async fn duplicate(
        &self,
        request: super::domain::DuplicateKnowledgeBaseRequest,
    ) -> AppResult<KnowledgeBase> {
        let source = validate_id(request.knowledge_base_id)?;
        let target = validate_id(request.copy_id)?;
        if source == target {
            return Err(AppErrorDto::new(
                "knowledge.invalid_copy_id",
                "副本标识不能与原知识库相同",
            ));
        }
        self.repository.duplicate(&source, &target).await
    }

    pub async fn update(&self, request: SaveKnowledgeBaseRequest) -> AppResult<KnowledgeBase> {
        self.repository
            .update(self.validate_request(request).await?)
            .await
    }

    async fn validate_request(
        &self,
        request: SaveKnowledgeBaseRequest,
    ) -> AppResult<super::domain::ValidatedKnowledgeInput> {
        // Covers have no file-size ceiling: keep their CPU work off Tokio workers,
        // within the application's existing four-operation budget.
        let permit = self
            .blocking_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                AppErrorDto::new("knowledge.busy", "后台文件操作繁忙，请稍后重试").retryable()
            })?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            validate_input(request)
        })
        .await
        .app_error("knowledge.validation_failed", "无法读取知识库封面")?
    }

    pub async fn rename(&self, request: RenameKnowledgeBaseRequest) -> AppResult<KnowledgeBase> {
        self.repository
            .rename(
                &validate_id(request.knowledge_base_id)?,
                &validate_name(request.name)?,
            )
            .await
    }

    pub async fn set_favorite(
        &self,
        request: SetKnowledgeBaseFavoriteRequest,
    ) -> AppResult<KnowledgeBase> {
        self.repository
            .set_favorite(&validate_id(request.knowledge_base_id)?, request.favorite)
            .await
    }

    pub async fn read_cover(&self, request: KnowledgeBaseIdRequest) -> AppResult<Option<String>> {
        self.repository
            .read_cover(&validate_id(request.knowledge_base_id)?)
            .await
    }

    pub async fn delete(&self, request: KnowledgeBaseIdRequest) -> AppResult<EmptyResponse> {
        self.repository
            .delete(&validate_id(request.knowledge_base_id)?)
            .await?;
        Ok(EmptyResponse { ok: true })
    }

    pub async fn get_settings(
        &self,
        request: KnowledgeBaseIdRequest,
    ) -> AppResult<KnowledgeSettings> {
        self.repository
            .get_settings(&validate_id(request.knowledge_base_id)?)
            .await
    }

    pub async fn save_settings(
        &self,
        request: SaveKnowledgeSettingsRequest,
    ) -> AppResult<KnowledgeSettings> {
        let id = validate_id(request.knowledge_base_id)?;
        let mut patch = request.patch;
        if let KnowledgeSettingsPatch::Models(value) = &mut patch {
            // The old reranker can have been removed from the model pool.
            // Validate newly supplied IDs but allow an unchanged legacy binding.
            let inherited_rerank = value.rerank_model_id.is_some()
                && self
                    .repository
                    .get_settings(&id)
                    .await?
                    .models
                    .rerank_model_id
                    == value.rerank_model_id;
            for (id, category) in [
                (&value.llm_model_id, AiModelPurpose::Chat),
                (&value.embedding_model_id, AiModelPurpose::Embedding),
                (&value.rerank_model_id, AiModelPurpose::Rerank),
            ] {
                if category == AiModelPurpose::Rerank && inherited_rerank {
                    continue;
                }
                if let Some(id) = id {
                    let model = self.models.get_model(id).await?;
                    if model.purpose != category {
                        return Err(settings_error(
                            "model_category_mismatch",
                            "所选模型不支持此用途",
                        ));
                    }
                    if category == AiModelPurpose::Embedding {
                        let dimensions = value
                            .embedding_dimensions
                            .or_else(|| model.config.embedding_dimensions.first().copied())
                            .ok_or_else(|| {
                                settings_error(
                                    "dimensions_required",
                                    "请先在模型池配置该 Embedding 模型的向量维度",
                                )
                            })?;
                        value.embedding_dimensions = Some(dimensions);
                        if !model.config.embedding_dimensions.contains(&dimensions) {
                            return Err(settings_error(
                                "unsupported_dimensions",
                                "所选维度不在该 Embedding 模型的支持范围内，请先完善模型池配置",
                            ));
                        }
                    }
                }
            }
            if value.embedding_model_id.is_none() && value.embedding_dimensions.is_some() {
                return Err(settings_error(
                    "embedding_required",
                    "设置向量维度前请选择 Embedding 模型",
                ));
            }
            if let Some(dimensions) = value.embedding_dimensions {
                let storage = self.storage.get_settings().await?;
                if let Some(config) = storage.configs.into_iter().find(|config| {
                    Some(config.engine) == storage.default_engine
                        && matches!(
                            config.test_status,
                            VectorDatabaseTestStatus::Healthy | VectorDatabaseTestStatus::Warning
                        )
                }) {
                    let binding = KnowledgeStorageSettings {
                        engine: Some(config.engine),
                        dimensions: Some(dimensions),
                        connection_updated_at: Some(config.updated_at),
                    };
                    return self
                        .repository
                        .save_settings_with_default(&id, patch, Some(binding))
                        .await;
                }
            }
        }
        if let KnowledgeSettingsPatch::Storage(value) = &mut patch {
            value.connection_updated_at = None;
            if let Some(engine) = value.engine {
                let config = self.storage.get_config(engine).await?.ok_or_else(|| {
                    settings_error("storage_unavailable", "所选向量存储配置不存在")
                })?;
                if !matches!(
                    config.test_status,
                    VectorDatabaseTestStatus::Healthy | VectorDatabaseTestStatus::Warning
                ) {
                    return Err(settings_error(
                        "storage_unverified",
                        "请先在设置中成功测试该向量存储连接并保存",
                    ));
                }
                value.connection_updated_at = Some(config.updated_at);
            }
        }
        self.repository.save_settings(&id, patch).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::ai_repository::AiModelInput;
    use crate::infrastructure::database::Persistence;
    use crate::infrastructure::protection::DataProtector;
    use crate::modules::ai::domain::{AiApiFormat, AiModelCategory, AiModelConfig};
    use crate::modules::knowledge::settings::KnowledgeModelSettings;
    use crate::modules::vector_databases::domain::{
        VectorDatabaseConnection, VectorDatabaseEngine, VectorDatabaseTestResult,
    };

    struct TestProtector;
    impl DataProtector for TestProtector {
        fn protect(&self, value: &[u8]) -> AppResult<Vec<u8>> {
            Ok(value.to_vec())
        }
        fn unprotect(&self, value: &[u8]) -> AppResult<Vec<u8>> {
            Ok(value.to_vec())
        }
        fn is_available(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn configuration_validates_model_roles_dimensions_and_tested_storage() {
        let dir = tempfile::tempdir().unwrap();
        let persistence =
            Persistence::for_test(&dir.path().join("service.sqlite"), Arc::new(TestProtector))
                .await;
        let models = AiRepository::from_persistence(&persistence);
        let storage = VectorDatabaseRepository::from_persistence(&persistence);
        let service = KnowledgeService::new(
            KnowledgeRepository::from_persistence(&persistence),
            models.clone(),
            storage.clone(),
            Arc::new(Semaphore::new(4)),
        );
        let provider = models
            .create_provider(
                "Test",
                None,
                "https://example.com/v1",
                AiApiFormat::ChatCompletions,
                "test-key",
            )
            .await
            .unwrap();
        let config = AiModelConfig {
            embedding_dimensions: vec![1024, 1536],
            ..Default::default()
        };
        let embedding = models
            .create_model(AiModelInput {
                provider_id: &provider.id,
                api_key_id: None,
                model_id: "embedding",
                display_name: "Embedding",
                icon: None,
                category: AiModelCategory::Embedding,
                is_default: false,
                config: &config,
            })
            .await
            .unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        service
            .create(SaveKnowledgeBaseRequest {
                knowledge_base_id: id.clone(),
                name: "测试库".into(),
                description: String::new(),
                cover: None,
            })
            .await
            .unwrap();
        let mut model_settings = KnowledgeModelSettings {
            embedding_model_id: Some(embedding.id.clone()),
            embedding_dimensions: Some(1024),
            embedding_batch_size: 32,
            ..Default::default()
        };
        service
            .save_settings(SaveKnowledgeSettingsRequest {
                knowledge_base_id: id.clone(),
                patch: KnowledgeSettingsPatch::Models(model_settings.clone()),
            })
            .await
            .unwrap();
        model_settings.embedding_dimensions = Some(768);
        assert_eq!(
            service
                .save_settings(SaveKnowledgeSettingsRequest {
                    knowledge_base_id: id.clone(),
                    patch: KnowledgeSettingsPatch::Models(model_settings.clone())
                })
                .await
                .unwrap_err()
                .code,
            "knowledge.unsupported_dimensions"
        );
        model_settings.embedding_dimensions = Some(1024);
        model_settings.llm_model_id = Some(embedding.id.clone());
        assert_eq!(
            service
                .save_settings(SaveKnowledgeSettingsRequest {
                    knowledge_base_id: id.clone(),
                    patch: KnowledgeSettingsPatch::Models(model_settings)
                })
                .await
                .unwrap_err()
                .code,
            "knowledge.model_category_mismatch"
        );
        let connection = VectorDatabaseConnection::Qdrant {
            host: "127.0.0.1".into(),
            port: Some(6333),
            use_tls: false,
            collection_prefix: String::new(),
            shard_number: None,
            replication_factor: None,
        };
        storage
            .save_config("Qdrant", &connection, None, None)
            .await
            .unwrap();
        let binding = KnowledgeStorageSettings {
            engine: Some(VectorDatabaseEngine::Qdrant),
            dimensions: Some(1024),
            connection_updated_at: Some("forged".into()),
        };
        assert_eq!(
            service
                .save_settings(SaveKnowledgeSettingsRequest {
                    knowledge_base_id: id.clone(),
                    patch: KnowledgeSettingsPatch::Storage(binding.clone())
                })
                .await
                .unwrap_err()
                .code,
            "knowledge.storage_unverified"
        );
        let tested = VectorDatabaseTestResult {
            engine: VectorDatabaseEngine::Qdrant,
            status: VectorDatabaseTestStatus::Healthy,
            latency_ms: 1,
            tested_at: chrono::Utc::now().to_rfc3339(),
            code: "vector_database.connection_healthy".into(),
            message: "mock success".into(),
            warnings: vec![],
            pgvector_version: None,
            receipt_id: uuid::Uuid::new_v4().to_string(),
        };
        let stored = storage
            .save_config("Qdrant", &connection, None, Some(&tested))
            .await
            .unwrap();
        let mut inherited = KnowledgeModelSettings {
            embedding_model_id: Some(embedding.id.clone()),
            embedding_dimensions: Some(1024),
            rerank_model_id: Some("deleted-model".into()),
            ..Default::default()
        };
        service
            .repository
            .save_settings(&id, KnowledgeSettingsPatch::Models(inherited.clone()))
            .await
            .unwrap();
        inherited.embedding_concurrency = 8;
        let saved = service
            .save_settings(SaveKnowledgeSettingsRequest {
                knowledge_base_id: id.clone(),
                patch: KnowledgeSettingsPatch::Models(inherited.clone()),
            })
            .await
            .unwrap();
        assert_eq!(saved.models, inherited);
        inherited.rerank_model_id = Some(embedding.id.clone());
        let rejected = service
            .save_settings(SaveKnowledgeSettingsRequest {
                knowledge_base_id: id.clone(),
                patch: KnowledgeSettingsPatch::Models(inherited),
            })
            .await
            .unwrap_err();
        assert_eq!(rejected.code, "knowledge.model_category_mismatch");
        let mut automatic = KnowledgeModelSettings {
            embedding_model_id: Some(embedding.id),
            embedding_concurrency: 16,
            ..Default::default()
        };
        let selected = service
            .save_settings(SaveKnowledgeSettingsRequest {
                knowledge_base_id: id.clone(),
                patch: KnowledgeSettingsPatch::Models(automatic.clone()),
            })
            .await
            .unwrap();
        assert_eq!(selected.models.embedding_dimensions, Some(1024));
        assert_eq!(selected.storage.engine, Some(VectorDatabaseEngine::Qdrant));
        assert_eq!(selected.storage.dimensions, Some(1024));
        assert_eq!(
            selected.storage.connection_updated_at.as_ref(),
            Some(&stored.updated_at)
        );
        assert_eq!(
            service.repository.get_settings(&id).await.unwrap(),
            selected
        );

        automatic.embedding_dimensions = Some(1536);
        let switched = service
            .save_settings(SaveKnowledgeSettingsRequest {
                knowledge_base_id: id.clone(),
                patch: KnowledgeSettingsPatch::Models(automatic),
            })
            .await
            .unwrap();
        assert_eq!(switched.storage.dimensions, Some(1536));
        let cleared = service
            .save_settings(SaveKnowledgeSettingsRequest {
                knowledge_base_id: id.clone(),
                patch: KnowledgeSettingsPatch::Models(KnowledgeModelSettings::default()),
            })
            .await
            .unwrap();
        assert_eq!(cleared.storage, switched.storage);
        assert_eq!(cleared.models.embedding_dimensions, None);
        service
            .save_settings(SaveKnowledgeSettingsRequest {
                knowledge_base_id: id.clone(),
                patch: KnowledgeSettingsPatch::Models(selected.models),
            })
            .await
            .unwrap();
        let saved = service
            .save_settings(SaveKnowledgeSettingsRequest {
                knowledge_base_id: id.clone(),
                patch: KnowledgeSettingsPatch::Storage(binding),
            })
            .await
            .unwrap();
        assert_eq!(saved.storage.connection_updated_at, Some(stored.updated_at));
        assert_eq!(
            service
                .save_settings(SaveKnowledgeSettingsRequest {
                    knowledge_base_id: id,
                    patch: KnowledgeSettingsPatch::Storage(KnowledgeStorageSettings {
                        engine: Some(VectorDatabaseEngine::Qdrant),
                        dimensions: Some(1536),
                        connection_updated_at: None
                    })
                })
                .await
                .unwrap_err()
                .code,
            "knowledge.dimension_mismatch"
        );
        persistence.close().await;
    }
}
