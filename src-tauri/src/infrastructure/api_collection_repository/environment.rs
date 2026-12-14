use super::*;
use crate::modules::api_collections::{configuration::*, environment::*};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Read, Write},
    path::Path,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredEnvironment {
    id: String,
    name: String,
    active: bool,
    color: Option<EnvironmentColor>,
    variables: Vec<StoredKeyValue>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EnvironmentArchive {
    version: u8,
    revision: u32,
    sets: Vec<StoredEnvironment>,
}
impl Default for EnvironmentArchive {
    fn default() -> Self {
        Self {
            version: 1,
            revision: 0,
            sets: vec![StoredEnvironment {
                id: GLOBAL_ENVIRONMENT.into(),
                name: "全局环境变量".into(),
                active: true,
                color: None,
                variables: Vec::new(),
            }],
        }
    }
}
impl EnvironmentArchive {
    fn view(&self) -> CollectionEnvironmentCatalog {
        CollectionEnvironmentCatalog {
            revision: self.revision,
            presets: presets(),
            sets: self
                .sets
                .iter()
                .map(|set| CollectionEnvironment {
                    id: set.id.clone(),
                    name: set.name.clone(),
                    active: set.active,
                    color: set.color,
                    variables: set.variables.iter().map(StoredKeyValue::view).collect(),
                })
                .collect(),
        }
    }
    fn validate(&self) -> AppResult<()> {
        if self.version != 1
            || self.sets.is_empty()
            || self.sets.len() > 100
            || self.sets[0].id != GLOBAL_ENVIRONMENT
            || self.sets[0].name != "全局环境变量"
        {
            return Err(error("invalid_environment", "环境变量存储格式无效"));
        }
        let mut ids = HashSet::new();
        for set in &self.sets {
            if !ids.insert(&set.id) {
                return Err(error("invalid_environment", "集合标识重复"));
            }
            validate_environment(&CollectionEnvironment {
                id: set.id.clone(),
                name: set.name.clone(),
                active: set.active,
                color: set.color,
                variables: set.variables.iter().map(StoredKeyValue::view).collect(),
            })?;
            if set.variables.iter().any(|row| row.value.len() > 8192) {
                return Err(error("variable_limit", "变量值最多 8192 字节"));
            }
        }
        Ok(())
    }
}
impl ApiCollectionRepository {
    pub fn with_environment_path(mut self, path: &Path) -> Self {
        self.environment_path = Some(path.join("api-environments.dpapi"));
        self
    }
    async fn read_environments(&self) -> AppResult<EnvironmentArchive> {
        let Some(path) = self.environment_path.clone() else {
            return Ok(EnvironmentArchive::default());
        };
        let permit = self
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy", "后台操作繁忙").retryable())?;
        let protector = self.protector.clone();
        self.jobs
            .spawn_blocking(move || {
                let _permit = permit;
                let file = match std::fs::File::open(path) {
                    Ok(file) => file,
                    Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => {
                        return Ok(EnvironmentArchive::default());
                    }
                    Err(_) => return Err(error("environment_storage", "无法读取环境变量")),
                };
                let mut bytes = Vec::new();
                file.take((MAX_PROTECTED_DEFINITION_BYTES + 1) as u64)
                    .read_to_end(&mut bytes)
                    .map_err(|_| error("environment_storage", "无法读取环境变量"))?;
                if bytes.len() > MAX_PROTECTED_DEFINITION_BYTES {
                    return Err(error("variable_limit", "环境变量存储超过上限"));
                }
                let plain = zeroize::Zeroizing::new(protector.unprotect(&bytes)?);
                if plain.len() > MAX_ENVIRONMENT_BYTES {
                    return Err(error("variable_limit", "环境变量超过 2 MiB"));
                }
                let archive: EnvironmentArchive = serde_json::from_slice(&plain)
                    .map_err(|_| error("invalid_environment", "环境变量存储无法解析"))?;
                archive.validate()?;
                Ok(archive)
            })
            .await
            .map_err(|_| error("environment_storage", "无法读取环境变量"))?
    }
    async fn write_environments(&self, archive: EnvironmentArchive) -> AppResult<()> {
        archive.validate()?;
        let path = self
            .environment_path
            .clone()
            .ok_or_else(|| error("storage_unavailable", "环境变量存储不可用"))?;
        let permit = self
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy", "后台操作繁忙").retryable())?;
        let protector = self.protector.clone();
        self.jobs
            .spawn_blocking(move || {
                let _permit = permit;
                let plain =
                    zeroize::Zeroizing::new(encode_bounded(&archive, MAX_ENVIRONMENT_BYTES)?);
                let protected = protector.protect(&plain)?;
                if protected.len() > MAX_PROTECTED_DEFINITION_BYTES {
                    return Err(error("variable_limit", "环境变量存储超过上限"));
                }
                let parent = path
                    .parent()
                    .ok_or_else(|| error("environment_storage", "环境变量存储路径无效"))?;
                std::fs::create_dir_all(parent)
                    .map_err(|_| error("environment_storage", "无法创建环境变量存储"))?;
                let mut temporary = tempfile::NamedTempFile::new_in(parent)
                    .map_err(|_| error("environment_storage", "无法保存环境变量"))?;
                temporary
                    .write_all(&protected)
                    .and_then(|_| temporary.as_file().sync_all())
                    .map_err(|_| error("environment_storage", "无法保存环境变量"))?;
                temporary.persist(path).map_err(|_| {
                    error("environment_storage", "无法原子保存环境变量，原文件已保留")
                })?;
                Ok(())
            })
            .await
            .map_err(|_| error("environment_storage", "无法保存环境变量"))?
    }
    pub async fn list_environments(&self) -> AppResult<CollectionEnvironmentCatalog> {
        let _operation = self.admit()?;
        Ok(self.read_environments().await?.view())
    }
    pub(super) async fn editor_variables(&self, id: &str) -> AppResult<Vec<StoredKeyValue>> {
        self.read_environments()
            .await?
            .sets
            .into_iter()
            .find(|set| set.id == id)
            .map(|set| set.variables)
            .ok_or_else(|| error("not_found", "环境变量集合不存在"))
    }

    pub(super) async fn environment_node(&self, id: &str) -> AppResult<CollectionNode> {
        let archive = self.read_environments().await?;
        let set = archive
            .sets
            .iter()
            .find(|set| set.id == id)
            .ok_or_else(|| error("not_found", "环境变量集合不存在"))?;
        Ok(CollectionNode {
            id: id.into(),
            collection_id: id.into(),
            parent_id: None,
            kind: CollectionNodeKind::Collection,
            name: set.name.clone(),
            method: None,
            position: 0,
            revision: archive.revision,
            child_count: 0,
        })
    }
    pub async fn mutate_environment(
        &self,
        request: MutateCollectionEnvironmentRequest,
    ) -> AppResult<CollectionEnvironmentCatalog> {
        let _operation = self.admit()?;
        let _mutation = self
            .mutations
            .try_lock()
            .map_err(|_| error("busy", "配置正在保存，请稍后重试").retryable())?;
        let mut archive = self.read_environments().await?;
        if archive.revision != request.expected_revision {
            return Err(error(
                "revision_conflict",
                "环境变量已更新，请重新加载后操作",
            ));
        }
        let mut used = HashSet::new();
        match request.action {
            CollectionEnvironmentAction::Create { id, name } => {
                validate_id(&id)?;
                validate_name(&name)?;
                if archive.sets.len() >= 100 || archive.sets.iter().any(|set| set.id == id) {
                    return Err(error("environment_limit", "集合最多 100 个且标识不能重复"));
                }
                if self.node(&id).await.is_ok() {
                    return Err(error("invalid_id", "集合标识与接口节点冲突"));
                }
                archive.sets.push(StoredEnvironment {
                    id,
                    name,
                    active: true,
                    color: None,
                    variables: Vec::new(),
                });
            }
            CollectionEnvironmentAction::Copy { id, source_id } => {
                validate_id(&id)?;
                validate_id(&source_id)?;
                if archive.sets.len() >= 100 || archive.sets.iter().any(|set| set.id == id) {
                    return Err(error("environment_limit", "集合最多 100 个且标识不能重复"));
                }
                if self.node(&id).await.is_ok() {
                    return Err(error("invalid_id", "集合标识与接口节点冲突"));
                }
                let mut copy = archive
                    .sets
                    .iter()
                    .find(|set| set.id == source_id)
                    .cloned()
                    .ok_or_else(|| error("not_found", "复制来源不存在"))?;
                copy.id = id;
                copy.name = format!("{} 副本", copy.name.chars().take(120).collect::<String>());
                copy.active = false;
                for row in &mut copy.variables {
                    row.id = uuid::Uuid::new_v4().to_string();
                }
                archive.sets.push(copy);
            }
            action => {
                let id = match &action {
                    CollectionEnvironmentAction::Rename { id, .. }
                    | CollectionEnvironmentAction::Activate { id, .. }
                    | CollectionEnvironmentAction::Highlight { id, .. }
                    | CollectionEnvironmentAction::Delete { id }
                    | CollectionEnvironmentAction::Save { id, .. } => id,
                    _ => return Err(error("invalid_operation", "无效操作")),
                };
                validate_id(id)?;
                let index = archive
                    .sets
                    .iter()
                    .position(|set| set.id == *id)
                    .ok_or_else(|| error("not_found", "环境变量集合不存在"))?;
                match action {
                    CollectionEnvironmentAction::Rename { name, .. } => {
                        if index == 0 {
                            return Err(error("global_environment", "全局环境变量不能重命名"));
                        }
                        validate_name(&name)?;
                        archive.sets[index].name = name;
                    }
                    CollectionEnvironmentAction::Delete { .. } => {
                        if index == 0 {
                            return Err(error("global_environment", "全局环境变量不能删除"));
                        }
                        archive.sets.remove(index);
                    }
                    CollectionEnvironmentAction::Activate { active, .. } => {
                        archive.sets[index].active = active
                    }
                    CollectionEnvironmentAction::Highlight { color, .. } => {
                        archive.sets[index].color = color
                    }
                    CollectionEnvironmentAction::Save { id, variables } => {
                        validate_environment(&CollectionEnvironment {
                            id: id.clone(),
                            name: archive.sets[index].name.clone(),
                            active: true,
                            color: None,
                            variables: variables.clone(),
                        })?;
                        used = variables
                            .iter()
                            .filter_map(|row| row.secret_draft.clone())
                            .collect();
                        archive.sets[index].variables = self
                            .materialize_rows(
                                &id,
                                variables,
                                &archive.sets[index].variables,
                                configuration::CollectionRowKind::Parameter,
                            )
                            .await?;
                    }
                    _ => return Err(error("invalid_operation", "无效操作")),
                }
            }
        }
        archive.revision = archive
            .revision
            .checked_add(1)
            .ok_or_else(|| error("revision_limit", "环境变量修订号已达上限"))?;
        let view = archive.view();
        self.write_environments(archive).await?;
        self.forget_secret_ids(&used)?;
        Ok(view)
    }
    pub(crate) async fn variable_resolver(&self, id: Option<&str>) -> AppResult<VariableResolver> {
        let _operation = self.admit()?;
        let mut variables = BTreeMap::new();
        if let Some(id) = id {
            validate_id(id)?;
            let archive = self.read_environments().await?;
            let selected = archive
                .sets
                .iter()
                .find(|set| set.id == id && set.active)
                .ok_or_else(|| error("environment_inactive", "所选环境变量集合不存在或未激活"))?;
            for set in [&archive.sets[0], selected] {
                for row in &set.variables {
                    if row.enabled {
                        variables.insert(row.key.clone(), (row.value.clone(), row.secret));
                    }
                }
            }
        }
        Ok(VariableResolver::new(variables))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::protection::TestDataProtector;
    async fn fixture() -> (tempfile::TempDir, ApiCollectionRepository) {
        let dir = tempfile::tempdir().unwrap();
        let db = Persistence::for_test(
            &dir.path().join("environment.db"),
            Arc::new(TestDataProtector),
        )
        .await;
        let repo = ApiCollectionRepository::new(&db, Arc::new(Semaphore::new(4)))
            .with_environment_path(dir.path());
        (dir, repo)
    }
    async fn apply(
        repo: &ApiCollectionRepository,
        action: CollectionEnvironmentAction,
    ) -> AppResult<CollectionEnvironmentCatalog> {
        let revision = repo.list_environments().await?.revision;
        repo.mutate_environment(MutateCollectionEnvironmentRequest {
            expected_revision: revision,
            action,
        })
        .await
    }
    fn variable(key: &str, value: &str) -> CollectionKeyValue {
        CollectionKeyValue {
            id: uuid::Uuid::new_v4().to_string(),
            enabled: true,
            key: key.into(),
            value: value.into(),
            secret: false,
            has_secret: false,
            secret_draft: None,
        }
    }
    #[tokio::test]
    async fn environment_global_is_immutable_and_writes_use_revision_checks() {
        let (_dir, repo) = fixture().await;
        assert_eq!(repo.list_environments().await.unwrap().sets.len(), 1);
        assert!(
            apply(
                &repo,
                CollectionEnvironmentAction::Rename {
                    id: GLOBAL_ENVIRONMENT.into(),
                    name: "other".into()
                }
            )
            .await
            .is_err()
        );
        assert!(
            apply(
                &repo,
                CollectionEnvironmentAction::Delete {
                    id: GLOBAL_ENVIRONMENT.into()
                }
            )
            .await
            .is_err()
        );
        let id = uuid::Uuid::new_v4().to_string();
        let catalog = apply(
            &repo,
            CollectionEnvironmentAction::Create {
                id: id.clone(),
                name: "测试".into(),
            },
        )
        .await
        .unwrap();
        assert!(
            repo.mutate_environment(MutateCollectionEnvironmentRequest {
                expected_revision: 0,
                action: CollectionEnvironmentAction::Delete { id }
            })
            .await
            .is_err()
        );
        assert_eq!(
            repo.list_environments().await.unwrap().revision,
            catalog.revision
        );
    }
    #[tokio::test]
    async fn environment_selection_overrides_global_and_none_uses_only_presets() {
        let (_dir, repo) = fixture().await;
        apply(
            &repo,
            CollectionEnvironmentAction::Save {
                id: GLOBAL_ENVIRONMENT.into(),
                variables: vec![variable("host", "global"), variable("region", "cn")],
            },
        )
        .await
        .unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        apply(
            &repo,
            CollectionEnvironmentAction::Create {
                id: id.clone(),
                name: "测试".into(),
            },
        )
        .await
        .unwrap();
        apply(
            &repo,
            CollectionEnvironmentAction::Save {
                id: id.clone(),
                variables: vec![variable("host", "local")],
            },
        )
        .await
        .unwrap();
        let mut resolver = repo.variable_resolver(Some(&id)).await.unwrap();
        assert_eq!(resolver.resolve("[host]/[region]").unwrap(), "local/cn");
        let mut none = repo.variable_resolver(None).await.unwrap();
        assert_eq!(none.resolve("[host]").unwrap(), "[host]");
        assert_eq!(none.resolve("[$date]").unwrap().len(), 10);
        apply(
            &repo,
            CollectionEnvironmentAction::Activate {
                id: id.clone(),
                active: false,
            },
        )
        .await
        .unwrap();
        assert!(repo.variable_resolver(Some(&id)).await.is_err());
    }
    #[tokio::test]
    async fn environment_secrets_are_masked_copied_and_bound_to_their_owner() {
        let (dir, repo) = fixture().await;
        let mut row = variable("token", "");
        row.secret = true;
        let draft = repo
            .stage_secret(StageCollectionSecretRequest {
                node_id: GLOBAL_ENVIRONMENT.into(),
                purpose: CollectionSecretPurpose::Parameter {
                    row_id: row.id.clone(),
                },
                value: "test-only-protected-value".into(),
            })
            .await
            .unwrap();
        row.secret_draft = Some(draft.clone());
        row.has_secret = true;
        let id = uuid::Uuid::new_v4().to_string();
        apply(
            &repo,
            CollectionEnvironmentAction::Create {
                id: id.clone(),
                name: "隔离".into(),
            },
        )
        .await
        .unwrap();
        assert!(
            apply(
                &repo,
                CollectionEnvironmentAction::Save {
                    id: id.clone(),
                    variables: vec![row.clone()]
                }
            )
            .await
            .is_err()
        );
        apply(
            &repo,
            CollectionEnvironmentAction::Save {
                id: GLOBAL_ENVIRONMENT.into(),
                variables: vec![row],
            },
        )
        .await
        .unwrap();
        let catalog = repo.list_environments().await.unwrap();
        let row = &catalog.sets[0].variables[0];
        assert!(row.value.is_empty() && row.has_secret && row.secret_draft.is_none());
        let copy = uuid::Uuid::new_v4().to_string();
        apply(
            &repo,
            CollectionEnvironmentAction::Copy {
                id: copy.clone(),
                source_id: GLOBAL_ENVIRONMENT.into(),
            },
        )
        .await
        .unwrap();
        apply(
            &repo,
            CollectionEnvironmentAction::Activate {
                id: copy.clone(),
                active: true,
            },
        )
        .await
        .unwrap();
        let mut resolver = repo.variable_resolver(Some(&copy)).await.unwrap();
        assert_eq!(
            resolver.resolve("[token]").unwrap(),
            "test-only-protected-value"
        );
        assert!(resolver.sensitive.contains("test-only-protected-value"));
        let stored = std::fs::read(dir.path().join("api-environments.dpapi")).unwrap();
        assert!(!String::from_utf8_lossy(&stored).contains("test-only-protected-value"));
    }
    #[tokio::test]
    async fn environment_rejects_duplicate_names_invalid_ids_and_missing_copy_sources() {
        let (_dir, repo) = fixture().await;
        assert!(
            apply(
                &repo,
                CollectionEnvironmentAction::Save {
                    id: GLOBAL_ENVIRONMENT.into(),
                    variables: vec![variable("a", "1"), variable("a", "2")]
                }
            )
            .await
            .is_err()
        );
        assert!(
            apply(
                &repo,
                CollectionEnvironmentAction::Create {
                    id: "invalid".into(),
                    name: "bad".into()
                }
            )
            .await
            .is_err()
        );
        assert!(
            apply(
                &repo,
                CollectionEnvironmentAction::Copy {
                    id: uuid::Uuid::new_v4().to_string(),
                    source_id: uuid::Uuid::new_v4().to_string()
                }
            )
            .await
            .is_err()
        );
    }
    #[tokio::test]
    async fn environment_and_request_nodes_cannot_alias_secret_draft_owners() {
        let (_dir, repo) = fixture().await;
        let environment = uuid::Uuid::new_v4().to_string();
        apply(
            &repo,
            CollectionEnvironmentAction::Create {
                id: environment.clone(),
                name: "独立环境".into(),
            },
        )
        .await
        .unwrap();
        for id in [GLOBAL_ENVIRONMENT.to_owned(), environment] {
            let error = repo
                .create(CreateCollectionNodeRequest {
                    id,
                    parent_id: None,
                    kind: CollectionNodeKind::Collection,
                    name: "冲突节点".into(),
                })
                .await
                .unwrap_err();
            assert_eq!(error.code, "collection.invalid_id");
        }
        let node = uuid::Uuid::new_v4().to_string();
        repo.create(CreateCollectionNodeRequest {
            id: node.clone(),
            parent_id: None,
            kind: CollectionNodeKind::Collection,
            name: "独立接口集合".into(),
        })
        .await
        .unwrap();
        assert!(
            apply(
                &repo,
                CollectionEnvironmentAction::Create {
                    id: node,
                    name: "冲突环境".into()
                }
            )
            .await
            .is_err()
        );
    }
}
