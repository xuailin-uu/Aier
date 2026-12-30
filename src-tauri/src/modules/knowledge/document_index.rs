use super::{
    documents::{KnowledgeDocument, document_error},
    settings::KnowledgeSettings,
};
use crate::{
    error::AppResult,
    infrastructure::{
        ai_repository::AiRepository, knowledge_vector_repository as postgres,
        vector_database_repository::VectorDatabaseRepository,
    },
    modules::{
        ai::domain::AiModelPurpose,
        vector_databases::domain::{
            VectorDatabaseConnection, VectorDatabaseEngine, VectorDatabaseTestStatus,
        },
    },
};
use futures::StreamExt;
use reqwest::{Client, Method};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

mod revision;
pub(super) use revision::{Publication, preprocessing, read_reusable};
mod search;
pub(super) use search::score_chunks;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocumentIndexTarget {
    pub url: String,
    pub collection: String,
    /// Non-secret connection snapshot keeps cleanup tied to the original target.
    /// Missing on older Qdrant documents, which retain their original URL and collection.
    #[serde(default)]
    pub connection: Option<VectorDatabaseConnection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<IndexRevision>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndexRevision {
    pub model_revision: String,
    pub dimensions: u32,
    pub offsets: Vec<std::ops::Range<usize>>,
    /// Source ranges keyed by child ordinal. Empty for ordinary and pre-hierarchy documents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<std::ops::Range<usize>>,
    #[serde(default)]
    pub publication: Publication,
}
impl DocumentIndexTarget {
    fn engine(&self) -> VectorDatabaseEngine {
        self.connection.as_ref().map_or(
            VectorDatabaseEngine::Qdrant,
            VectorDatabaseConnection::engine,
        )
    }
}

pub async fn bounded_json(response: reqwest::Response, limit: usize) -> AppResult<Value> {
    if !response.status().is_success() {
        return Err(document_error(
            "remote_failed",
            &format!(
                "远程服务返回 HTTP {}，请检查模型或向量存储配置",
                response.status().as_u16()
            ),
        ));
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk =
            chunk.map_err(|_| document_error("remote_read_failed", "无法读取远程服务响应"))?;
        if bytes.len() + chunk.len() > limit {
            return Err(document_error(
                "remote_response_limit",
                "远程服务响应超过预算",
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| document_error("remote_invalid_json", "远程服务返回无效数据"))
}

pub async fn resolve_target(
    storage: &VectorDatabaseRepository,
    settings: &KnowledgeSettings,
    id: &str,
) -> AppResult<DocumentIndexTarget> {
    let engine = match settings.storage.engine {
        Some(engine) => engine,
        None => storage
            .get_settings()
            .await?
            .default_engine
            .ok_or_else(|| document_error("storage_required", "请先在设置中配置默认向量数据库"))?,
    };
    let config = storage
        .get_config(engine)
        .await?
        .ok_or_else(|| document_error("storage_required", "向量存储配置不存在"))?;
    if !matches!(
        config.test_status,
        VectorDatabaseTestStatus::Healthy | VectorDatabaseTestStatus::Warning
    ) {
        return Err(document_error(
            "storage_changed",
            "请先在向量数据库设置中成功测试连接并保存",
        ));
    }
    target_from_connection(config.connection, id)
}
fn resource_name(prefix: &str, id: &str, uppercase: bool) -> String {
    let prefix: String = prefix
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(64)
        .collect();
    format!(
        "{}{}_{}",
        if uppercase { "Dt" } else { "dt" },
        prefix,
        id.replace('-', "")
    )
}
pub(super) fn target_from_connection(
    connection: VectorDatabaseConnection,
    id: &str,
) -> AppResult<DocumentIndexTarget> {
    let id = uuid::Uuid::parse_str(id)
        .map_err(|_| document_error("invalid_target", "文档标识无效"))?
        .to_string();
    let (url, collection) = match &connection {
        VectorDatabaseConnection::PostgreSql { .. } => {
            (String::new(), format!("dt_{}", id.replace('-', "")))
        }
        VectorDatabaseConnection::Qdrant {
            host,
            port,
            use_tls,
            collection_prefix,
            ..
        } => {
            let host = if host.contains(':') && !host.starts_with('[') {
                format!("[{host}]")
            } else {
                host.clone()
            };
            (
                format!(
                    "{}://{}:{}",
                    if *use_tls { "https" } else { "http" },
                    host,
                    port.unwrap_or(if *use_tls { 443 } else { 6333 })
                ),
                format!("{}dt_{}", collection_prefix, id.replace('-', "")),
            )
        }
        VectorDatabaseConnection::Milvus {
            address,
            collection_name,
            ..
        } => (address.clone(), resource_name(collection_name, &id, false)),
        VectorDatabaseConnection::Weaviate {
            host,
            schema,
            collection_prefix,
            ..
        } => (
            format!("{}://{host}", schema.map_or("http", |s| s.as_str())),
            resource_name(collection_prefix, &id, true),
        ),
        VectorDatabaseConnection::Elasticsearch {
            addr, index_name, ..
        } => (
            addr.clone(),
            resource_name(index_name, &id, false).to_ascii_lowercase(),
        ),
    };
    Ok(DocumentIndexTarget {
        url,
        collection,
        connection: Some(connection),
        index: None,
    })
}

async fn http(
    client: &Client,
    storage: &VectorDatabaseRepository,
    target: &DocumentIndexTarget,
    method: Method,
    path: &str,
    body: Option<Value>,
    ndjson: Option<String>,
) -> AppResult<Value> {
    let read_batch = target.engine() == VectorDatabaseEngine::Qdrant
        && method == Method::POST
        && path.ends_with("/points");
    let deleting = method == Method::DELETE;
    let mut request = client.request(
        method,
        format!("{}{}", target.url.trim_end_matches('/'), path),
    );
    if let Some(secret) = storage.secret(target.engine()).await? {
        request = match &target.connection {
            Some(VectorDatabaseConnection::Milvus { username, .. }) => {
                request.bearer_auth(format!("{username}:{}", secret.as_str()))
            }
            Some(VectorDatabaseConnection::Elasticsearch { username, .. }) => {
                request.basic_auth(username, Some(secret.as_str()))
            }
            Some(VectorDatabaseConnection::Weaviate { .. }) => request.bearer_auth(secret.as_str()),
            _ => request.header("api-key", secret.as_str()),
        };
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    if let Some(body) = ndjson {
        request = request
            .header("content-type", "application/x-ndjson")
            .body(body);
    }
    let response = request
        .send()
        .await
        .map_err(|_| document_error("storage_unreachable", "无法连接所选向量存储"))?;
    if deleting && response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Value::Null);
    }
    if matches!(
        response.status(),
        reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN
    ) {
        return Err(document_error(
            "storage_permission_denied",
            "向量存储拒绝了该操作，请检查凭据及创建、写入、删除权限",
        ));
    }
    let value = bounded_json(
        response,
        if read_batch {
            16 * 1024 * 1024
        } else {
            256 * 1024
        },
    )
    .await?;
    if target.engine() == VectorDatabaseEngine::Milvus
        && value.get("code").and_then(Value::as_i64) != Some(0)
    {
        return Err(document_error(
            "storage_operation_failed",
            "Milvus 操作失败，请检查数据库、权限与集合配置",
        ));
    }
    Ok(value)
}

fn milvus_body(target: &DocumentIndexTarget) -> Value {
    let database = match &target.connection {
        Some(VectorDatabaseConnection::Milvus { database, .. }) => database.as_str(),
        _ => "",
    };
    json!({"dbName": if database.is_empty() {"default"} else {database}, "collectionName":target.collection})
}
pub async fn create(
    client: &Client,
    storage: &VectorDatabaseRepository,
    target: &DocumentIndexTarget,
    dimensions: u32,
) -> AppResult<()> {
    let resource = &target.collection;
    match target.engine() {
        VectorDatabaseEngine::PostgreSql => {
            let secret = storage.secret(VectorDatabaseEngine::PostgreSql).await?;
            return postgres::create(target, secret.as_deref().map(|s| s.as_str()), dimensions)
                .await;
        }
        VectorDatabaseEngine::Qdrant => {
            let mut body = json!({"vectors":{"size":dimensions,"distance":"Cosine"}});
            if let Some(VectorDatabaseConnection::Qdrant {
                shard_number,
                replication_factor,
                ..
            }) = &target.connection
            {
                if let Some(value) = shard_number {
                    body["shard_number"] = json!(value);
                }
                if let Some(value) = replication_factor {
                    body["replication_factor"] = json!(value);
                }
            }
            http(
                client,
                storage,
                target,
                Method::PUT,
                &format!("/collections/{resource}"),
                Some(body),
                None,
            )
            .await?;
        }
        VectorDatabaseEngine::Milvus => {
            let mut body = milvus_body(target);
            body["dimension"] = json!(dimensions);
            body["metricType"] = json!("COSINE");
            body["autoID"] = json!(false);
            body["idType"] = json!("Int64");
            body["primaryFieldName"] = json!("id");
            body["vectorFieldName"] = json!("vector");
            body["params"] = json!({"enableDynamicField":true});
            if let Some(VectorDatabaseConnection::Milvus {
                shards_num: Some(shards),
                ..
            }) = &target.connection
            {
                body["params"]["shardsNum"] = json!(shards);
            }
            http(
                client,
                storage,
                target,
                Method::POST,
                "/v2/vectordb/collections/create",
                Some(body),
                None,
            )
            .await?;
        }
        VectorDatabaseEngine::Weaviate => {
            let mut body = json!({"class":resource,"vectorizer":"none","vectorIndexConfig":{"distance":"cosine"},"properties":[{"name":"text","dataType":["text"]},{"name":"documentId","dataType":["text"]},{"name":"knowledgeBaseId","dataType":["text"]}]});
            if let Some(VectorDatabaseConnection::Weaviate {
                desire_shard_count,
                replication_factor,
                ..
            }) = &target.connection
            {
                if let Some(value) = desire_shard_count {
                    body["shardingConfig"] = json!({"desiredCount":value});
                }
                if let Some(value) = replication_factor {
                    body["replicationConfig"] = json!({"factor":value});
                }
            }
            http(
                client,
                storage,
                target,
                Method::POST,
                "/v1/schema",
                Some(body),
                None,
            )
            .await?;
        }
        VectorDatabaseEngine::Elasticsearch => {
            let mut body = json!({"mappings":{"properties":{"text":{"type":"text"},"documentId":{"type":"keyword"},"knowledgeBaseId":{"type":"keyword"},"vector":{"type":"dense_vector","dims":dimensions,"index":dimensions <= 4096}}}});
            if let Some(VectorDatabaseConnection::Elasticsearch {
                number_of_shards,
                number_of_replicas,
                ..
            }) = &target.connection
            {
                let mut settings = json!({});
                if let Some(value) = number_of_shards {
                    settings["number_of_shards"] = json!(value);
                }
                if let Some(value) = number_of_replicas {
                    settings["number_of_replicas"] = json!(value);
                }
                body["settings"] = settings;
            }
            http(
                client,
                storage,
                target,
                Method::PUT,
                &format!("/{resource}"),
                Some(body),
                None,
            )
            .await?;
        }
    }
    Ok(())
}
fn object_id(document: &str, index: usize) -> String {
    let digest = Sha256::digest(format!("{document}:{index}"));
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes).to_string()
}
pub async fn write(
    client: &Client,
    storage: &VectorDatabaseRepository,
    target: &DocumentIndexTarget,
    document: &KnowledgeDocument,
    offset: usize,
    texts: &[String],
    vectors: &[Vec<f32>],
) -> AppResult<()> {
    if texts.len() != vectors.len() || texts.is_empty() {
        return Err(document_error("invalid_batch", "向量批次与分块数量不一致"));
    }
    let resource = &target.collection;
    match target.engine() {
        VectorDatabaseEngine::PostgreSql => {
            let secret = storage.secret(VectorDatabaseEngine::PostgreSql).await?;
            return postgres::write(
                target,
                secret.as_deref().map(|s| s.as_str()),
                &document.knowledge_base_id,
                &document.id,
                offset,
                texts,
                vectors,
            )
            .await;
        }
        VectorDatabaseEngine::Qdrant => {
            let points: Vec<_> = texts.iter().zip(vectors).enumerate().map(|(i,(text,vector))| json!({"id":offset+i,"vector":vector,"payload":{"text":text,"documentId":document.id,"knowledgeBaseId":document.knowledge_base_id}})).collect();
            http(
                client,
                storage,
                target,
                Method::PUT,
                &format!("/collections/{resource}/points?wait=true"),
                Some(json!({"points":points})),
                None,
            )
            .await?;
        }
        VectorDatabaseEngine::Milvus => {
            let mut body = milvus_body(target);
            body["data"] = json!(texts.iter().zip(vectors).enumerate().map(|(i,(text,vector))| json!({"id":offset+i,"vector":vector,"text":text,"documentId":document.id,"knowledgeBaseId":document.knowledge_base_id})).collect::<Vec<_>>());
            let value = http(
                client,
                storage,
                target,
                Method::POST,
                "/v2/vectordb/entities/upsert",
                Some(body),
                None,
            )
            .await?;
            if value.pointer("/data/upsertCount").and_then(Value::as_u64)
                != Some(texts.len() as u64)
            {
                return Err(document_error(
                    "storage_partial_write",
                    "Milvus 未确认全部向量写入",
                ));
            }
        }
        VectorDatabaseEngine::Weaviate => {
            let objects: Vec<_> = texts.iter().zip(vectors).enumerate().map(|(i,(text,vector))| json!({"class":resource,"id":object_id(&document.id, offset+i),"vector":vector,"properties":{"text":text,"documentId":document.id,"knowledgeBaseId":document.knowledge_base_id}})).collect();
            let value = http(
                client,
                storage,
                target,
                Method::POST,
                "/v1/batch/objects",
                Some(json!({"objects":objects})),
                None,
            )
            .await?;
            if !value.as_array().is_some_and(|rows| {
                rows.len() == texts.len()
                    && rows.iter().all(|row| {
                        row.pointer("/result/status").and_then(Value::as_str) == Some("SUCCESS")
                    })
            }) {
                return Err(document_error(
                    "storage_partial_write",
                    "Weaviate 未确认全部向量写入",
                ));
            }
        }
        VectorDatabaseEngine::Elasticsearch => {
            let mut body = String::new();
            for (i, (text, vector)) in texts.iter().zip(vectors).enumerate() {
                body.push_str(
                    &json!({"index":{"_index":resource,"_id":(offset+i).to_string()}}).to_string(),
                );
                body.push('\n');
                body.push_str(&json!({"text":text,"vector":vector,"documentId":document.id,"knowledgeBaseId":document.knowledge_base_id}).to_string());
                body.push('\n');
            }
            let value = http(
                client,
                storage,
                target,
                Method::POST,
                "/_bulk?refresh=wait_for",
                None,
                Some(body),
            )
            .await?;
            if value.get("errors").and_then(Value::as_bool) != Some(false)
                || !value
                    .get("items")
                    .and_then(Value::as_array)
                    .is_some_and(|rows| {
                        rows.len() == texts.len()
                            && rows.iter().all(|row| {
                                row.pointer("/index/status")
                                    .and_then(Value::as_u64)
                                    .is_some_and(|status| (200..300).contains(&status))
                            })
                    })
            {
                return Err(document_error(
                    "storage_partial_write",
                    "Elasticsearch 存在向量写入失败的分块",
                ));
            }
        }
    }
    Ok(())
}
pub async fn delete(
    client: &Client,
    storage: &VectorDatabaseRepository,
    target: &DocumentIndexTarget,
) -> AppResult<()> {
    let resource = &target.collection;
    match target.engine() {
        VectorDatabaseEngine::PostgreSql => {
            let secret = storage.secret(VectorDatabaseEngine::PostgreSql).await?;
            postgres::delete(target, secret.as_deref().map(|s| s.as_str())).await?;
        }
        VectorDatabaseEngine::Qdrant => {
            http(
                client,
                storage,
                target,
                Method::DELETE,
                &format!("/collections/{resource}"),
                None,
                None,
            )
            .await?;
        }
        VectorDatabaseEngine::Milvus => {
            let body = milvus_body(target);
            let exists = http(
                client,
                storage,
                target,
                Method::POST,
                "/v2/vectordb/collections/has",
                Some(body.clone()),
                None,
            )
            .await?;
            match exists.pointer("/data/has").and_then(Value::as_bool) {
                Some(false) => (),
                Some(true) => {
                    http(
                        client,
                        storage,
                        target,
                        Method::POST,
                        "/v2/vectordb/collections/drop",
                        Some(body),
                        None,
                    )
                    .await?;
                }
                None => {
                    return Err(document_error(
                        "storage_invalid_response",
                        "Milvus 返回了无效的集合状态",
                    ));
                }
            }
        }
        VectorDatabaseEngine::Weaviate => {
            http(
                client,
                storage,
                target,
                Method::DELETE,
                &format!("/v1/schema/{resource}"),
                None,
                None,
            )
            .await?;
        }
        VectorDatabaseEngine::Elasticsearch => {
            http(
                client,
                storage,
                target,
                Method::DELETE,
                &format!("/{resource}"),
                None,
                None,
            )
            .await?;
        }
    }
    Ok(())
}
pub(super) async fn model_revision(
    models: &AiRepository,
    id: &str,
    purpose: AiModelPurpose,
) -> AppResult<String> {
    let model = models.get_model(id).await?;
    if model.purpose != purpose {
        return Err(document_error(
            "model_category_mismatch",
            "所选模型不支持此检索用途",
        ));
    }
    let provider = models.get_provider(&model.provider_id).await?;
    Ok(revision(&provider, &model.model_id))
}

// A label or credential change does not invalidate vectors, an endpoint or model change does.
pub(super) fn revision(
    provider: &crate::modules::ai::domain::AiProvider,
    model_id: &str,
) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!(
            "{}\n{}\n{}",
            provider.id, provider.base_url, model_id
        ))
    )
}

pub async fn embed(
    client: &Client,
    models: &AiRepository,
    settings: &KnowledgeSettings,
    texts: &[&str],
    expected_revision: &str,
) -> AppResult<Vec<Vec<f32>>> {
    let model_id = settings.models.embedding_model_id.as_ref().ok_or_else(|| {
        document_error("embedding_required", "请先配置知识库 Embedding 模型与维度")
    })?;
    let dimensions = settings
        .models
        .embedding_dimensions
        .ok_or_else(|| document_error("embedding_required", "请先选择 Embedding 维度"))?
        as usize;
    let model = models.get_model(model_id).await?;
    if model.purpose != AiModelPurpose::Embedding {
        return Err(document_error("embedding_required", "所选模型不支持向量化"));
    }
    let credentials = models
        .provider_credentials_for_key(&model.provider_id, model.api_key_id.as_deref())
        .await?;
    if revision(&credentials.provider, &model.model_id) != expected_revision {
        return Err(document_error(
            "model_changed",
            "向量模型已改变，请重新选择并检查文档索引",
        ));
    }
    let request = client
        .post(format!(
            "{}/embeddings",
            credentials.provider.base_url.trim_end_matches('/')
        ))
        .bearer_auth(credentials.api_key.as_str())
        .json(&json!({ "model": model.model_id, "input": texts }));
    let request = if credentials.provider.api_format
        == crate::modules::ai::domain::AiApiFormat::AnthropicMessages
    {
        request
            .header("x-api-key", credentials.api_key.as_str())
            .header("anthropic-version", "2023-06-01")
    } else {
        request
    };
    let response = request
        .send()
        .await
        .map_err(|_| document_error("embedding_unreachable", "无法连接 Embedding 模型"))?;
    let value = bounded_json(response, 16 * 1024 * 1024).await?;
    decode_embeddings(&value, texts.len(), dimensions)
}

fn decode_embeddings(value: &Value, count: usize, dimensions: usize) -> AppResult<Vec<Vec<f32>>> {
    let rows = value
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| value.as_array())
        .ok_or_else(|| document_error("embedding_response", "Embedding 响应格式无效"))?;
    if rows.len() != count {
        return Err(document_error(
            "embedding_response",
            "Embedding 返回数量与分块数量不一致",
        ));
    }
    let mut vectors = vec![None; count];
    for (position, row) in rows.iter().enumerate() {
        let index = match row.get("index") {
            None => position,
            Some(value) => value
                .as_u64()
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| document_error("embedding_response", "Embedding 序号无效"))?,
        };
        if index >= vectors.len() || vectors[index].is_some() {
            return Err(document_error(
                "embedding_response",
                "Embedding 返回重复或越界序号",
            ));
        }
        let values = row
            .get("embedding")
            .and_then(Value::as_array)
            .ok_or_else(|| document_error("embedding_response", "Embedding 向量无效"))?;
        let values = if values.first().is_some_and(Value::is_array) {
            if values.len() != 1 {
                return Err(document_error(
                    "embedding_response",
                    "Embedding 返回多个嵌套向量，无法匹配分块",
                ));
            }
            values[0]
                .as_array()
                .ok_or_else(|| document_error("embedding_response", "Embedding 向量无效"))?
        } else {
            values
        };
        if values.len() != dimensions {
            return Err(document_error(
                "embedding_dimensions",
                &format!(
                    "Embedding 返回 {} 维，知识库配置为 {} 维，请更新维度配置后重建知识",
                    values.len(),
                    dimensions
                ),
            ));
        }
        let vector: AppResult<Vec<f32>> = values
            .iter()
            .map(|v| {
                v.as_f64()
                    .filter(|n| n.is_finite() && n.abs() <= f32::MAX as f64)
                    .map(|n| n as f32)
                    .ok_or_else(|| document_error("embedding_response", "Embedding 包含无效数值"))
            })
            .collect();
        vectors[index] = Some(vector?);
    }
    vectors
        .into_iter()
        .map(|v| v.ok_or_else(|| document_error("embedding_response", "Embedding 响应缺少向量")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedding_decodes_openai_order_and_legacy_llama_cpp() {
        assert_eq!(
            decode_embeddings(
                &json!({"data":[{"index":1,"embedding":[3,4]},{"index":0,"embedding":[1,2]}]}),
                2,
                2
            )
            .unwrap(),
            vec![vec![1.0, 2.0], vec![3.0, 4.0]]
        );
        assert_eq!(
            decode_embeddings(&json!([{"embedding":[[1,2]]}]), 1, 2).unwrap(),
            vec![vec![1.0, 2.0]]
        );
        assert_eq!(
            decode_embeddings(&json!({"data":[{"embedding":[1,2]}]}), 1, 2).unwrap(),
            vec![vec![1.0, 2.0]]
        );
    }
    #[test]
    fn embedding_rejects_mismatch_duplicate_and_invalid_values() {
        let error = decode_embeddings(&json!({"data":[{"embedding":[1,2]}]}), 1, 3).unwrap_err();
        assert_eq!(error.code, "knowledge.document.embedding_dimensions");
        assert!(error.message.contains("2 维"));
        assert!(error.message.contains("3 维"));
        assert!(
            decode_embeddings(
                &json!({"data":[{"index":0,"embedding":[1]},{"index":0,"embedding":[2]}]}),
                2,
                1
            )
            .is_err()
        );
        assert!(decode_embeddings(&json!({"data":[{"embedding":["bad"]}]}), 1, 1).is_err());
        assert!(decode_embeddings(&json!({"data":[]}), 1, 1).is_err());
        assert!(decode_embeddings(&json!({"data":[{"index":-1,"embedding":[1]}]}), 1, 1).is_err());
        assert!(decode_embeddings(&json!([{"embedding":[[1],[2]]}]), 1, 1).is_err());
    }

    use crate::{
        infrastructure::{database::Persistence, protection::DataProtector},
        modules::{
            knowledge::documents::KnowledgeDocumentStatus,
            parser_engines::domain::ParserEngineKind,
            vector_databases::domain::VectorDatabaseTestResult,
        },
    };
    use std::{sync::Arc, time::Duration};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    struct Protector;
    impl DataProtector for Protector {
        fn protect(&self, v: &[u8]) -> AppResult<Vec<u8>> {
            Ok(v.to_vec())
        }
        fn unprotect(&self, v: &[u8]) -> AppResult<Vec<u8>> {
            Ok(v.to_vec())
        }
        fn is_available(&self) -> bool {
            true
        }
    }
    fn connection(
        engine: VectorDatabaseEngine,
        address: std::net::SocketAddr,
    ) -> VectorDatabaseConnection {
        match engine {
            VectorDatabaseEngine::Qdrant => VectorDatabaseConnection::Qdrant {
                host: "127.0.0.1".into(),
                port: Some(address.port()),
                use_tls: false,
                collection_prefix: "kb_".into(),
                shard_number: None,
                replication_factor: None,
            },
            VectorDatabaseEngine::Milvus => VectorDatabaseConnection::Milvus {
                address: format!("http://{address}"),
                database: "documents".into(),
                username: "root".into(),
                collection_name: "knowledge".into(),
                shards_num: None,
                replica_number: None,
            },
            VectorDatabaseEngine::Weaviate => VectorDatabaseConnection::Weaviate {
                host: address.to_string(),
                grpc_address: String::new(),
                schema: None,
                collection_prefix: "knowledge".into(),
                desire_shard_count: None,
                replication_factor: None,
            },
            VectorDatabaseEngine::Elasticsearch => VectorDatabaseConnection::Elasticsearch {
                addr: format!("http://{address}"),
                username: "elastic".into(),
                index_name: "knowledge".into(),
                number_of_shards: None,
                number_of_replicas: None,
            },
            VectorDatabaseEngine::PostgreSql => unreachable!(),
        }
    }
    fn document() -> KnowledgeDocument {
        KnowledgeDocument {
            id: uuid::Uuid::new_v4().to_string(),
            knowledge_base_id: uuid::Uuid::new_v4().to_string(),
            name: "规范.txt".into(),
            relative_path: "文件夹/规范.txt".into(),
            file_type: "txt".into(),
            tags: vec![],
            size: 3,
            status: KnowledgeDocumentStatus::Processing,
            stage: "embedding".into(),
            engine: ParserEngineKind::MarkItDown,
            error_code: None,
            error_message: None,
            chunk_count: 2,
            updated_at: String::new(),
        }
    }
    async fn read_request(socket: &mut tokio::net::TcpStream) -> String {
        let mut bytes = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let count = socket.read(&mut buffer).await.unwrap();
            if count == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..count]);
            assert!(bytes.len() < 1024 * 1024);
            if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                let header = String::from_utf8_lossy(&bytes[..end]);
                let length = header
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if bytes.len() >= end + 4 + length {
                    break;
                }
            }
        }
        String::from_utf8(bytes).unwrap()
    }
    async fn send(socket: &mut tokio::net::TcpStream, body: &Value) {
        let body = body.to_string();
        socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
    }
    async fn repository(
        persistence: &Persistence,
        config: &VectorDatabaseConnection,
    ) -> VectorDatabaseRepository {
        let storage = VectorDatabaseRepository::from_persistence(persistence);
        let receipt = VectorDatabaseTestResult {
            engine: config.engine(),
            status: VectorDatabaseTestStatus::Warning,
            latency_ms: 1,
            tested_at: chrono::Utc::now().to_rfc3339(),
            code: "test".into(),
            message: "已连接，隔离测试".into(),
            warnings: vec!["测试警告".into()],
            pgvector_version: None,
            receipt_id: uuid::Uuid::new_v4().to_string(),
        };
        storage
            .save_config("测试", config, Some("isolated-key"), Some(&receipt))
            .await
            .unwrap();
        storage
    }
    #[tokio::test]
    async fn embedding_groups_obey_shared_limit_and_write_in_source_order() {
        use crate::{
            infrastructure::ai_repository::AiModelInput,
            modules::{
                ai::domain::{AiApiFormat, AiModelCategory, AiModelConfig},
                knowledge::{
                    document_service::KnowledgeDocumentService,
                    document_trace::DocumentTrace,
                    documents::ValidatedDocumentUpload,
                    domain::{SaveKnowledgeBaseRequest, validate_input},
                },
            },
            tasks::TaskRegistry,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let db =
            Persistence::for_test(&dir.path().join("groups.sqlite"), Arc::new(Protector)).await;
        let service = KnowledgeDocumentService::new(
            &db,
            dir.path(),
            TaskRegistry::default(),
            Arc::new(tokio::sync::Semaphore::new(4)),
        )
        .unwrap();
        let base = uuid::Uuid::new_v4().to_string();
        service
            .bases
            .create(
                validate_input(SaveKnowledgeBaseRequest {
                    knowledge_base_id: base.clone(),
                    name: "并发".into(),
                    description: String::new(),
                    cover: None,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let doc = service
            .repository
            .upload(ValidatedDocumentUpload {
                process_after_upload: true,
                knowledge_base_id: base.clone(),
                document_id: uuid::Uuid::new_v4().to_string(),
                relative_path: "并发.md".into(),
                tags: vec![],
                engine: ParserEngineKind::MarkItDown,
                bytes: b"abcdefghijklmnop".to_vec(),
            })
            .await
            .unwrap();
        let provider = service
            .models
            .create_provider(
                "隔离服务",
                None,
                &format!("http://{address}/v1"),
                AiApiFormat::ChatCompletions,
                "test-key",
            )
            .await
            .unwrap();
        let model = service
            .models
            .create_model(AiModelInput {
                provider_id: &provider.id,
                api_key_id: None,
                model_id: "embedding",
                display_name: "Embedding",
                icon: None,
                category: AiModelCategory::Embedding,
                is_default: false,
                config: &AiModelConfig {
                    embedding_dimensions: vec![1],
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        let revision = revision(&provider, &model.model_id);
        let mut settings = KnowledgeSettings::default();
        settings.models.embedding_model_id = Some(model.id);
        settings.models.embedding_dimensions = Some(1);
        settings.models.embedding_batch_size = 1;
        let storage = repository(&db, &connection(VectorDatabaseEngine::Qdrant, address)).await;
        let mut target = resolve_target(&storage, &settings, &doc.id).await.unwrap();
        for limit in [1, 16] {
            settings.models.embedding_concurrency = limit;
            target.index = Some(IndexRevision {
                model_revision: revision.clone(),
                dimensions: 1,
                offsets: (0..usize::from(limit)).map(|i| i..i + 1).collect(),
                parents: vec![],
                publication: Publication::default(),
            });
            let mut trace = DocumentTrace::new(service.repository.clone(), doc.id.clone())
                .await
                .unwrap();
            trace.start().await.unwrap();
            let write = service.write_batches(
                &doc,
                &settings,
                &target,
                "abcdefghijklmnop",
                None,
                &mut trace,
            );
            let server = async {
                let mut pending = vec![];
                for _ in 0..limit {
                    let (mut socket, _) = listener.accept().await.unwrap();
                    let request = read_request(&mut socket).await;
                    assert!(request.starts_with("POST /v1/embeddings"));
                    let body: Value =
                        serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
                    let byte = body["input"][0].as_str().unwrap().as_bytes()[0];
                    pending.push((byte, socket));
                }
                // An overlapping query cannot start until an indexing request exits.
                let query = ["probe"];
                assert!(
                    tokio::time::timeout(
                        Duration::from_millis(50),
                        service.embed(&base, &settings, &query, &revision)
                    )
                    .await
                    .is_err()
                );
                pending.sort_by_key(|(byte, _)| *byte);
                for (byte, mut socket) in pending.into_iter().rev() {
                    send(
                        &mut socket,
                        &json!({"data":[{"index":0,"embedding":[byte]}]}),
                    )
                    .await;
                }
                for i in 0..limit {
                    let (mut socket, _) = listener.accept().await.unwrap();
                    let request = read_request(&mut socket).await;
                    assert!(request.contains("/points?wait=true"));
                    let body: Value =
                        serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
                    assert_eq!(body["points"][0]["id"], i);
                    assert_eq!(
                        body["points"][0]["vector"][0].as_f64(),
                        Some(f64::from(b'a' + i))
                    );
                    send(&mut socket, &json!({"status":"ok","result":true})).await;
                }
            };
            let (result, ()) = tokio::time::timeout(Duration::from_secs(8), async {
                tokio::join!(write, server)
            })
            .await
            .unwrap();
            result.unwrap();
            trace
                .finish(KnowledgeDocumentStatus::Completed, None)
                .await
                .unwrap();
        }
        // A failed request cancels the rest of its group before any vector is written.
        settings.models.embedding_concurrency = 2;
        let mut trace = DocumentTrace::new(service.repository.clone(), doc.id.clone())
            .await
            .unwrap();
        trace.start().await.unwrap();
        let write = service.write_batches(
            &doc,
            &settings,
            &target,
            "abcdefghijklmnop",
            None,
            &mut trace,
        );
        let failure = async {
            let (mut first, _) = listener.accept().await.unwrap();
            let (mut second, _) = listener.accept().await.unwrap();
            assert!(
                read_request(&mut first)
                    .await
                    .starts_with("POST /v1/embeddings")
            );
            assert!(
                read_request(&mut second)
                    .await
                    .starts_with("POST /v1/embeddings")
            );
            send(&mut first, &json!({"data":[{"index":0,"embedding":[1,2]}]})).await;
            second
        };
        let (result, _pending_response) = tokio::time::timeout(Duration::from_secs(8), async {
            tokio::join!(write, failure)
        })
        .await
        .unwrap();
        let error = result.unwrap_err();
        assert_eq!(error.code, "knowledge.document.embedding_dimensions");
        trace
            .finish(KnowledgeDocumentStatus::Failed, Some(&error))
            .await
            .unwrap();

        settings.models.embedding_concurrency = 1;
        let probe = service.embed(&base, &settings, &["probe"], &revision);
        let reply = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read_request(&mut socket).await;
            assert!(request.starts_with("POST /v1/embeddings") && request.contains("probe"));
            send(&mut socket, &json!({"data":[{"index":0,"embedding":[9]}]})).await;
        };
        let (result, ()) =
            tokio::time::timeout(Duration::from_secs(8), async { tokio::join!(probe, reply) })
                .await
                .unwrap();
        assert_eq!(result.unwrap(), vec![vec![9.0]]);
        db.close().await;
    }

    #[tokio::test]
    async fn all_http_engines_create_write_and_delete_with_their_own_protocols() {
        for engine in [
            VectorDatabaseEngine::Qdrant,
            VectorDatabaseEngine::Milvus,
            VectorDatabaseEngine::Weaviate,
            VectorDatabaseEngine::Elasticsearch,
        ] {
            let directory = tempfile::tempdir().unwrap();
            let persistence = Persistence::for_test(
                &directory.path().join("adapter.sqlite"),
                Arc::new(Protector),
            )
            .await;
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let doc = document();
            let document_id = doc.id.clone();
            let resource = target_from_connection(connection(engine, address), &doc.id)
                .unwrap()
                .collection;
            let fake = tokio::spawn(async move {
                let mut requests = Vec::new();
                let count = if engine == VectorDatabaseEngine::Milvus {
                    5
                } else {
                    4
                };
                for index in 0..count {
                    let (mut socket, _) =
                        tokio::time::timeout(Duration::from_secs(5), listener.accept())
                            .await
                            .unwrap()
                            .unwrap();
                    let request = read_request(&mut socket).await;
                    let response = match (engine, index) {
                        (VectorDatabaseEngine::Milvus, 1) => {
                            json!({"code":0,"data":{"upsertCount":2}})
                        }
                        (VectorDatabaseEngine::Qdrant, 2) => {
                            json!({"result":{"points":[{"id":1,"score":0.5},{"id":0,"score":-0.25}]}})
                        }
                        (VectorDatabaseEngine::Milvus, 2) => {
                            json!({"code":0,"data":[{"id":"1","distance":0.5},{"id":"0","distance":-0.25}]})
                        }
                        (VectorDatabaseEngine::Weaviate, 2) => {
                            json!({"data":{"Get":{(resource.clone()):[
                                {"_additional":{"id":object_id(&document_id,1),"distance":0.5}},
                                {"_additional":{"id":object_id(&document_id,0),"distance":1.25}}
                            ]}}})
                        }
                        (VectorDatabaseEngine::Elasticsearch, 2) => {
                            json!({"timed_out":false,"_shards":{"failed":0},"hits":{"hits":[{"_id":"1","_score":1.5},{"_id":"0","_score":0.75}]}})
                        }
                        (VectorDatabaseEngine::Milvus, 3) => json!({"code":0,"data":{"has":true}}),
                        (VectorDatabaseEngine::Milvus, _) => json!({"code":0,"data":{}}),
                        (VectorDatabaseEngine::Weaviate, 1) => {
                            json!([{"result":{"status":"SUCCESS"}},{"result":{"status":"SUCCESS"}}])
                        }
                        (VectorDatabaseEngine::Elasticsearch, 1) => {
                            json!({"errors":false,"items":[{"index":{"status":201}},{"index":{"status":201}}]})
                        }
                        _ => json!({"status":"ok","result":true}),
                    };
                    requests.push(request);
                    send(&mut socket, &response).await;
                }
                requests
            });
            let connection = connection(engine, address);
            let storage = repository(&persistence, &connection).await;
            let mut settings = KnowledgeSettings::default();
            settings.storage.engine = Some(engine);
            // Nonfatal connection-test warnings and an older knowledge binding must not block use.
            settings.storage.connection_updated_at = Some("older-configuration".into());
            let target = resolve_target(&storage, &settings, &doc.id).await.unwrap();
            let client = Client::new();
            create(&client, &storage, &target, 3).await.unwrap();
            write(
                &client,
                &storage,
                &target,
                &doc,
                0,
                &["第一段".into(), "第二段".into()],
                &[vec![0.25, 0.5, 0.75], vec![0.5, 0.25, 0.75]],
            )
            .await
            .unwrap();
            let scores = score_chunks(
                &client,
                &storage,
                &target,
                &doc.knowledge_base_id,
                &doc.id,
                2,
                &[0.25, 0.5, 0.75],
            )
            .await
            .unwrap();
            assert_eq!(scores, [-0.25, 0.5]);
            delete(&client, &storage, &target).await.unwrap();
            let requests = fake.await.unwrap();
            let first = requests[0].lines().next().unwrap();
            let batch = &requests[1];
            let search = &requests[2];
            assert!(search.contains("0.25,0.5,0.75"));
            assert!(!search.contains("第一段"));
            assert!(
                batch.contains("第一段") && batch.contains("第二段") && batch.contains(&doc.id)
            );
            match engine {
                VectorDatabaseEngine::Qdrant => {
                    assert!(first.starts_with("PUT /collections/"));
                    assert!(batch.contains("/points?wait=true"));
                    assert!(
                        search.contains("/points/query")
                            && search.contains(&doc.knowledge_base_id)
                            && search.contains(&doc.id)
                    );
                    assert!(batch.to_ascii_lowercase().contains("api-key: isolated-key"));
                }
                VectorDatabaseEngine::Milvus => {
                    assert!(first.starts_with("POST /v2/vectordb/collections/create"));
                    assert!(batch.starts_with("POST /v2/vectordb/entities/upsert"));
                    assert!(batch.contains("\"dbName\":\"documents\""));
                    assert!(
                        search.contains("/entities/search")
                            && search.contains(&doc.id)
                            && search.contains(&doc.knowledge_base_id)
                    );
                    assert!(requests[3].contains("/collections/has"));
                    assert!(requests[4].contains("/collections/drop"));
                    assert!(batch.contains("Bearer root:isolated-key"));
                }
                VectorDatabaseEngine::Weaviate => {
                    assert!(first.starts_with("POST /v1/schema"));
                    assert!(batch.starts_with("POST /v1/batch/objects"));
                    assert!(batch.contains("Bearer isolated-key"));
                    assert!(target.collection.starts_with("Dt"));
                    assert!(
                        search.contains("/v1/graphql")
                            && search.contains("nearVector")
                            && search.contains(&target.collection)
                    );
                }
                VectorDatabaseEngine::Elasticsearch => {
                    assert!(first.starts_with("PUT /dt"));
                    assert!(batch.starts_with("POST /_bulk?refresh=wait_for"));
                    assert!(batch.to_ascii_lowercase().contains("application/x-ndjson"));
                    assert!(batch.contains("Basic "));
                    assert!(
                        search.contains("/_search?")
                            && search.contains("cosineSimilarity")
                            && search.contains(&doc.knowledge_base_id)
                            && search.contains(&doc.id)
                    );
                    assert!(batch.ends_with('\n'));
                }
                _ => unreachable!(),
            }
            persistence.close().await;
        }
    }
    #[tokio::test]
    #[ignore = "requires an isolated, disposable loopback vector server in KNOWLEDGE_HTTP_TEST_ENGINE and KNOWLEDGE_HTTP_TEST_PORT"]
    async fn roundtrip_scores_on_an_isolated_vector_server() {
        let engine = match std::env::var("KNOWLEDGE_HTTP_TEST_ENGINE")
            .unwrap()
            .as_str()
        {
            "qdrant" => VectorDatabaseEngine::Qdrant,
            "weaviate" => VectorDatabaseEngine::Weaviate,
            "milvus" => VectorDatabaseEngine::Milvus,
            "elasticsearch" => VectorDatabaseEngine::Elasticsearch,
            _ => panic!("unsupported test engine"),
        };
        let port: u16 = std::env::var("KNOWLEDGE_HTTP_TEST_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let mut config = connection(engine, ([127, 0, 0, 1], port).into());
        if let VectorDatabaseConnection::Milvus { database, .. } = &mut config {
            *database = "default".into();
        }
        let dir = tempfile::tempdir().unwrap();
        let database =
            Persistence::for_test(&dir.path().join("vector.db"), Arc::new(Protector)).await;
        let storage = VectorDatabaseRepository::from_persistence(&database);
        let doc = document();
        let target = target_from_connection(config, &doc.id).unwrap();
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap();
        create(&client, &storage, &target, 3).await.unwrap();
        let result = async {
            write(
                &client,
                &storage,
                &target,
                &doc,
                0,
                &["相反".to_owned(), "相同".to_owned()],
                &[vec![-0.25, -0.5, -0.75], vec![0.25, 0.5, 0.75]],
            )
            .await?;
            score_chunks(
                &client,
                &storage,
                &target,
                &doc.knowledge_base_id,
                &doc.id,
                2,
                &[0.25, 0.5, 0.75],
            )
            .await
        }
        .await;
        delete(&client, &storage, &target).await.unwrap();
        database.close().await;
        let scores = result.unwrap();
        assert!(
            (scores[0] + 1.0).abs() < 1e-5 && (scores[1] - 1.0).abs() < 1e-5,
            "{scores:?}"
        );
    }
    #[tokio::test]
    async fn http_success_with_failed_items_is_not_a_completed_batch() {
        for (engine, response) in [
            (
                VectorDatabaseEngine::Milvus,
                json!({"code":0,"data":{"upsertCount":1}}),
            ),
            (
                VectorDatabaseEngine::Weaviate,
                json!([{"result":{"status":"SUCCESS"}},{"result":{"status":"FAILED","errors":{"error":[{"message":"invalid vector"}]}}}]),
            ),
            (
                VectorDatabaseEngine::Elasticsearch,
                json!({"errors":true,"items":[{"index":{"status":201}},{"index":{"status":400}}]}),
            ),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let fake = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = read_request(&mut socket).await;
                send(&mut socket, &response).await;
            });
            let directory = tempfile::tempdir().unwrap();
            let persistence =
                Persistence::for_test(&directory.path().join("failed.sqlite"), Arc::new(Protector))
                    .await;
            let config = connection(engine, address);
            let storage = repository(&persistence, &config).await;
            let doc = document();
            let target = target_from_connection(config, &doc.id).unwrap();
            let error = write(
                &Client::new(),
                &storage,
                &target,
                &doc,
                0,
                &["one".into(), "two".into()],
                &[vec![1.0], vec![2.0]],
            )
            .await
            .unwrap_err();
            assert_eq!(error.code, "knowledge.document.storage_partial_write");
            fake.await.unwrap();
            persistence.close().await;
        }
    }
    #[test]
    fn old_qdrant_targets_and_stable_weaviate_ids_remain_usable() {
        let target: DocumentIndexTarget = serde_json::from_value(
            json!({"url":"http://127.0.0.1:6333","collection":"old_collection"}),
        )
        .unwrap();
        assert_eq!(target.engine(), VectorDatabaseEngine::Qdrant);
        assert_eq!(object_id("document", 0), object_id("document", 0));
        assert_ne!(object_id("document", 0), object_id("document", 1));
        assert!(uuid::Uuid::parse_str(&object_id("document", 0)).is_ok());
    }
}
