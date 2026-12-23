use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::infrastructure::prompt_repository::PromptRepository;

use super::domain::{
    CreatePromptCategoryRequest, CreatePromptRequest, CreatePromptTagRequest, PromptCategory,
    PromptCategoryIdRequest, PromptEntry, PromptIdRequest, PromptLibrary, PromptTag,
    PromptTagIdRequest, ReorderPromptsRequest, UpdatePromptCategoryRequest, UpdatePromptRequest,
    UpdatePromptTagRequest, clone_prompt_title, validate_category_id, validate_category_name,
    validate_prompt_id, validate_prompt_input, validate_prompt_order, validate_tag_id,
    validate_tag_name,
};

#[derive(Clone)]
pub struct PromptService {
    repository: PromptRepository,
}

impl PromptService {
    pub fn new(repository: PromptRepository) -> Self {
        Self { repository }
    }

    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) fn portable_repository(&self) -> &PromptRepository {
        &self.repository
    }

    pub async fn list_library(&self) -> AppResult<PromptLibrary> {
        self.repository.list_library().await
    }

    pub async fn create_prompt(&self, request: CreatePromptRequest) -> AppResult<PromptEntry> {
        let input = validate_prompt_input(
            request.title,
            request.content,
            request.category_id,
            request.tag_ids,
        )?;
        self.repository.create_prompt(&input).await
    }

    pub async fn update_prompt(&self, request: UpdatePromptRequest) -> AppResult<PromptEntry> {
        let prompt_id = validate_prompt_id(request.prompt_id)?;
        let input = validate_prompt_input(
            request.title,
            request.content,
            request.category_id,
            request.tag_ids,
        )?;
        self.repository.update_prompt(&prompt_id, &input).await
    }

    pub async fn clone_prompt(&self, request: PromptIdRequest) -> AppResult<PromptEntry> {
        let prompt_id = validate_prompt_id(request.prompt_id)?;
        let source = self.repository.get_prompt(&prompt_id).await?;
        let input = validate_prompt_input(
            clone_prompt_title(&source.title),
            source.content,
            source.category.map(|category| category.id),
            source.tags.into_iter().map(|tag| tag.id).collect(),
        )?;
        self.repository.create_prompt(&input).await
    }

    pub async fn delete_prompt(&self, request: PromptIdRequest) -> AppResult<EmptyResponse> {
        let prompt_id = validate_prompt_id(request.prompt_id)?;
        self.repository.delete_prompt(&prompt_id).await?;
        Ok(EmptyResponse { ok: true })
    }

    pub async fn reorder_prompts(
        &self,
        request: ReorderPromptsRequest,
    ) -> AppResult<EmptyResponse> {
        let prompt_ids = validate_prompt_order(request.prompt_ids)?;
        self.repository.reorder_prompts(&prompt_ids).await?;
        Ok(EmptyResponse { ok: true })
    }

    pub async fn create_category(
        &self,
        request: CreatePromptCategoryRequest,
    ) -> AppResult<PromptCategory> {
        let name = validate_category_name(request.name)?;
        self.repository.create_category(&name).await
    }

    pub async fn update_category(
        &self,
        request: UpdatePromptCategoryRequest,
    ) -> AppResult<PromptCategory> {
        let category_id = validate_category_id(request.category_id)?;
        let name = validate_category_name(request.name)?;
        self.repository.update_category(&category_id, &name).await
    }

    pub async fn delete_category(
        &self,
        request: PromptCategoryIdRequest,
    ) -> AppResult<EmptyResponse> {
        let category_id = validate_category_id(request.category_id)?;
        self.repository.delete_category(&category_id).await?;
        Ok(EmptyResponse { ok: true })
    }

    pub async fn create_tag(&self, request: CreatePromptTagRequest) -> AppResult<PromptTag> {
        let name = validate_tag_name(request.name)?;
        self.repository.create_tag(&name).await
    }

    pub async fn update_tag(&self, request: UpdatePromptTagRequest) -> AppResult<PromptTag> {
        let tag_id = validate_tag_id(request.tag_id)?;
        let name = validate_tag_name(request.name)?;
        self.repository.update_tag(&tag_id, &name).await
    }

    pub async fn delete_tag(&self, request: PromptTagIdRequest) -> AppResult<EmptyResponse> {
        let tag_id = validate_tag_id(request.tag_id)?;
        self.repository.delete_tag(&tag_id).await?;
        Ok(EmptyResponse { ok: true })
    }
}
