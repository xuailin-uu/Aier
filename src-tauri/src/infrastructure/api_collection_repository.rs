use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio_util::task::TaskTracker;

use sqlx::{Row, SqlitePool, sqlite::SqliteRow};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};

use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::{database::Persistence, protection::DataProtector};
use crate::modules::api_collections::domain::*;
use crate::modules::api_collections::protocol::CollectionHttpMethod;
use crate::modules::api_collections::{
    body::{MAX_DEFINITION_BYTES, MAX_PROTECTED_DEFINITION_BYTES, encode_bounded},
    files::CollectionFileGrants,
};

const MAX_PAYLOAD: usize = MAX_DEFINITION_BYTES;
const MAX_OPERATIONS: usize = 8;

mod body;
mod configuration;
mod cookies;
mod environment;
mod navigation;
#[cfg(test)]
mod record_tests;
mod records;
mod websocket;

#[derive(Clone)]
pub struct ApiCollectionRepository {
    pool: Option<SqlitePool>,
    environment_path: Option<std::path::PathBuf>,
    protector: Arc<dyn DataProtector>,
    blocking: Arc<Semaphore>,
    mutations: Arc<Mutex<()>>,
    operations: Arc<Semaphore>,
    closing: Arc<AtomicBool>,
    jobs: TaskTracker,
    secret_drafts: Arc<std::sync::Mutex<configuration::SecretDrafts>>,
    pub(crate) file_grants: Arc<CollectionFileGrants>,
}

impl ApiCollectionRepository {
    pub fn new(persistence: &Persistence, blocking: Arc<Semaphore>) -> Self {
        Self {
            pool: persistence.pool_handle(),
            environment_path: None,
            protector: persistence.data_protector(),
            blocking,
            mutations: Arc::new(Mutex::new(())),
            operations: Arc::new(Semaphore::new(MAX_OPERATIONS)),
            closing: Arc::new(AtomicBool::new(false)),
            jobs: TaskTracker::new(),
            secret_drafts: Arc::new(std::sync::Mutex::new(configuration::SecretDrafts::default())),
            file_grants: Arc::default(),
        }
    }

    fn pool(&self) -> AppResult<&SqlitePool> {
        self.pool
            .as_ref()
            .ok_or_else(|| error("storage_unavailable", "集合安全存储不可用"))
    }

    fn admit(&self) -> AppResult<OwnedSemaphorePermit> {
        if self.closing.load(Ordering::Acquire) {
            return Err(error("closing", "集合工作区正在关闭"));
        }
        let permit = self
            .operations
            .clone()
            .try_acquire_owned()
            .map_err(|cause| match cause {
                tokio::sync::TryAcquireError::Closed => error("closing", "集合工作区正在关闭"),
                tokio::sync::TryAcquireError::NoPermits => {
                    error("busy", "集合操作已达到并发上限，请稍后重试").retryable()
                }
            })?;
        if self.closing.load(Ordering::Acquire) {
            return Err(error("closing", "集合工作区正在关闭"));
        }
        Ok(permit)
    }

    pub fn shutdown(&self) {
        self.closing.store(true, Ordering::Release);
        self.file_grants.clear();
        if let Ok(mut drafts) = self.secret_drafts.lock() {
            drafts.clear();
        }
    }

    pub async fn wait_for_shutdown(&self) {
        // Public commands have stopped. HTTP's at most four finalizers finish
        // first, then drain all eight operation permits and their crypto jobs.
        let _barrier = self
            .operations
            .clone()
            .acquire_many_owned(MAX_OPERATIONS as u32)
            .await;
        self.operations.close();
        self.jobs.close();
        self.jobs.wait().await;
    }

    async fn finalizer_permit(&self) -> AppResult<OwnedSemaphorePermit> {
        self.operations
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| error("closing", "集合存储正在关闭"))
    }

    async fn encode(&self, payload: DefinitionPayload) -> AppResult<(Vec<u8>, Vec<u8>)> {
        let permit = self
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy", "后台操作繁忙，请稍后重试").retryable())?;
        let protector = self.protector.clone();
        self.jobs
            .spawn_blocking(move || {
                let _permit = permit;
                let bytes = encode_bounded(&payload, MAX_PAYLOAD)?;
                let url = protector.protect(payload.url.as_bytes())?;
                if url.len() > 32768 {
                    return Err(error("payload_limit", "受保护地址超过上限"));
                }
                let protected = protector.protect(&bytes)?;
                if protected.len() > MAX_PROTECTED_DEFINITION_BYTES {
                    return Err(error("payload_limit", "受保护接口配置超过 3 MiB 存储上限"));
                }
                Ok((protected, url))
            })
            .await
            .map_err(|_| error("storage_failed", "无法保护接口配置"))?
    }

    async fn decode(&self, bytes: Vec<u8>) -> AppResult<DefinitionPayload> {
        if bytes.len() > MAX_PROTECTED_DEFINITION_BYTES {
            return Err(error("invalid_data", "接口配置大小无效"));
        }
        let permit = self
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy", "后台操作繁忙，请稍后重试").retryable())?;
        let protector = self.protector.clone();
        self.jobs
            .spawn_blocking(move || {
                let _permit = permit;
                let plaintext = zeroize::Zeroizing::new(protector.unprotect(&bytes)?);
                if plaintext.len() > MAX_PAYLOAD {
                    return Err(error("payload_limit", "接口配置编码后超过存储上限"));
                }
                serde_json::from_slice(&plaintext)
                    .map_err(|_| error("invalid_data", "接口配置版本或内容无效"))
            })
            .await
            .map_err(|_| error("storage_failed", "无法解密接口配置"))?
    }

    pub async fn list(&self, request: ListCollectionNodesRequest) -> AppResult<CollectionNodePage> {
        let _operation = self.admit()?;
        if request.limit == 0 || request.limit > MAX_PAGE || request.offset > MAX_NODES as u32 {
            return Err(error("invalid_page", "目录分页范围无效"));
        }
        if let Some(id) = &request.parent_id {
            validate_id(id)?;
            if !self.node(id).await?.kind.is_container() {
                return Err(error("invalid_parent", "接口不能包含子节点"));
            }
        }
        let total: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM api_collection_nodes WHERE parent_id IS ?")
                .bind(&request.parent_id)
                .fetch_one(self.pool()?)
                .await
                .map_err(storage)?;
        let rows = sqlx::query("SELECT n.id,n.collection_id,n.parent_id,n.kind,n.name,n.method,n.position,n.revision,(SELECT COUNT(*) FROM api_collection_nodes c WHERE c.parent_id=n.id) AS child_count FROM api_collection_nodes n WHERE n.parent_id IS ? ORDER BY n.position,n.id LIMIT ? OFFSET ?")
            .bind(&request.parent_id).bind(i64::from(request.limit)).bind(i64::from(request.offset)).fetch_all(self.pool()?).await.map_err(storage)?;
        let items: Vec<_> = rows.iter().map(parse_node).collect::<AppResult<_>>()?;
        let end = request.offset + items.len() as u32;
        Ok(CollectionNodePage {
            items,
            total: total as u32,
            next_offset: (end < total as u32).then_some(end),
        })
    }

    async fn node(&self, id: &str) -> AppResult<CollectionNode> {
        validate_id(id)?;
        let row = sqlx::query("SELECT n.id,n.collection_id,n.parent_id,n.kind,n.name,n.method,n.position,n.revision,(SELECT COUNT(*) FROM api_collection_nodes c WHERE c.parent_id=n.id) AS child_count FROM api_collection_nodes n WHERE n.id=?")
        .bind(id)
        .fetch_optional(self.pool()?)
        .await
        .map_err(storage)?
        .ok_or_else(|| error("not_found", "集合节点不存在或已删除"))?;
        parse_node(&row)
    }

    pub async fn get(&self, id: &str) -> AppResult<CollectionDefinition> {
        let _operation = self.admit()?;
        self.definition(id).await
    }

    async fn payload(&self, id: &str) -> AppResult<(CollectionNode, DefinitionPayload)> {
        validate_id(id)?;
        let row = sqlx::query("SELECT n.id,n.collection_id,n.parent_id,n.kind,n.name,n.method,n.position,n.revision,(SELECT COUNT(*) FROM api_collection_nodes c WHERE c.parent_id=n.id) AS child_count,d.schema_version,d.protected_payload FROM api_collection_nodes n JOIN api_collection_definitions d ON d.node_id=n.id WHERE n.id=?")
            .bind(id).fetch_optional(self.pool()?).await.map_err(storage)?
            .ok_or_else(|| error("not_found", "集合节点不存在或已删除"))?;
        if row.try_get::<i64, _>("schema_version").map_err(storage)? != 1 {
            return Err(error("invalid_data", "接口配置版本不受支持"));
        }
        let node = parse_node(&row)?;
        let payload = self
            .decode(row.try_get("protected_payload").map_err(storage)?)
            .await?;
        validate_definition(node.kind, &payload)?;
        Ok((node, payload))
    }

    async fn definition(&self, id: &str) -> AppResult<CollectionDefinition> {
        let (node, payload) = self.payload(id).await?;
        let mut ancestors = Vec::new();
        let mut parent = node.parent_id.clone();
        while let Some(id) = parent {
            if ancestors.len() >= MAX_DEPTH {
                return Err(error("invalid_data", "目录祖先层级无效"));
            }
            let ancestor = self.node(&id).await?;
            parent = ancestor.parent_id.clone();
            ancestors.push(ancestor);
        }
        ancestors.reverse();
        Ok(CollectionDefinition {
            http: (node.kind == CollectionNodeKind::Http)
                .then(|| payload.http.unwrap_or_default().view()),
            websocket: (node.kind == CollectionNodeKind::Websocket)
                .then(|| payload.websocket.unwrap_or_default().view()),
            configuration: payload
                .configuration
                .unwrap_or_else(|| {
                    crate::modules::api_collections::configuration::StoredConfiguration::defaults(
                        node.kind,
                    )
                })
                .view(),
            node,
            ancestors,
            method: payload.method,
            url: payload.url,
        })
    }

    pub async fn create(&self, request: CreateCollectionNodeRequest) -> AppResult<CollectionNode> {
        let _operation = self.admit()?;
        validate_id(&request.id)?;
        validate_name(&request.name)?;
        if (request.kind == CollectionNodeKind::Collection) != request.parent_id.is_none() {
            return Err(error(
                "invalid_parent",
                "集合必须位于根目录，其他节点必须选择父级",
            ));
        }
        if let Some(id) = &request.parent_id {
            validate_id(id)?;
        }
        let _mutation = self
            .mutations
            .try_lock()
            .map_err(|_| error("busy", "目录正在更新，请稍后重试").retryable())?;
        // Both editors use node/row-bound secret drafts. Their UUID namespaces
        // must remain disjoint, including caller-supplied IDs from the WebView.
        match self.environment_node(&request.id).await {
            Ok(_) => return Err(error("invalid_id", "接口标识与环境变量集合冲突")),
            Err(cause) if cause.code == "collection.not_found" => {}
            Err(cause) => return Err(cause),
        }
        let duplicate = sqlx::query("SELECT n.id,n.collection_id,n.parent_id,n.kind,n.name,n.method,n.position,n.revision,(SELECT COUNT(*) FROM api_collection_nodes c WHERE c.parent_id=n.id) AS child_count FROM api_collection_nodes n WHERE n.id=?")
        .bind(&request.id)
        .fetch_optional(self.pool()?)
        .await
        .map_err(storage)?;
        if let Some(row) = duplicate {
            let existing = parse_node(&row)?;
            if existing.parent_id == request.parent_id
                && existing.kind == request.kind
                && existing.name == request.name
            {
                return Ok(existing);
            }
            return Err(error("mutation_conflict", "创建标识已用于其他目录操作"));
        }
        let (protected, protected_url) = self.encode(DefinitionPayload::default()).await?;
        let mut transaction = self.pool()?.begin().await.map_err(storage)?;
        let collection_id = if let Some(parent_id) = &request.parent_id {
            let mut cursor = parent_id.clone();
            let mut collection_id = None;
            for depth in 0..MAX_DEPTH {
                let row = sqlx::query(
                    "SELECT collection_id,parent_id,kind FROM api_collection_nodes WHERE id=?",
                )
                .bind(&cursor)
                .fetch_optional(&mut *transaction)
                .await
                .map_err(storage)?
                .ok_or_else(|| error("not_found", "父目录不存在或已删除"))?;
                let kind: String = row.try_get("kind").map_err(storage)?;
                if depth == 0 && kind != "collection" && kind != "folder" {
                    return Err(error("invalid_parent", "接口不能包含子节点"));
                }
                collection_id = Some(row.try_get::<String, _>("collection_id").map_err(storage)?);
                match row
                    .try_get::<Option<String>, _>("parent_id")
                    .map_err(storage)?
                {
                    Some(parent) => cursor = parent,
                    None => break,
                }
                if depth + 1 == MAX_DEPTH {
                    return Err(error("depth_limit", "文件夹层级超过 32 层上限"));
                }
            }
            let collection_id =
                collection_id.ok_or_else(|| error("invalid_parent", "父目录无效"))?;
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM api_collection_nodes WHERE collection_id=?",
            )
            .bind(&collection_id)
            .fetch_one(&mut *transaction)
            .await
            .map_err(storage)?;
            if count >= MAX_NODES {
                return Err(error("node_limit", "集合节点已达 10000 项上限"));
            }
            collection_id
        } else {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM api_collection_nodes WHERE parent_id IS NULL",
            )
            .fetch_one(&mut *transaction)
            .await
            .map_err(storage)?;
            if count >= MAX_COLLECTIONS {
                return Err(error("collection_limit", "集合已达 100 项上限"));
            }
            request.id.clone()
        };
        let position: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(position),-1)+1 FROM api_collection_nodes WHERE parent_id IS ?",
        )
        .bind(&request.parent_id)
        .fetch_one(&mut *transaction)
        .await
        .map_err(storage)?;
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query("INSERT INTO api_collection_nodes (id,collection_id,parent_id,kind,name,method,position,revision,created_at,updated_at) VALUES (?,?,?,?,?,?,?,1,?,?)")
            .bind(&request.id).bind(collection_id).bind(&request.parent_id).bind(request.kind.as_key()).bind(&request.name)
            .bind((request.kind == CollectionNodeKind::Http).then_some("GET")).bind(position).bind(&now).bind(&now)
            .execute(&mut *transaction).await.map_err(storage)?;
        sqlx::query("INSERT INTO api_collection_definitions (node_id,schema_version,protected_payload) VALUES (?,1,?)")
            .bind(&request.id).bind(protected).execute(&mut *transaction).await.map_err(storage)?;
        sqlx::query("INSERT INTO api_collection_urls (node_id,protected_url) VALUES (?,?)")
            .bind(&request.id)
            .bind(protected_url)
            .execute(&mut *transaction)
            .await
            .map_err(storage)?;
        transaction.commit().await.map_err(storage)?;
        self.node(&request.id).await
    }

    pub async fn save(
        &self,
        request: SaveCollectionDefinitionRequest,
    ) -> AppResult<CollectionDefinition> {
        let _operation = self.admit()?;
        validate_id(&request.node_id)?;
        validate_name(&request.name)?;
        let _mutation = self
            .mutations
            .try_lock()
            .map_err(|_| error("busy", "接口正在保存，请稍后重试").retryable())?;
        let (node, previous) = self.payload(&request.node_id).await?;
        let used_secrets: std::collections::HashSet<_> = request
            .configuration
            .parameters
            .iter()
            .chain(&request.configuration.headers)
            .filter_map(|row| row.secret_draft.clone())
            .chain(request.configuration.authorization.secret_draft.clone())
            .chain(request.http.as_ref().into_iter().flat_map(|http| {
                http.body
                    .form_data
                    .iter()
                    .filter_map(|row| row.secret_draft.clone())
            }))
            .collect();
        let used_file = request
            .http
            .as_ref()
            .and_then(|http| http.body.file.as_ref())
            .or_else(|| {
                request
                    .websocket
                    .as_ref()
                    .and_then(|ws| ws.message.file.as_ref())
            })
            .map(|file| file.id.clone());
        let websocket = self
            .materialize_websocket(&node, request.websocket, previous.websocket)
            .await?;
        let http = self
            .materialize_http(&node, request.http, previous.http)
            .await?;
        let configuration = self
            .materialize_configuration(&node, request.configuration, previous.configuration)
            .await?;
        let payload = DefinitionPayload {
            method: request.method,
            url: request.url,
            configuration: Some(configuration),
            http,
            websocket,
        };
        validate_definition(node.kind, &payload)?;
        if request.expected_revision == u32::MAX {
            return Err(error("revision_limit", "接口修订号已达到上限"));
        }
        let (protected, protected_url) = self.encode(payload).await?;
        let mut transaction = self.pool()?.begin().await.map_err(storage)?;
        let updated = sqlx::query("UPDATE api_collection_nodes SET name=?,method=?,revision=revision+1,updated_at=? WHERE id=? AND revision=?")
            .bind(request.name).bind((node.kind == CollectionNodeKind::Http).then(|| request.method.wire_method().as_str().to_owned()))
            .bind(chrono::Utc::now().to_rfc3339()).bind(&request.node_id).bind(i64::from(request.expected_revision))
            .execute(&mut *transaction).await.map_err(storage)?;
        if updated.rows_affected() != 1 {
            return Err(error(
                "revision_conflict",
                "接口已在其他位置更新，请重新加载后保存",
            ));
        }
        sqlx::query("UPDATE api_collection_definitions SET protected_payload=? WHERE node_id=?")
            .bind(protected)
            .bind(&request.node_id)
            .execute(&mut *transaction)
            .await
            .map_err(storage)?;
        sqlx::query("INSERT INTO api_collection_urls (node_id,protected_url) VALUES (?,?) ON CONFLICT(node_id) DO UPDATE SET protected_url=excluded.protected_url")
            .bind(&request.node_id).bind(protected_url).execute(&mut *transaction).await.map_err(storage)?;
        transaction.commit().await.map_err(storage)?;
        self.forget_secret_ids(&used_secrets)?;
        if let Some(id) = used_file {
            self.file_grants.consume(&request.node_id, &id);
        }
        self.definition(&request.node_id).await
    }
}

fn parse_node(row: &SqliteRow) -> AppResult<CollectionNode> {
    let kind: String = row.try_get("kind").map_err(storage)?;
    let kind = match kind.as_str() {
        "collection" => CollectionNodeKind::Collection,
        "folder" => CollectionNodeKind::Folder,
        "http" => CollectionNodeKind::Http,
        "websocket" => CollectionNodeKind::Websocket,
        _ => return Err(error("invalid_data", "集合节点类型无效")),
    };
    let method = row
        .try_get::<Option<String>, _>("method")
        .map_err(storage)?
        .map(|value| {
            serde_json::from_value::<CollectionHttpMethod>(serde_json::Value::String(value))
                .map_err(|_| error("invalid_data", "请求方法无效"))
        })
        .transpose()?;
    let number = |name| {
        row.try_get::<i64, _>(name)
            .map_err(storage)
            .and_then(|value| {
                u32::try_from(value).map_err(|_| error("invalid_data", "节点版本或排序无效"))
            })
    };
    Ok(CollectionNode {
        id: row.try_get("id").map_err(storage)?,
        collection_id: row.try_get("collection_id").map_err(storage)?,
        parent_id: row.try_get("parent_id").map_err(storage)?,
        kind,
        name: row.try_get("name").map_err(storage)?,
        method,
        position: number("position")?,
        revision: number("revision")?,
        child_count: number("child_count")?,
    })
}

fn storage(cause: sqlx::Error) -> AppErrorDto {
    if let sqlx::Error::Database(database) = &cause {
        if database.is_unique_violation() {
            return error("name_conflict", "当前目录中已存在同名节点");
        }
        if database.code().as_deref() == Some("5") {
            return error("storage_busy", "集合存储繁忙，请稍后重试").retryable();
        }
    }
    tracing::error!(error = %cause, "collection repository operation failed");
    error("storage_failed", "无法读取或保存集合，请保留修改后重试")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::protection::TestDataProtector;

    async fn fixture() -> (tempfile::TempDir, Persistence, ApiCollectionRepository) {
        let directory = tempfile::tempdir().unwrap();
        let persistence = Persistence::for_test(
            &directory.path().join("collections.db"),
            Arc::new(TestDataProtector),
        )
        .await;
        assert!(persistence.is_available());
        let repository = ApiCollectionRepository::new(&persistence, Arc::new(Semaphore::new(4)));
        (directory, persistence, repository)
    }

    fn request(
        parent: Option<&str>,
        kind: CollectionNodeKind,
        name: &str,
    ) -> CreateCollectionNodeRequest {
        CreateCollectionNodeRequest {
            id: uuid::Uuid::new_v4().to_string(),
            parent_id: parent.map(str::to_owned),
            kind,
            name: name.into(),
        }
    }

    async fn root(repository: &ApiCollectionRepository) -> CollectionNode {
        repository
            .create(request(None, CollectionNodeKind::Collection, "集合"))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn hierarchy_saves_protected_definition_and_restores_after_reopen() {
        let (directory, persistence, repository) = fixture().await;
        let root = root(&repository).await;
        let folder = repository
            .create(request(Some(&root.id), CollectionNodeKind::Folder, "一级"))
            .await
            .unwrap();
        let nested = repository
            .create(request(
                Some(&folder.id),
                CollectionNodeKind::Folder,
                "二级",
            ))
            .await
            .unwrap();
        let http = repository
            .create(request(Some(&nested.id), CollectionNodeKind::Http, "请求"))
            .await
            .unwrap();
        let saved = repository
            .save(SaveCollectionDefinitionRequest {
            websocket: None, http: None,
            configuration: crate::modules::api_collections::configuration::CollectionConfiguration::defaults(CollectionNodeKind::Http),
                node_id: http.id.clone(),
                expected_revision: 1,
                name: "已保存请求".into(),
                method: CollectionHttpMethod::Post,
                url: "http://127.0.0.1/a?key=sensitive-fixture".into(),
            })
            .await
            .unwrap();
        assert_eq!(saved.node.revision, 2);
        assert_eq!(
            saved
                .ancestors
                .iter()
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>(),
            ["集合", "一级", "二级"]
        );
        let bytes: Vec<u8> = sqlx::query_scalar(
            "SELECT protected_payload FROM api_collection_definitions WHERE node_id=?",
        )
        .bind(&http.id)
        .fetch_one(repository.pool().unwrap())
        .await
        .unwrap();
        assert!(
            !bytes
                .windows(b"sensitive-fixture".len())
                .any(|bytes| bytes == b"sensitive-fixture")
        );
        persistence.close().await;
        let reopened = Persistence::for_test(
            &directory.path().join("collections.db"),
            Arc::new(TestDataProtector),
        )
        .await;
        let restored = ApiCollectionRepository::new(&reopened, Arc::new(Semaphore::new(4)))
            .get(&http.id)
            .await
            .unwrap();
        assert_eq!(restored.url, saved.url);
        assert_eq!(restored.method, CollectionHttpMethod::Post);
        reopened.close().await;
    }

    #[tokio::test]
    async fn creation_is_idempotent_and_rejects_conflicting_identity_and_sibling_name() {
        let (_directory, persistence, repository) = fixture().await;
        let root = root(&repository).await;
        let mut create = request(Some(&root.id), CollectionNodeKind::Http, "API");
        let first = repository.create(create.clone()).await.unwrap();
        assert_eq!(
            repository.create(create.clone()).await.unwrap().id,
            first.id
        );
        create.name = "other".into();
        assert_eq!(
            repository.create(create).await.unwrap_err().code,
            "collection.mutation_conflict"
        );
        assert_eq!(
            repository
                .create(request(Some(&root.id), CollectionNodeKind::Http, "api"))
                .await
                .unwrap_err()
                .code,
            "collection.name_conflict"
        );
        persistence.close().await;
    }

    #[tokio::test]
    async fn invalid_parent_ids_and_pages_are_rejected() {
        let (_directory, persistence, repository) = fixture().await;
        let root = root(&repository).await;
        let http = repository
            .create(request(Some(&root.id), CollectionNodeKind::Http, "请求"))
            .await
            .unwrap();
        assert_eq!(
            repository
                .create(request(Some(&http.id), CollectionNodeKind::Folder, "非法"))
                .await
                .unwrap_err()
                .code,
            "collection.invalid_parent"
        );
        assert_eq!(
            repository
                .create(request(None, CollectionNodeKind::Http, "非法"))
                .await
                .unwrap_err()
                .code,
            "collection.invalid_parent"
        );
        assert_eq!(
            repository.get("../other").await.unwrap_err().code,
            "collection.invalid_id"
        );
        assert_eq!(
            repository
                .list(ListCollectionNodesRequest {
                    parent_id: None,
                    offset: 0,
                    limit: 201
                })
                .await
                .unwrap_err()
                .code,
            "collection.invalid_page"
        );
        persistence.close().await;
    }

    #[tokio::test]
    async fn stale_revision_and_failed_definition_write_do_not_overwrite_saved_data() {
        let (_directory, persistence, repository) = fixture().await;
        let root = root(&repository).await;
        let http = repository
            .create(request(Some(&root.id), CollectionNodeKind::Http, "原名称"))
            .await
            .unwrap();
        let save = |revision| SaveCollectionDefinitionRequest {
            websocket: None,
            http: None,
            configuration:
                crate::modules::api_collections::configuration::CollectionConfiguration::defaults(
                    CollectionNodeKind::Http,
                ),
            node_id: http.id.clone(),
            expected_revision: revision,
            name: "新名称".into(),
            method: CollectionHttpMethod::Post,
            url: "http://localhost/a".into(),
        };
        assert_eq!(
            repository.save(save(8)).await.unwrap_err().code,
            "collection.revision_conflict"
        );
        sqlx::query("CREATE TRIGGER fail_collection_write BEFORE UPDATE ON api_collection_definitions BEGIN SELECT RAISE(ABORT,'fixture failure'); END").execute(repository.pool().unwrap()).await.unwrap();
        assert_eq!(
            repository.save(save(1)).await.unwrap_err().code,
            "collection.storage_failed"
        );
        let unchanged = repository.get(&http.id).await.unwrap();
        assert_eq!(unchanged.node.name, "原名称");
        assert_eq!(unchanged.node.revision, 1);
        assert_eq!(unchanged.method, CollectionHttpMethod::Get);
        persistence.close().await;
    }

    #[tokio::test]
    async fn maximum_depth_is_enforced_and_mutation_queue_is_bounded() {
        let (_directory, persistence, repository) = fixture().await;
        let root = root(&repository).await;
        let mut parent = root.id;
        for index in 0..MAX_DEPTH {
            parent = repository
                .create(request(
                    Some(&parent),
                    CollectionNodeKind::Folder,
                    &format!("层{index}"),
                ))
                .await
                .unwrap()
                .id;
        }
        assert_eq!(
            repository
                .create(request(Some(&parent), CollectionNodeKind::Http, "超限"))
                .await
                .unwrap_err()
                .code,
            "collection.depth_limit"
        );
        let _guard = repository.mutations.lock().await;
        assert_eq!(
            repository
                .create(request(None, CollectionNodeKind::Collection, "并发"))
                .await
                .unwrap_err()
                .code,
            "collection.busy"
        );
        persistence.close().await;
    }

    #[tokio::test]
    async fn admission_rejects_excess_commands_without_an_unbounded_pool_queue() {
        let (_directory, persistence, repository) = fixture().await;
        let root = root(&repository).await;
        let held = repository
            .operations
            .clone()
            .try_acquire_many_owned(MAX_OPERATIONS as u32)
            .unwrap();
        assert_eq!(
            repository.get(&root.id).await.unwrap_err().code,
            "collection.busy"
        );
        assert_eq!(
            repository
                .list(ListCollectionNodesRequest {
                    parent_id: None,
                    offset: 0,
                    limit: 50
                })
                .await
                .unwrap_err()
                .code,
            "collection.busy"
        );
        drop(held);
        assert_eq!(repository.get(&root.id).await.unwrap().node.id, root.id);
        assert_eq!(repository.operations.available_permits(), MAX_OPERATIONS);
        repository.shutdown();
        assert_eq!(
            repository.get(&root.id).await.unwrap_err().code,
            "collection.closing"
        );
        persistence.close().await;
    }
}
