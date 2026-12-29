use super::*;
use std::collections::HashMap;

/// Empty generation is the original per-document collection. Never reuse
/// a generation: a slow reader might still hold its exact collection name.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Publication {
    pub generation: String,
    pub preprocessing: String,
    pub pending_cleanup: Option<String>,
}

pub(in crate::modules::knowledge) fn preprocessing(
    settings: &KnowledgeSettings,
) -> AppResult<String> {
    let input = serde_json::to_vec(&(1, &settings.chunking, &settings.parsing))
        .map_err(|_| document_error("invalid_settings", "分块或解析参数无法编码"))?;
    Ok(format!("{:x}", Sha256::digest(input)))
}

impl DocumentIndexTarget {
    pub(in crate::modules::knowledge) fn with_generation(
        mut self,
        suffix: &str,
    ) -> AppResult<Self> {
        if !suffix.is_empty() {
            if suffix.len() != 24 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(document_error("invalid_target", "文档索引修订号无效"));
            }
            self.collection.push_str("_r");
            self.collection.push_str(suffix);
        }
        Ok(self)
    }

    pub(in crate::modules::knowledge) fn expected_resource(
        &self,
        connection: VectorDatabaseConnection,
        document: &str,
    ) -> AppResult<Self> {
        let suffix = self
            .index
            .as_ref()
            .map_or("", |idx| &idx.publication.generation);
        target_from_connection(connection, document)?.with_generation(suffix)
    }
}

pub(in crate::modules::knowledge) async fn read_reusable(
    client: &Client,
    storage: &VectorDatabaseRepository,
    target: &DocumentIndexTarget,
    doc: &KnowledgeDocument,
    inputs: &HashMap<usize, &str>,
    dimensions: usize,
) -> AppResult<HashMap<usize, Vec<f32>>> {
    if inputs.is_empty() {
        return Ok(HashMap::new());
    }
    let response = http(
        client, storage, target, Method::POST,
        &format!("/collections/{}/points", target.collection),
        Some(json!({"ids":inputs.keys().collect::<Vec<_>>(), "with_payload":true, "with_vector":true})), None
    ).await?;
    reusable_vectors(&response, doc, inputs, dimensions)
}

fn reusable_vectors(
    response: &Value,
    doc: &KnowledgeDocument,
    inputs: &HashMap<usize, &str>,
    dimensions: usize,
) -> AppResult<HashMap<usize, Vec<f32>>> {
    let invalid = || document_error("index_mismatch", "旧向量与原始分块不一致，未发布更新");
    let rows = response["result"].as_array().ok_or_else(invalid)?;
    let mut values = HashMap::new();
    for row in rows {
        let id = row["id"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(invalid)?;
        let text = inputs.get(&id).ok_or_else(invalid)?;
        let payload = &row["payload"];
        if payload["documentId"] != doc.id
            || payload["knowledgeBaseId"] != doc.knowledge_base_id
            || payload["text"] != *text
            || values.contains_key(&id)
        {
            return Err(invalid());
        }
        let vector = row["vector"].as_array().ok_or_else(invalid)?;
        if vector.len() != dimensions {
            return Err(invalid());
        }
        let vector = vector
            .iter()
            .map(|v| {
                v.as_f64()
                    .map(|n| n as f32)
                    .filter(|n| n.is_finite())
                    .ok_or_else(invalid)
            })
            .collect::<AppResult<Vec<_>>>()?;
        values.insert(id, vector);
    }
    if values.len() != inputs.len() {
        return Err(invalid());
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::knowledge::documents::KnowledgeDocumentStatus;
    use crate::modules::parser_engines::domain::ParserEngineKind;

    #[test]
    fn reuse_rejects_stale_scope_input_duplicate_ids_and_wrong_dimensions() {
        let doc = KnowledgeDocument {
            id: "doc".into(),
            knowledge_base_id: "base".into(),
            name: "a.txt".into(),
            relative_path: "a.txt".into(),
            file_type: "txt".into(),
            tags: vec![],
            size: 1,
            status: KnowledgeDocumentStatus::Completed,
            stage: "completed".into(),
            engine: ParserEngineKind::MarkItDown,
            error_code: None,
            error_message: None,
            chunk_count: 1,
            updated_at: "v1".into(),
        };
        let inputs = HashMap::from([(7, "原文")]);
        let row = json!({"id":7,"payload":{"documentId":"doc","knowledgeBaseId":"base","text":"原文"},"vector":[0.25,0.75]});
        let valid = json!({"result":[row]});
        assert_eq!(
            reusable_vectors(&valid, &doc, &inputs, 2).unwrap()[&7],
            vec![0.25, 0.75]
        );
        for field in ["documentId", "knowledgeBaseId", "text"] {
            let mut bad = valid.clone();
            bad["result"][0]["payload"][field] = json!("其他");
            assert!(reusable_vectors(&bad, &doc, &inputs, 2).is_err());
        }
        for bad in [json!({"result":[]}), json!({"result":[row,row]})] {
            assert!(reusable_vectors(&bad, &doc, &inputs, 2).is_err());
        }
        assert!(reusable_vectors(&valid, &doc, &inputs, 1).is_err());
    }
}
