use super::*;
use crate::modules::api_collections::body::*;

impl ApiCollectionRepository {
    pub(super) async fn materialize_http(
        &self,
        node: &CollectionNode,
        requested: Option<CollectionHttpConfiguration>,
        previous: Option<StoredHttpConfiguration>,
    ) -> AppResult<Option<StoredHttpConfiguration>> {
        if node.kind != CollectionNodeKind::Http {
            if requested.is_some() {
                return Err(error(
                    "invalid_definition",
                    "只有 HTTP 接口支持请求体和默认请求头",
                ));
            }
            return Ok(None);
        }
        let previous = previous.unwrap_or_default();
        let Some(requested) = requested else {
            return Ok(Some(previous));
        };
        validate_http(&requested)?;
        let file = requested
            .body
            .file
            .as_ref()
            .map(|file| {
                self.file_grants
                    .resolve(&node.id, file, previous.body.file.as_ref())
            })
            .transpose()?;
        let form_data = self
            .materialize_rows(
                &node.id,
                requested.body.form_data,
                &previous.body.form_data,
                configuration::CollectionRowKind::FormData,
            )
            .await?;
        let stored = StoredHttpConfiguration {
            body: StoredRequestBody {
                kind: requested.body.kind,
                text: requested.body.text,
                form_data,
                file,
            },
            default_headers: requested.default_headers,
            settings: requested.settings,
        };
        let bytes = [
            &stored.body.text.json,
            &stored.body.text.text,
            &stored.body.text.raw,
            &stored.body.text.xml,
        ]
        .iter()
        .map(|text| text.len())
        .sum::<usize>()
            + stored
                .body
                .form_data
                .iter()
                .map(|row| row.key.len() + row.value.len())
                .sum::<usize>();
        if bytes > MAX_BODY_BYTES {
            return Err(error(
                "body_limit",
                "请求体各类型草稿与实际敏感字段合计超过 2 MiB 上限",
            ));
        }
        Ok(Some(stored))
    }

    pub(crate) fn release_file_grants(&self, nodes: &std::collections::HashSet<String>) {
        self.file_grants.release_nodes(nodes);
    }
    pub(crate) fn release_owner_files(&self, owner: &str) {
        self.file_grants.release_owner(owner);
    }
}
