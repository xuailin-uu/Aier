use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::infrastructure::knowledge_repository::KnowledgeRepository;

use super::domain::{
    KnowledgeBase, KnowledgeBaseIdRequest, RenameKnowledgeBaseRequest, SaveKnowledgeBaseRequest,
    SetKnowledgeBaseFavoriteRequest, validate_id, validate_input, validate_name,
};

pub struct KnowledgeService {
    repository: KnowledgeRepository,
}

impl KnowledgeService {
    pub fn new(repository: KnowledgeRepository) -> Self {
        Self { repository }
    }

    pub async fn list(&self) -> AppResult<Vec<KnowledgeBase>> {
        self.repository.list().await
    }

    pub async fn create(&self, request: SaveKnowledgeBaseRequest) -> AppResult<KnowledgeBase> {
        self.repository.create(validate_input(request)?).await
    }

    pub async fn update(&self, request: SaveKnowledgeBaseRequest) -> AppResult<KnowledgeBase> {
        self.repository.update(validate_input(request)?).await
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
}
