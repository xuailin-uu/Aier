//! MongoDB 3.0–4.2 without authentication. Fixed commands and bounded OP_QUERY
//! replies reuse the workbench's BSON validation, timeouts and cancellation.
use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

pub(super) struct LegacyClient {
    socket: AsyncMutex<Option<TcpStream>>,
    wire_version: std::sync::atomic::AtomicI32,
}

impl LegacyClient {
    pub(super) async fn connect(host: &str, port: u16) -> AppResult<Arc<Self>> {
        let socket = TcpStream::connect((host, port))
            .await
            .map_err(|_| connection_error())?;
        Ok(Arc::new(Self {
            socket: AsyncMutex::new(Some(socket)),
            wire_version: std::sync::atomic::AtomicI32::new(3),
        }))
    }

    pub(super) async fn close(&self) {
        self.socket.lock().await.take();
    }

    async fn query(
        &self,
        namespace: &str,
        query: Document,
        skip: i32,
        count: i32,
        write: bool,
    ) -> AppResult<Vec<Document>> {
        if self.wire_version.load(Ordering::Acquire) < 5 {
            reject_new_bson_types(&query)?;
        }
        let bson = mongodb::bson::serialize_to_vec(&query).map_err(|_| invalid_response())?;
        if bson.len() > MONGO_RESPONSE_BYTES || namespace.len() > 512 || namespace.contains('\0') {
            return Err(too_large());
        }
        let mut packet = vec![0; 16];
        packet[4..8].copy_from_slice(&1_i32.to_le_bytes());
        packet[12..16].copy_from_slice(&2004_i32.to_le_bytes());
        packet.extend_from_slice(&0_i32.to_le_bytes());
        packet.extend_from_slice(namespace.as_bytes());
        packet.push(0);
        packet.extend_from_slice(&skip.to_le_bytes());
        packet.extend_from_slice(&count.to_le_bytes());
        packet.extend_from_slice(&bson);
        let length = i32::try_from(packet.len()).map_err(|_| too_large())?;
        packet[..4].copy_from_slice(&length.to_le_bytes());

        // Taking ownership before I/O makes a cancelled/partial exchange close the
        // socket rather than reuse it with an unread or ambiguous reply.
        let mut guard = self.socket.lock().await;
        let mut socket = guard.take().ok_or_else(connection_error)?;
        socket
            .write_all(&packet)
            .await
            .map_err(|_| io_error(write))?;
        let mut header = [0; 16];
        socket
            .read_exact(&mut header)
            .await
            .map_err(|_| io_error(write))?;
        let length = i32::from_le_bytes(header[..4].try_into().map_err(|_| invalid_reply(write))?);
        if !(36..=(MONGO_RESPONSE_BYTES + 36) as i32).contains(&length) {
            return Err(if write { io_error(true) } else { too_large() });
        }
        if i32::from_le_bytes(header[8..12].try_into().map_err(|_| invalid_reply(write))?) != 1
            || i32::from_le_bytes(
                header[12..16]
                    .try_into()
                    .map_err(|_| invalid_reply(write))?,
            ) != 1
        {
            return Err(invalid_reply(write));
        }
        let mut reply = vec![0; length as usize - 16];
        socket
            .read_exact(&mut reply)
            .await
            .map_err(|_| io_error(write))?;
        let flags = i32::from_le_bytes(reply[..4].try_into().map_err(|_| invalid_reply(write))?);
        let cursor = i64::from_le_bytes(reply[4..12].try_into().map_err(|_| invalid_reply(write))?);
        let returned =
            i32::from_le_bytes(reply[16..20].try_into().map_err(|_| invalid_reply(write))?);
        if !(0..=(-count).clamp(1, 1024)).contains(&returned) {
            return Err(if write { io_error(true) } else { too_large() });
        }
        let mut offset = 20;
        let mut documents = Vec::with_capacity(returned as usize);
        for _ in 0..returned {
            let bytes = reply
                .get(offset..offset + 4)
                .ok_or_else(|| invalid_reply(write))?;
            let size = i32::from_le_bytes(bytes.try_into().map_err(|_| invalid_reply(write))?);
            if size < 5 {
                return Err(invalid_reply(write));
            }
            let end = offset
                .checked_add(size as usize)
                .ok_or_else(|| invalid_reply(write))?;
            let document = mongodb::bson::deserialize_from_slice(
                reply.get(offset..end).ok_or_else(|| invalid_reply(write))?,
            )
            .map_err(|_| invalid_reply(write))?;
            documents.push(document);
            offset = end;
        }
        if offset != reply.len() || flags & !10 != 0 {
            return Err(invalid_reply(write));
        }
        if cursor != 0 {
            kill_cursor(&mut socket, cursor)
                .await
                .map_err(|error| if write { io_error(true) } else { error })?;
            *guard = Some(socket);
            return Err(if write { io_error(true) } else { too_large() });
        }
        *guard = Some(socket);
        if flags & 2 != 0 {
            return Err(server_error(documents.first(), write));
        }
        Ok(documents)
    }

    pub(super) async fn command(
        &self,
        database: &str,
        command: Document,
        write: bool,
    ) -> AppResult<Document> {
        let reply = self
            .query(&format!("{database}.$cmd"), command, 0, -1, write)
            .await?;
        let Some(document) = reply.into_iter().next() else {
            self.close().await;
            return Err(invalid_reply(write));
        };
        let success = match document.get("ok") {
            Some(Bson::Double(value)) if *value == 0.0 || *value == 1.0 => *value == 1.0,
            Some(Bson::Int32(value)) if *value == 0 || *value == 1 => *value == 1,
            Some(Bson::Int64(value)) if *value == 0 || *value == 1 => *value == 1,
            _ => {
                self.close().await;
                return Err(invalid_reply(write));
            }
        };
        if !success {
            return Err(server_error(Some(&document), write));
        }
        if let Ok(errors) = document.get_array("writeErrors")
            && let Some(error) = errors.first().and_then(Bson::as_document)
        {
            return Err(server_error(Some(error), true));
        }
        if document.contains_key("writeConcernError") {
            return Err(io_error(true));
        }
        Ok(document)
    }

    pub(super) async fn hello(&self) -> AppResult<Document> {
        let mut reply = self.command("admin", doc! { "ismaster": 1 }, false).await?;
        let version = reply
            .get_i32("maxWireVersion")
            .map_err(|_| invalid_response())?;
        if version < 3 {
            return Err(AppErrorDto::new(
                "database.unsupported_server_version",
                "兼容连接需要 MongoDB 3.0 或更高版本",
            ));
        }
        self.wire_version.store(version, Ordering::Release);
        if !reply.contains_key("isWritablePrimary")
            && let Some(value) = reply.get("ismaster").cloned()
        {
            reply.insert("isWritablePrimary", value);
        }
        Ok(reply)
    }

    pub(super) async fn databases(&self) -> AppResult<Vec<String>> {
        let reply = self
            .command("admin", doc! { "listDatabases": 1 }, false)
            .await?;
        let entries = reply
            .get_array("databases")
            .map_err(|_| invalid_response())?;
        if entries.len() > MONGO_DATABASE_LIMIT {
            return Err(too_large());
        }
        let mut names = entries
            .iter()
            .map(|entry| {
                entry
                    .as_document()
                    .and_then(|entry| entry.get_str("name").ok())
                    .map(str::to_owned)
                    .ok_or_else(invalid_response)
            })
            .collect::<AppResult<Vec<_>>>()?;
        names.sort();
        Ok(names)
    }

    async fn metadata(
        &self,
        database: &str,
        command: Document,
        limit: usize,
    ) -> AppResult<Vec<Document>> {
        let reply = self.command(database, command, false).await?;
        let cursor = reply
            .get_document("cursor")
            .map_err(|_| invalid_response())?;
        let id = cursor
            .get_i64("id")
            .or_else(|_| cursor.get_i32("id").map(i64::from))
            .map_err(|_| invalid_response())?;
        if id != 0 {
            let mut guard = self.socket.lock().await;
            if let Some(mut socket) = guard.take() {
                kill_cursor(&mut socket, id).await?;
                *guard = Some(socket);
            }
            return Err(too_large());
        }
        let batch = cursor
            .get_array("firstBatch")
            .map_err(|_| invalid_response())?;
        if batch.len() > limit {
            return Err(too_large());
        }
        batch
            .iter()
            .map(|value| value.as_document().cloned().ok_or_else(invalid_response))
            .collect()
    }

    pub(super) async fn collections(&self, database: &str) -> AppResult<Vec<MongoCollectionView>> {
        let documents = self.metadata(database, doc! { "listCollections": 1, "cursor": { "batchSize": (MONGO_COLLECTION_LIMIT + 1) as i32 } }, MONGO_COLLECTION_LIMIT).await?;
        documents
            .into_iter()
            .map(|document| {
                Ok(MongoCollectionView {
                    is_view: document.get_str("type").unwrap_or("collection") == "view",
                    name: document
                        .get_str("name")
                        .map_err(|_| invalid_response())?
                        .into(),
                })
            })
            .collect()
    }

    pub(super) async fn object_collections(&self, database: &str) -> AppResult<Vec<Document>> {
        self.metadata(database, doc! { "listCollections": 1, "cursor": { "batchSize": (MONGO_COLLECTION_LIMIT + 1) as i32 } }, MONGO_COLLECTION_LIMIT).await
    }

    pub(super) async fn object_functions(
        &self,
        database: &str,
        offset: u32,
    ) -> AppResult<Vec<Document>> {
        self.query(
            &format!("{database}.system.js"),
            doc! { "$query": {}, "$orderby": { "_id": 1 }, "$maxTimeMS": 10000 },
            offset as i32,
            -201,
            false,
        )
        .await
    }

    pub(super) async fn collection_action(
        &self,
        request: &MongoCollectionMutationRequest,
    ) -> AppResult<()> {
        let command = mongo_object_command(request)?;
        self.command(&request.database, command, true)
            .await
            .map(|_| ())
    }

    pub(super) async fn find(
        &self,
        request: &MongoDocumentPageRequest,
        filter: Document,
        sort: Document,
    ) -> AppResult<MongoDocumentPage> {
        let query = doc! { "$query": filter, "$orderby": sort, "$maxTimeMS": MONGO_OPERATION_TIMEOUT.as_millis() as i32 };
        let documents = self
            .query(
                &format!("{}.{}", request.database, request.collection),
                query,
                request.skip as i32,
                -((request.page_size + 1) as i32),
                false,
            )
            .await?;
        page(documents, request.skip, request.page_size)
    }

    pub(super) async fn aggregate(
        &self,
        request: &MongoAggregateRequest,
        pipeline: Vec<Document>,
    ) -> AppResult<MongoDocumentPage> {
        if self.wire_version.load(Ordering::Acquire) >= 6 {
            let documents = self.metadata(&request.database, doc! { "aggregate": &request.collection, "pipeline": pipeline, "cursor": { "batchSize": (request.page_size + 2) as i32 }, "maxTimeMS": MONGO_OPERATION_TIMEOUT.as_millis() as i32 }, (request.page_size + 1) as usize).await?;
            return page(documents, request.skip, request.page_size);
        }
        // MongoDB 3.0 supports inline aggregation results; this avoids leaving a
        // server cursor after cancellation or a response-size rejection.
        let reply = self.command(&request.database, doc! { "aggregate": &request.collection, "pipeline": pipeline, "maxTimeMS": MONGO_OPERATION_TIMEOUT.as_millis() as i32 }, false).await?;
        let documents = reply
            .get_array("result")
            .map_err(|_| invalid_response())?
            .iter()
            .map(|value| value.as_document().cloned().ok_or_else(invalid_response))
            .collect::<AppResult<Vec<_>>>()?;
        page(documents, request.skip, request.page_size)
    }

    pub(super) async fn mutate_document(
        &self,
        request: MongoDocumentMutationRequest,
    ) -> AppResult<MongoDocumentMutationResult> {
        let (command, id, count_field, must_match) = match request.mutation {
            MongoDocumentMutation::Insert { document_json } => {
                let mut document = parse_document("documentJson", &document_json)?;
                ensure_document_size(&document)?;
                if !document.contains_key("_id") {
                    document.insert("_id", mongodb::bson::oid::ObjectId::new());
                }
                let id = document.get("_id").cloned();
                (
                    doc! { "insert": &request.collection, "documents": [document], "ordered": true },
                    id,
                    "n",
                    false,
                )
            }
            MongoDocumentMutation::InsertMany { documents_json } => {
                let documents = parse_documents(&documents_json)?;
                (
                    doc! { "insert": &request.collection, "documents": documents, "ordered": true },
                    None,
                    "n",
                    false,
                )
            }
            MongoDocumentMutation::Replace {
                id_json,
                document_json,
            } => {
                let id = parse_id_value(&id_json)?;
                let document = parse_document("documentJson", &document_json)?;
                ensure_document_size(&document)?;
                if document.get("_id") != Some(&id) {
                    return Err(domain::invalid("documentJson", "更新文档必须保留原 _id"));
                }
                (
                    doc! { "update": &request.collection, "updates": [{ "q": id_filter(id.clone()), "u": document, "upsert": false, "multi": false }], "ordered": true },
                    Some(id),
                    "nModified",
                    true,
                )
            }
            MongoDocumentMutation::Delete { id_json } => {
                let id = parse_id_value(&id_json)?;
                (
                    doc! { "delete": &request.collection, "deletes": [{ "q": id_filter(id), "limit": 1 }], "ordered": true },
                    None,
                    "n",
                    true,
                )
            }
        };
        let reply = self.command(&request.database, command, true).await?;
        if must_match && number(&reply, "n") != 1 {
            return Err(AppErrorDto::new(
                "database.not_found",
                "目标文档已不存在，请刷新后重试",
            ));
        }
        Ok(MongoDocumentMutationResult {
            affected_count: number(&reply, count_field).max(0) as u64,
            document_id_json: id.map(canonical_value).transpose()?,
        })
    }

    pub(super) async fn indexes(
        &self,
        request: &MongoIndexListRequest,
    ) -> AppResult<Vec<MongoIndexView>> {
        let documents = self.metadata(&request.database, doc! { "listIndexes": &request.collection, "cursor": { "batchSize": (MONGO_INDEX_LIMIT + 1) as i32 } }, MONGO_INDEX_LIMIT).await?;
        let mut bytes = 0usize;
        documents
            .into_iter()
            .map(|document| {
                let definition_json = canonical_document(document.clone())?;
                bytes = bytes.saturating_add(definition_json.len());
                if bytes > MONGO_RESPONSE_BYTES {
                    return Err(too_large());
                }
                Ok(MongoIndexView {
                    name: document
                        .get_str("name")
                        .map_err(|_| invalid_response())?
                        .into(),
                    definition_json,
                })
            })
            .collect()
    }

    pub(super) async fn mutate_index(&self, request: MongoIndexMutationRequest) -> AppResult<()> {
        let command = match request.action {
            MongoIndexAction::Create {
                keys_json,
                name,
                unique,
            } => {
                let keys = parse_index_keys(&keys_json)?;
                let name = match name {
                    Some(name) => name,
                    None => keys
                        .iter()
                        .map(|(key, value)| {
                            format!(
                                "{key}_{}",
                                match value {
                                    Bson::String(value) => value.clone(),
                                    _ => value.to_string(),
                                }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("_"),
                };
                validate_index_name(&name)?;
                doc! { "createIndexes": &request.collection, "indexes": [{ "key": keys, "name": name, "unique": unique }] }
            }
            MongoIndexAction::Drop { name } => {
                validate_index_name(&name)?;
                doc! { "dropIndexes": &request.collection, "index": name }
            }
        };
        self.command(&request.database, command, true)
            .await
            .map(|_| ())
    }
}

async fn kill_cursor(socket: &mut TcpStream, id: i64) -> AppResult<()> {
    let mut packet = Vec::with_capacity(32);
    for value in [32_i32, 2, 0, 2007, 0, 1] {
        packet.extend_from_slice(&value.to_le_bytes());
    }
    packet.extend_from_slice(&id.to_le_bytes());
    socket
        .write_all(&packet)
        .await
        .map_err(|_| connection_error())?;
    // OP_KILL_CURSORS has no reply. A following ping is a bounded processing
    // barrier on this same stream before the cursor is considered released.
    let bson =
        mongodb::bson::serialize_to_vec(&doc! { "ping": 1 }).map_err(|_| invalid_response())?;
    let mut ping = vec![0; 16];
    ping[4..8].copy_from_slice(&3_i32.to_le_bytes());
    ping[12..16].copy_from_slice(&2004_i32.to_le_bytes());
    ping.extend_from_slice(&0_i32.to_le_bytes());
    ping.extend_from_slice(b"admin.$cmd\0");
    ping.extend_from_slice(&0_i32.to_le_bytes());
    ping.extend_from_slice(&(-1_i32).to_le_bytes());
    ping.extend_from_slice(&bson);
    let length = ping.len() as i32;
    ping[..4].copy_from_slice(&length.to_le_bytes());
    socket
        .write_all(&ping)
        .await
        .map_err(|_| connection_error())?;
    let mut header = [0; 16];
    socket
        .read_exact(&mut header)
        .await
        .map_err(|_| connection_error())?;
    let length = i32::from_le_bytes(header[..4].try_into().map_err(|_| invalid_response())?);
    if !(41..=256 * 1024).contains(&length)
        || i32::from_le_bytes(header[8..12].try_into().map_err(|_| invalid_response())?) != 3
        || i32::from_le_bytes(header[12..16].try_into().map_err(|_| invalid_response())?) != 1
    {
        return Err(invalid_response());
    }
    let mut body = vec![0; length as usize - 16];
    socket
        .read_exact(&mut body)
        .await
        .map_err(|_| connection_error())?;
    let flags = i32::from_le_bytes(body[..4].try_into().map_err(|_| invalid_response())?);
    if flags & !8 != 0
        || body[4..16].iter().any(|byte| *byte != 0)
        || i32::from_le_bytes(body[16..20].try_into().map_err(|_| invalid_response())?) != 1
    {
        return Err(invalid_response());
    }
    let reply: Document =
        mongodb::bson::deserialize_from_slice(&body[20..]).map_err(|_| invalid_response())?;
    if reply.get_f64("ok").ok() != Some(1.0) && reply.get_i32("ok").ok() != Some(1) {
        return Err(invalid_response());
    }
    Ok(())
}

fn page(documents: Vec<Document>, skip: u32, page_size: u32) -> AppResult<MongoDocumentPage> {
    let has_more = documents.len() > page_size as usize;
    let mut bytes = 0;
    let documents_json = documents
        .into_iter()
        .take(page_size as usize)
        .map(|document| {
            let encoded = canonical_document(document)?;
            bytes += encoded.len();
            if bytes > MONGO_RESPONSE_BYTES {
                return Err(too_large());
            }
            Ok(encoded)
        })
        .collect::<AppResult<Vec<_>>>()?;
    Ok(MongoDocumentPage {
        documents_json,
        skip,
        has_more,
    })
}
fn number(document: &Document, key: &str) -> i64 {
    match document.get(key) {
        Some(Bson::Int32(value)) => i64::from(*value),
        Some(Bson::Int64(value)) => *value,
        Some(Bson::Double(value)) => *value as i64,
        _ => 0,
    }
}
fn reject_new_bson_types(document: &Document) -> AppResult<()> {
    fn check(value: &Bson) -> bool {
        match value {
            Bson::Decimal128(_) => false,
            Bson::Array(values) => values.iter().all(check),
            Bson::Document(document) => document.values().all(check),
            _ => true,
        }
    }
    if !document.values().all(check) {
        return Err(AppErrorDto::new(
            "database.unsupported_type",
            "MongoDB 3.0 不支持 Decimal128 类型",
        ));
    }
    Ok(())
}
fn server_error(document: Option<&Document>, write: bool) -> AppErrorDto {
    let code = document
        .map(|document| number(document, "code"))
        .unwrap_or(0);
    match code {
        13 | 18 => AppErrorDto::new(
            "database.auth_failed",
            "旧版 MongoDB 拒绝访问，请检查账号权限与验证设置",
        ),
        11000 | 11001 => AppErrorDto::new(
            "database.conflict",
            "MongoDB 唯一索引冲突；批量写入可能已部分成功，请刷新核对",
        ),
        26 => AppErrorDto::new("database.not_found", "MongoDB 集合或索引不存在"),
        59 | 16436 | 40324 => AppErrorDto::new(
            "database.unsupported_operation",
            "该 MongoDB 版本不支持此操作",
        ),
        _ => AppErrorDto::new(
            if write {
                "database.write_failed"
            } else {
                "database.query_failed"
            },
            if write {
                "旧版 MongoDB 写入失败，请刷新核对是否部分成功"
            } else {
                "旧版 MongoDB 操作失败，请检查查询与服务状态"
            },
        ),
    }
}
fn invalid_reply(write: bool) -> AppErrorDto {
    if write {
        io_error(true)
    } else {
        invalid_response()
    }
}
fn invalid_response() -> AppErrorDto {
    AppErrorDto::new("database.invalid_response", "MongoDB 旧协议响应无效")
}
fn too_large() -> AppErrorDto {
    AppErrorDto::new(
        "database.result_too_large",
        "MongoDB 响应超过数量或 2 MiB 大小上限",
    )
}
fn connection_error() -> AppErrorDto {
    AppErrorDto::new(
        "database.connection_failed",
        "MongoDB 兼容连接已关闭，请重新连接",
    )
    .retryable()
}
fn io_error(write: bool) -> AppErrorDto {
    if write {
        AppErrorDto::new(
            "database.execution_unknown",
            "MongoDB 写入连接中断，结果未确认，请刷新核对，勿重复写入",
        )
    } else {
        connection_error()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn request(socket: &mut TcpStream) -> Vec<u8> {
        let mut header = [0; 16];
        socket.read_exact(&mut header).await.expect("header");
        let length = i32::from_le_bytes(header[..4].try_into().expect("length"));
        assert!((16..4096).contains(&length));
        let mut packet = header.to_vec();
        packet.resize(length as usize, 0);
        socket.read_exact(&mut packet[16..]).await.expect("body");
        packet
    }

    fn response(response_to: i32, cursor: i64, document: Document) -> Vec<u8> {
        let mut reply = vec![0; 36];
        reply[8..12].copy_from_slice(&response_to.to_le_bytes());
        reply[12..16].copy_from_slice(&1_i32.to_le_bytes());
        reply[20..28].copy_from_slice(&cursor.to_le_bytes());
        reply[32..36].copy_from_slice(&1_i32.to_le_bytes());
        reply.extend_from_slice(&mongodb::bson::serialize_to_vec(&document).expect("BSON"));
        let length = reply.len() as i32;
        reply[..4].copy_from_slice(&length.to_le_bytes());
        reply
    }

    #[tokio::test]
    async fn cursor_cleanup_waits_for_an_ordered_ping_before_releasing_the_socket() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let port = listener.local_addr().expect("address").port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            request(&mut socket).await;
            socket
                .write_all(&response(1, 123, doc! { "v": 1 }))
                .await
                .expect("reply");
            let kill = request(&mut socket).await;
            assert_eq!(
                i32::from_le_bytes(kill[12..16].try_into().expect("opcode")),
                2007
            );
            assert_eq!(
                i64::from_le_bytes(kill[24..32].try_into().expect("cursor")),
                123
            );
            let ping = request(&mut socket).await;
            assert_eq!(
                i32::from_le_bytes(ping[4..8].try_into().expect("request ID")),
                3
            );
            socket
                .write_all(&response(3, 0, doc! { "ok": 1.0 }))
                .await
                .expect("ping reply");
        });
        let client = LegacyClient::connect("127.0.0.1", port)
            .await
            .expect("client");
        let result = client.query("fixture.items", doc! {}, 0, -1, false).await;
        assert_eq!(
            result
                .expect_err("partial batch must not silently truncate")
                .code,
            "database.result_too_large"
        );
        client.close().await;
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .expect("bounded server stop")
            .expect("server");
    }

    #[tokio::test]
    async fn cancelled_partial_exchanges_close_the_socket_and_never_replay_the_request() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let port = listener.local_addr().expect("address").port();
        let (sent, received) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            request(&mut socket).await;
            sent.send(()).expect("signal");
            let mut byte = [0];
            assert_eq!(socket.read(&mut byte).await.expect("EOF"), 0);
        });
        let client = LegacyClient::connect("127.0.0.1", port)
            .await
            .expect("client");
        let pending_client = client.clone();
        let pending = tokio::spawn(async move {
            pending_client
                .command("fixture", doc! { "ping": 1 }, false)
                .await
        });
        tokio::time::timeout(Duration::from_secs(2), received)
            .await
            .expect("request sent")
            .expect("signal");
        pending.abort();
        let _ = pending.await;
        assert_eq!(
            client
                .command("fixture", doc! { "ping": 1 }, false)
                .await
                .expect_err("no automatic replay")
                .code,
            "database.connection_failed"
        );
        client.close().await;
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .expect("bounded server stop")
            .expect("server");
    }

    #[tokio::test]
    async fn oversized_replies_poison_the_socket_and_write_disconnects_remain_uncertain() {
        for (kind, write) in [(1, false), (1, true), (0, true), (2, true)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("listener");
            let port = listener.local_addr().expect("address").port();
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.expect("accept");
                request(&mut socket).await;
                if kind == 1 {
                    let mut header = [0; 16];
                    header[..4]
                        .copy_from_slice(&((MONGO_RESPONSE_BYTES + 37) as i32).to_le_bytes());
                    socket.write_all(&header).await.expect("oversized header");
                } else if kind == 2 {
                    socket
                        .write_all(&response(1, 0, doc! {}))
                        .await
                        .expect("malformed acknowledgement");
                }
            });
            let client = LegacyClient::connect("127.0.0.1", port)
                .await
                .expect("client");
            let error = client
                .command(
                    "fixture",
                    doc! { "insert": "items", "documents": [{"value": 1}] },
                    write,
                )
                .await
                .expect_err("rejected response");
            assert_eq!(
                error.code,
                if write {
                    "database.execution_unknown"
                } else {
                    "database.result_too_large"
                }
            );
            assert!(client.socket.lock().await.is_none());
            tokio::time::timeout(Duration::from_secs(2), server)
                .await
                .expect("server stop")
                .expect("server");
        }
    }

    #[tokio::test]
    #[ignore = "requires task-owned MongoDB 3.0.15 fixture"]
    async fn isolated_mongo_legacy_workbench_roundtrips_bson_crud_aggregate_indexes_and_close() {
        use crate::infrastructure::{
            database::Persistence, managed_database_repository::ManagedDatabaseRepository,
            protection::TestDataProtector,
        };
        let port = std::env::var("MONGO_OPTIONS_TEST_PORT")
            .expect("fixture port")
            .parse::<u16>()
            .expect("port");
        let directory = tempfile::Builder::new()
            .prefix("toolbox-mongo-legacy-")
            .tempdir()
            .expect("persistence directory");
        let persistence = Persistence::for_test(
            &directory.path().join("legacy.db"),
            Arc::new(TestDataProtector),
        )
        .await;
        let blocking = Arc::new(Semaphore::new(4));
        let service = ManagedDatabaseService::with_blocking_slots(
            ManagedDatabaseRepository::new(&persistence, blocking.clone()),
            crate::tasks::TaskRegistry::default(),
            blocking,
        );
        let mut config = domain::config();
        config.engine = DatabaseEngine::MongoDb;
        config.host = "127.0.0.1".into();
        config.port = port;
        config.mongo = Some(domain::MongoConnectionOptions {
            deployment: MongoDeployment::Standalone,
            authentication: MongoAuthentication::None,
        });
        let saved = service
            .save(
                "main",
                domain::SaveDatabaseConnectionRequest {
                    id: None,
                    config: config.clone(),
                    password: DatabasePasswordChange::Clear,
                    ssh_credentials: None,
                },
            )
            .await
            .expect("save");
        service
            .connect("main", &saved.id)
            .await
            .expect("legacy connect");
        assert!(
            service
                .connected_mongo("main", &saved.id)
                .expect("connection")
                .legacy
                .is_some()
        );
        assert_eq!(
            service.0.physical_slots.available_permits(),
            domain::MAX_PHYSICAL_CONNECTIONS - 1
        );
        #[cfg(windows)]
        if crate::infrastructure::platform::windows::database_clients::legacy_mongo_shell()
            .is_some()
        {
            let program = service
                .prepare_cli("main", &saved.id, Some("toolbox_legacy"))
                .await
                .expect("native legacy CLI preparation");
            let args = program.resolved.command.get_argv();
            assert!(
                args[0]
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with("mongo.exe")
            );
            assert!(
                args.iter()
                    .any(|value| value == &std::ffi::OsString::from(port.to_string()))
            );
            drop(program);
            assert_eq!(
                service.0.physical_slots.available_permits(),
                domain::MAX_PHYSICAL_CONNECTIONS - 1
            );
        }
        let database = "toolbox_legacy";
        let collection = "items";
        service
            .mutate_mongo_collection(
                "main",
                MongoCollectionMutationRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    action: MongoCollectionAction::Create,
                },
            )
            .await
            .expect("create collection");
        assert!(
            service
                .mongo_databases("main", &saved.id)
                .await
                .expect("databases")
                .contains(&database.to_owned())
        );
        assert!(
            service
                .mongo_collections(
                    "main",
                    MongoCollectionRequest {
                        connection_id: saved.id.clone(),
                        database: database.into()
                    }
                )
                .await
                .expect("collections")
                .iter()
                .any(|entry| entry.name == collection)
        );
        let mutation = |mutation| MongoDocumentMutationRequest {
            connection_id: saved.id.clone(),
            database: database.into(),
            collection: collection.into(),
            mutation,
        };
        service.mutate_mongo_document("main", mutation(MongoDocumentMutation::Insert { document_json: r#"{"_id":{"$oid":"0123456789abcdef01234567"},"score":0,"amount":{"$numberLong":"9223372036854775806"},"date":{"$date":{"$numberLong":"0"}}}"#.into() })).await.expect("BSON insert");
        service
            .mutate_mongo_document(
                "main",
                mutation(MongoDocumentMutation::InsertMany {
                    documents_json: r#"[{"_id":1,"score":1},{"_id":2,"score":2}]"#.into(),
                }),
            )
            .await
            .expect("bulk insert");
        let page_request = |skip, size, filter: &str| MongoDocumentPageRequest {
            connection_id: saved.id.clone(),
            database: database.into(),
            collection: collection.into(),
            filter_json: filter.into(),
            sort_json: r#"{"score":1}"#.into(),
            skip,
            page_size: size,
        };
        let first = service
            .mongo_find("main", page_request(0, 2, "{}"))
            .await
            .expect("first page");
        assert_eq!(first.documents_json.len(), 2);
        assert!(first.has_more);
        let bson = parse_document("fixture", &first.documents_json[0]).expect("BSON roundtrip");
        assert_eq!(
            bson.get_i64("amount").expect("int64"),
            9_223_372_036_854_775_806
        );
        assert_eq!(
            bson.get_datetime("date").expect("date").timestamp_millis(),
            0
        );
        assert!(matches!(bson.get("_id"), Some(Bson::ObjectId(_))));
        assert!(
            !service
                .mongo_find("main", page_request(2, 2, "{}"))
                .await
                .expect("last page")
                .has_more
        );
        let aggregate = service
            .mongo_aggregate(
                "main",
                MongoAggregateRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    pipeline_json: r#"[{"$group":{"_id":null,"total":{"$sum":"$score"}}}]"#.into(),
                    skip: 0,
                    page_size: 10,
                },
            )
            .await
            .expect("aggregation");
        assert_eq!(aggregate.documents_json.len(), 1);
        assert!(aggregate.documents_json[0].contains('3'));
        let id = r#"{"$oid":"0123456789abcdef01234567"}"#;
        let replaced = service
            .mutate_mongo_document(
                "main",
                mutation(MongoDocumentMutation::Replace {
                    id_json: id.into(),
                    document_json: r#"{"_id":{"$oid":"0123456789abcdef01234567"},"score":9}"#
                        .into(),
                }),
            )
            .await
            .expect("replace");
        assert_eq!(replaced.affected_count, 1);
        service
            .mutate_mongo_document(
                "main",
                mutation(MongoDocumentMutation::Delete { id_json: id.into() }),
            )
            .await
            .expect("delete");
        service
            .mutate_mongo_index(
                "main",
                MongoIndexMutationRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    action: MongoIndexAction::Create {
                        keys_json: r#"{"score":1}"#.into(),
                        name: Some("score_idx".into()),
                        unique: true,
                    },
                },
            )
            .await
            .expect("create index");
        assert!(
            service
                .mongo_indexes(
                    "main",
                    MongoIndexListRequest {
                        connection_id: saved.id.clone(),
                        database: database.into(),
                        collection: collection.into()
                    }
                )
                .await
                .expect("indexes")
                .iter()
                .any(|index| index.name == "score_idx")
        );
        assert_eq!(
            service
                .mutate_mongo_document(
                    "main",
                    mutation(MongoDocumentMutation::Insert {
                        document_json: r#"{"_id":200,"score":1}"#.into()
                    })
                )
                .await
                .expect_err("duplicate")
                .code,
            "database.conflict"
        );
        assert_eq!(
            service
                .mutate_mongo_document(
                    "main",
                    mutation(MongoDocumentMutation::Insert {
                        document_json: r#"{"_id":999,"value":{"$numberDecimal":"1.25"}}"#.into()
                    })
                )
                .await
                .expect_err("Decimal128 unsupported")
                .code,
            "database.unsupported_type"
        );
        assert_eq!(
            service
                .mongo_find("main", page_request(0, 2, r#"{"$where":"1"}"#))
                .await
                .expect_err("JavaScript rejected")
                .code,
            "database.invalid_input"
        );
        assert_eq!(
            service
                .mongo_find("main", page_request(0, 10, "{}"))
                .await
                .expect("after rejected writes")
                .documents_json
                .len(),
            2
        );
        service
            .mutate_mongo_index(
                "main",
                MongoIndexMutationRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    action: MongoIndexAction::Drop {
                        name: "score_idx".into(),
                    },
                },
            )
            .await
            .expect("drop index");
        service
            .mutate_mongo_collection(
                "main",
                MongoCollectionMutationRequest {
                    connection_id: saved.id.clone(),
                    database: database.into(),
                    collection: collection.into(),
                    action: MongoCollectionAction::Drop,
                },
            )
            .await
            .expect("drop collection");
        service.close("main", &saved.id).await.expect("close");
        service
            .close("main", &saved.id)
            .await
            .expect("idempotent close");
        assert_eq!(
            service.0.physical_slots.available_permits(),
            domain::MAX_PHYSICAL_CONNECTIONS
        );
        config.mongo.as_mut().expect("options").authentication = MongoAuthentication::Password;
        let error = service
            .test(
                "main",
                TestDatabaseConnectionRequest {
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: Some(saved.id),
                    config,
                    password: DatabasePasswordChange::Replace("fixture".into()),
                    ssh_credentials: None,
                },
            )
            .await
            .expect_err("legacy auth is explicit");
        assert_eq!(error.code, "database.unsupported_authentication");
        assert_eq!(
            service.0.physical_slots.available_permits(),
            domain::MAX_PHYSICAL_CONNECTIONS
        );
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }
}
