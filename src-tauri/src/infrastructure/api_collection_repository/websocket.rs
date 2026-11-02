use super::*;
use crate::modules::api_collections::websocket::*;

impl ApiCollectionRepository {
    pub(crate) async fn resolve_ws_file(
        &self,
        node_id: &str,
        selected: &crate::modules::api_collections::body::CollectionBodyFile,
    ) -> AppResult<crate::modules::api_collections::body::StoredBodyFile> {
        let _operation = self.admit()?;
        validate_id(node_id)?;
        let (node, payload) = self.payload(node_id).await?;
        if node.kind != CollectionNodeKind::Websocket {
            return Err(error("invalid_operation", "消息文件不属于 WebSocket 接口"));
        }
        if selected.size as usize > MAX_WS_MESSAGE_BYTES {
            return Err(error("ws_file_limit", "WebSocket 文件消息最多 1 MiB"));
        }
        self.file_grants.resolve(
            node_id,
            selected,
            payload.websocket.as_ref().and_then(|ws| ws.file.as_ref()),
        )
    }
    pub(super) async fn materialize_websocket(
        &self,
        node: &CollectionNode,
        requested: Option<CollectionWsConfiguration>,
        previous: Option<StoredWsConfiguration>,
    ) -> AppResult<Option<StoredWsConfiguration>> {
        if node.kind != CollectionNodeKind::Websocket {
            if requested.is_some() {
                return Err(error(
                    "invalid_definition",
                    "只有 WebSocket 接口支持消息配置",
                ));
            }
            return Ok(None);
        }
        let previous = previous.unwrap_or_default();
        let Some(requested) = requested else {
            return Ok(Some(previous));
        };
        validate_configuration(&requested)?;
        let file = requested
            .message
            .file
            .as_ref()
            .map(|file| {
                self.file_grants
                    .resolve(&node.id, file, previous.file.as_ref())
            })
            .transpose()?;
        Ok(Some(StoredWsConfiguration {
            follow_debug: requested.follow_debug,
            format: requested.message.format,
            text: requested.message.text,
            file,
        }))
    }
}
