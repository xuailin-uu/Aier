//! Run only against the isolated loopback services in scripts/knowledge-rag.
//! Each run owns a fresh SQLite file and unique Qdrant collections.
#[path = "knowledge_history_eval.rs"]
mod history;
use super::agent_tests::{conversation, request};
use super::*;
use crate::{
    infrastructure::{
        ai_repository::{AiModelInput, AiRepository},
        knowledge_repository::KnowledgeRepository,
        protection::TestDataProtector,
        vector_database_repository::VectorDatabaseRepository,
    },
    modules::{
        ai::domain::{AiApiFormat, AiModelCategory, AiModelConfig, GenerationDefaults},
        knowledge::{
            KnowledgeService,
            document_service::KnowledgeDocumentService,
            documents::{KnowledgeDocumentStatus, UploadKnowledgeDocumentRequest},
            domain::{KnowledgeBaseIdRequest, SaveKnowledgeBaseRequest},
            retrieval::{KnowledgeScope, KnowledgeSearchOptions, KnowledgeSelection},
            settings::{
                KnowledgeChunkSettings, KnowledgeModelSettings, KnowledgeSettingsPatch,
                KnowledgeStorageSettings, SaveKnowledgeSettingsRequest,
            },
        },
        parser_engines::domain::ParserEngineKind,
        vector_databases::{VectorDatabaseService, domain::*},
    },
};
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Instant;

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}
fn rows(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
fn record(path: &Path, row: Value) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    writeln!(file, "{row}").unwrap();
}
fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}

async fn configure(db: &Persistence, data: &Path, root: &Path) -> Value {
    let models = AiRepository::from_persistence(db);
    let mut ids = json!({"libraries":{}, "documents":{}});
    let provider = models
        .create_provider(
            "隔离本地 ONNX",
            None,
            "http://127.0.0.1:18082/v1",
            AiApiFormat::ChatCompletions,
            "loopback-test",
        )
        .await
        .unwrap();
    let generation = models
        .create_provider(
            "隔离本地文本",
            None,
            "http://127.0.0.1:18083/v1",
            AiApiFormat::ChatCompletions,
            "loopback-test",
        )
        .await
        .unwrap();
    for (key, name, category) in [
        ("embedding", "bge-small-zh-v1.5", AiModelCategory::Embedding),
        ("rerank", "bge-reranker-base", AiModelCategory::Reranker),
        ("chat", "qwen3-1.7b", AiModelCategory::Text),
    ] {
        let config = AiModelConfig {
            context_window: (key == "chat").then_some(16384),
            embedding_dimensions: if key == "embedding" {
                vec![512]
            } else {
                vec![]
            },
            generation: GenerationDefaults {
                temperature: Some(0.0),
                ..Default::default()
            },
            ..Default::default()
        };
        let model = models
            .create_model(AiModelInput {
                provider_id: if key == "chat" {
                    &generation.id
                } else {
                    &provider.id
                },
                api_key_id: None,
                model_id: name,
                display_name: name,
                icon: None,
                category,
                is_default: key == "chat",
                config: &config,
            })
            .await
            .unwrap();
        ids[key] = json!(model.id);
    }
    let storage =
        VectorDatabaseService::new(VectorDatabaseRepository::from_persistence(db)).unwrap();
    let connection = VectorDatabaseConnection::Qdrant {
        host: "127.0.0.1".into(),
        port: Some(16333),
        use_tls: false,
        collection_prefix: format!("rag_{}_", &uid()[..8]),
        shard_number: None,
        replication_factor: None,
    };
    let probe = storage
        .test_connection(TestVectorDatabaseConnectionRequest {
            connection: connection.clone(),
            secret_change: VectorSecretChange::Clear,
        })
        .await
        .unwrap();
    assert!(
        matches!(
            probe.status,
            VectorDatabaseTestStatus::Healthy | VectorDatabaseTestStatus::Warning
        ),
        "{}",
        probe.message
    );
    storage
        .save_config(SaveVectorDatabaseConfigRequest {
            connection,
            name: "本机隔离测评".into(),
            secret_change: VectorSecretChange::Clear,
            test_receipt: Some(probe.receipt_id),
            make_default: false,
        })
        .await
        .unwrap();
    let service = KnowledgeService::new(
        KnowledgeRepository::from_persistence(db),
        models,
        VectorDatabaseRepository::from_persistence(db),
        Arc::new(Semaphore::new(4)),
    );
    for lib in read_json(&data.join("libraries.json")).as_array().unwrap() {
        let id = uid();
        service
            .create(SaveKnowledgeBaseRequest {
                knowledge_base_id: id.clone(),
                name: lib["name"].as_str().unwrap().into(),
                description: "隔离测评".into(),
                cover: None,
            })
            .await
            .unwrap();
        for patch in [
            KnowledgeSettingsPatch::Models(KnowledgeModelSettings {
                embedding_model_id: Some(ids["embedding"].as_str().unwrap().into()),
                embedding_dimensions: Some(512),
                embedding_batch_size: 16,
                rerank_model_id: Some(ids["rerank"].as_str().unwrap().into()),
                ..Default::default()
            }),
            KnowledgeSettingsPatch::Storage(KnowledgeStorageSettings {
                engine: Some(VectorDatabaseEngine::Qdrant),
                dimensions: Some(512),
                connection_updated_at: None,
            }),
        ] {
            service
                .save_settings(SaveKnowledgeSettingsRequest {
                    knowledge_base_id: id.clone(),
                    patch,
                })
                .await
                .unwrap();
        }
        if std::env::var("TOOLBOX_RAG_STAGE").as_deref() == Ok("parents") {
            service
                .save_settings(SaveKnowledgeSettingsRequest {
                    knowledge_base_id: id.clone(),
                    patch: KnowledgeSettingsPatch::Chunking(KnowledgeChunkSettings {
                        parent_child: true,
                        parent_size: 1024,
                        child_size: 128,
                        ..Default::default()
                    }),
                })
                .await
                .unwrap();
        }
        ids["libraries"][lib["knowledgeBaseId"].as_str().unwrap()] = json!(id);
    }
    for doc in rows(&data.join("manifest.jsonl")) {
        ids["documents"][doc["documentId"].as_str().unwrap()] = json!(uid());
    }
    std::fs::write(root.join("ids.json"), ids.to_string()).unwrap();
    ids
}

async fn ingest(
    docs: &Arc<KnowledgeDocumentService>,
    data: &Path,
    root: &Path,
    ids: &Value,
    pdf: bool,
) {
    use sha2::{Digest, Sha256};
    let manifest = rows(&data.join("manifest.jsonl"));
    let mut pending = HashMap::new();
    let started = Instant::now();
    let existing = documents(docs, ids).await;
    'input: for source in manifest {
        if (source["format"] == "pdf") != pdf {
            continue;
        }
        let short = source["documentId"].as_str().unwrap();
        let id = ids["documents"][short].as_str().unwrap().to_string();
        let base = ids["libraries"][source["knowledgeBaseId"].as_str().unwrap()]
            .as_str()
            .unwrap();
        let path = data
            .join(source["path"].as_str().unwrap())
            .canonicalize()
            .unwrap();
        assert!(path.starts_with(data.join("sources")));
        assert_eq!(source["origin"], "synthetic");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), source["sha256"]);
        if let Some(doc) = existing.iter().find(|doc| doc.id == id) {
            if doc.status == KnowledgeDocumentStatus::Failed {
                if let Err(error) = docs
                    .retry(
                        crate::modules::knowledge::documents::KnowledgeDocumentRequest {
                            knowledge_base_id: base.into(),
                            document_id: id.clone(),
                        },
                    )
                    .await
                {
                    record(
                        &root.join("ingest.jsonl"),
                        json!({"source":short,"status":"failed","error":error}),
                    );
                    continue;
                }
            }
        } else {
            let encoded = STANDARD.encode(bytes);
            loop {
                let result = docs
                    .upload(UploadKnowledgeDocumentRequest {
                        process_after_upload: true,
                        expected_revision: None,
                        knowledge_base_id: base.into(),
                        document_id: id.clone(),
                        relative_path: path.file_name().unwrap().to_str().unwrap().into(),
                        tags: vec![short.into()],
                        engine: if pdf {
                            ParserEngineKind::MinerU
                        } else {
                            ParserEngineKind::MarkItDown
                        },
                        content_base64: encoded.clone(),
                    })
                    .await;
                match result {
                    Ok(_) => break,
                    Err(error) if error.code == "knowledge.document.queue_full" => {
                        record(
                            &root.join("backpressure.jsonl"),
                            json!({"source":short,"code":error.code}),
                        );
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    Err(error) => {
                        record(
                            &root.join("ingest.jsonl"),
                            json!({"source":short,"status":"failed","error":error}),
                        );
                        continue 'input;
                    }
                }
            }
        }
        pending.insert(id, (short.to_owned(), Instant::now()));
    }
    while !pending.is_empty() {
        for doc in documents(docs, ids).await {
            if matches!(
                doc.status,
                KnowledgeDocumentStatus::Waiting | KnowledgeDocumentStatus::Processing
            ) {
                continue;
            }
            let Some((short, submitted)) = pending.remove(&doc.id) else {
                continue;
            };
            let mut row = json!({"source":short,"doc":doc,"status":doc.status,"submittedMs":submitted.elapsed().as_millis()});
            if doc.status == KnowledgeDocumentStatus::Completed {
                let parsed = docs
                    .read_evidence(&doc.knowledge_base_id, &doc.id, &doc.updated_at)
                    .await
                    .unwrap();
                assert!(!parsed.truncated && !parsed.content.is_empty() && doc.chunk_count > 0);
                std::fs::write(
                    root.join("parsed").join(format!("{short}.txt")),
                    parsed.content,
                )
                .unwrap();
                assert!(
                    docs.read_evidence(&doc.knowledge_base_id, &doc.id, "outdated")
                        .await
                        .is_err()
                );
                let traces = docs
                    .traces(
                        crate::modules::knowledge::documents::KnowledgeDocumentRequest {
                            document_id: doc.id.clone(),
                            knowledge_base_id: doc.knowledge_base_id.clone(),
                        },
                    )
                    .await
                    .unwrap();
                row["traces"] = json!(traces);
            }
            record(&root.join("ingest.jsonl"), row);
        }
        if !pending.is_empty() {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }
    record(
        &root.join("stages.jsonl"),
        json!({"stage":"ingest","pdf":pdf,"ms":started.elapsed().as_millis()}),
    );
}
async fn documents(
    docs: &KnowledgeDocumentService,
    ids: &Value,
) -> Vec<crate::modules::knowledge::documents::KnowledgeDocument> {
    let mut all = Vec::new();
    for base in ids["libraries"].as_object().unwrap().values() {
        all.extend(
            docs.list(KnowledgeBaseIdRequest {
                knowledge_base_id: base.as_str().unwrap().into(),
            })
            .await
            .unwrap(),
        );
    }
    all
}
fn selection(job: &Value, ids: &Value) -> Option<KnowledgeSelection> {
    if job["options"].is_null() {
        return None;
    }
    let options: KnowledgeSearchOptions = serde_json::from_value(job["options"].clone()).unwrap();
    let scope = if job["all"] == true {
        KnowledgeScope::All {}
    } else {
        KnowledgeScope::Selected {
            ids: job["knowledgeBaseIds"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    ids["libraries"][v.as_str().unwrap()]
                        .as_str()
                        .unwrap()
                        .to_owned()
                })
                .collect(),
        }
    };
    Some(KnowledgeSelection { scope, options })
}

async fn answer(
    chat: &AiChatService,
    ai: &Arc<AiService>,
    docs: &KnowledgeDocumentService,
    ids: &Value,
    job: &Value,
) -> AppResult<Value> {
    let knowledge = selection(job, ids);
    let query = job["question"].as_str().unwrap();
    if job["path"] == "retrieval" {
        let start = Instant::now();
        let scope = docs.prepare_search(knowledge.unwrap()).await?;
        let receipt = docs
            .search(&scope, query, &CancellationToken::new())
            .await?;
        let elapsed = start.elapsed().as_millis();
        assert!(receipt.hits.iter().all(|hit| {
            scope
                .libraries
                .iter()
                .any(|l| l.id == hit.knowledge_base_id)
        }));
        return Ok(json!({"elapsedMs":elapsed,"receipt":receipt}));
    }
    let desktop = job["path"] == "agent";
    let conv = conversation(chat, desktop, ids["chat"].as_str().unwrap()).await;
    let mut req = request(&conv.id, query);
    req.knowledge = knowledge;
    let start = Instant::now();
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let first = Arc::new(Mutex::new(None));
    let first_delta = first.clone();
    let channel = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let event: Value = serde_json::from_str(&raw).unwrap();
            let payload = &event["payload"];
            match payload["type"].as_str() {
                Some("textDelta") if !payload["delta"].as_str().unwrap_or("").is_empty() => {
                    first_delta
                        .lock()
                        .get_or_insert_with(|| start.elapsed().as_millis());
                }
                Some("questionPanel") if payload["batch"]["questions"].is_array() => {
                    // Single-turn benchmark. The first user-facing question is
                    // the answer under observation. Do not invent a user reply.
                    let _ = tx.try_send(payload.clone());
                }
                Some("failed" | "cancelled" | "completed") => {
                    let _ = tx.try_send(payload.clone());
                }
                _ => (),
            }
        }
        Ok(())
    });
    let task = if desktop {
        chat.start_desktop_generation(ai.clone(), None, req, channel)
            .await?
    } else {
        chat.start_generation(ai.clone(), None, req, channel)
            .await?
    };
    let signal = if let Ok(seconds) = std::env::var("TOOLBOX_RAG_CASE_SECONDS") {
        match tokio::time::timeout(Duration::from_secs(seconds.parse().unwrap()), rx.recv()).await {
            Ok(payload) => payload,
            Err(_) => Some(
                json!({"type":"timeout","code":"test.timeout","message":"超出本次测评超时配置"}),
            ),
        }
    } else {
        rx.recv().await
    };
    let terminal = signal.ok_or_else(|| AppErrorDto::new("test.disconnected", "宿主事件断开"))?;
    let ms = start.elapsed().as_millis();
    let questions = terminal["batch"]["questions"].as_array().map(|items| {
        items
            .iter()
            .filter_map(|item| item["question"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    });
    if questions.is_some() || terminal["type"] == "timeout" {
        chat.cancel_task(&task.task_id).await?;
        // Stream delivery can follow cancellation acknowledgement. Wait for
        // the same task's terminal event before reading back persisted state.
        while let Some(next) = rx.recv().await {
            if matches!(
                next["type"].as_str(),
                Some("failed" | "cancelled" | "completed")
            ) {
                break;
            }
        }
    }
    let message = chat.message(&task.assistant_message_id).await?;
    let mut receipts = Vec::new();
    let mut verified = 0;
    for call in &message.tool_calls {
        if let Some(receipt) = &call.knowledge {
            assert!(
                receipt.hits.iter().all(|h| h.text.is_empty()),
                "document body leaked to conversation history"
            );
            let mut hydrated = receipt.clone();
            for hit in &mut hydrated.hits {
                assert!(
                    receipt
                        .libraries
                        .iter()
                        .any(|l| l.id == hit.knowledge_base_id)
                );
                let doc = docs
                    .read_evidence_at(
                        &hit.knowledge_base_id,
                        &hit.document_id,
                        &hit.version,
                        hit.start_offset,
                        hit.end_offset,
                    )
                    .await?;
                if let (Some(left), Some(right)) = (hit.start_offset, hit.end_offset) {
                    let u: Vec<_> = doc.content.encode_utf16().collect();
                    hit.text = String::from_utf16(&u[left as usize..right as usize]).unwrap();
                    if hit.citation.is_some() {
                        verified += 1;
                    }
                }
            }
            receipts.push(hydrated);
        }
    }
    Ok(json!({
        "status":if questions.is_some() {json!("clarification")} else {json!(message.status)},
        "storedStatus":message.status,"elapsedMs":ms,"firstMs":*first.lock(),
        "answer":questions.as_ref().unwrap_or(&message.content),"questionPanel":terminal["batch"],
        "usage":message.usage,"receipts":receipts,"verifiedLocators":verified,
        "terminal":terminal["type"],"code":terminal["code"],"error":terminal["message"].as_str(),
        "tools":message.tool_calls.iter().map(|c|json!({"name":c.name,"status":c.status,"preflight":c.id.starts_with("activity:")})).collect::<Vec<_>>(),
        "conversationId":conv.id,"messageId":task.assistant_message_id
    }))
}

async fn check_boundaries(
    db: &Persistence,
    docs: &Arc<KnowledgeDocumentService>,
    root: &Path,
    ids: &Value,
    tasks: TaskRegistry,
    permits: Arc<Semaphore>,
) {
    use crate::modules::ai::transient_chat::{
        AiTransientChatMessage, AiTransientChatService, StartAiTransientChatRequest,
    };
    let path = root.join("boundaries.jsonl");
    let all = docs
        .prepare_search(KnowledgeSelection {
            scope: KnowledgeScope::All {},
            options: KnowledgeSearchOptions::default(),
        })
        .await
        .unwrap();
    assert_eq!(
        all.libraries.len(),
        ids["libraries"].as_object().unwrap().len()
    );
    assert!(matches!(
        all.selection.scope,
        KnowledgeScope::Selected { .. }
    ));
    let base = ids["libraries"]["kb-engineering"]
        .as_str()
        .unwrap()
        .to_string();
    let scope = |values: Vec<String>| KnowledgeSelection {
        scope: KnowledgeScope::Selected { ids: values },
        options: KnowledgeSearchOptions::default(),
    };
    for (label, bad) in [
        ("empty", vec![]),
        ("duplicate", vec![base.clone(), base.clone()]),
        ("absent", vec![uid()]),
    ] {
        let error = docs.prepare_search(scope(bad)).await.unwrap_err();
        record(&path, json!({"check":label,"rejected":error.code}));
    }
    let one = docs
        .prepare_search(scope(vec![base.clone()]))
        .await
        .unwrap();
    let query = "栖石脚本扩展中心把预览配置保存到哪个文件？";
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(docs.search(&one, query, &cancel).await.is_err());
    let result = docs
        .search(&one, query, &CancellationToken::new())
        .await
        .unwrap();
    let hit = result
        .hits
        .iter()
        .find(|h| h.citation.is_some() && h.text.contains("preview.toml"))
        .unwrap();
    let other = ids["libraries"]["kb-archive"].as_str().unwrap();
    assert!(
        docs.read_evidence(other, &hit.document_id, &hit.version)
            .await
            .is_err()
    );
    assert!(
        docs.read_evidence(&base, &hit.document_id, "removed-version")
            .await
            .is_err()
    );
    assert!(
        docs.read_evidence_at(&base, &hit.document_id, &hit.version, Some(1), None)
            .await
            .is_err()
    );
    assert!(
        docs.read_evidence_at(&base, &hit.document_id, &hit.version, Some(2), Some(1))
            .await
            .is_err()
    );
    let doc = docs
        .read_evidence_at(
            &base,
            &hit.document_id,
            &hit.version,
            hit.start_offset,
            hit.end_offset,
        )
        .await
        .unwrap();
    assert!(doc.content.contains(&hit.text));
    record(
        &path,
        json!({"check":"scope","all":all.libraries.len(),"cancelled":true,
        "crossLibraryRejected":true,"versionRejected":true,"brokenOffsetsRejected":true,"validLocator":true}),
    );
    let ai = Arc::new(AiService::new(AiRepository::from_persistence(db)).unwrap());
    let side = AiTransientChatService::new(tasks, permits).with_knowledge_documents(docs.clone());
    for (name, knowledge) in [
        ("sideEmpty", Some(scope(vec![]))),
        ("sideSelected", Some(scope(vec![base]))),
        ("sidePlain", None),
    ] {
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let channel = Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(json) = body {
                let envelope: Value = serde_json::from_str(&json).unwrap();
                let payload = &envelope["payload"];
                if matches!(
                    payload["type"].as_str(),
                    Some("knowledge" | "failed" | "completed" | "cancelled")
                ) {
                    let _ = tx.try_send(payload.clone());
                }
            }
            Ok(())
        });
        let req = StartAiTransientChatRequest {
            knowledge,
            session_id: uid(),
            model_config_id: Some(ids["chat"].as_str().unwrap().into()),
            messages: vec![AiTransientChatMessage {
                role: AiChatRole::User,
                content: query.into(),
                attachments: vec![],
            }],
            extra_body_selections: vec![],
        };
        side.start(ai.clone(), req, channel).unwrap();
        let mut receipt = None;
        let terminal = loop {
            let event = rx.recv().await.unwrap();
            if event["type"] == "knowledge" {
                assert!(receipt.is_none());
                receipt = Some(event["receipt"].clone());
            } else {
                break event;
            }
        };
        record(
            &path,
            json!({"check":name,"terminal":terminal,"receipt":receipt}),
        );
        assert_eq!(receipt.is_some(), name != "sidePlain");
        if name == "sideEmpty" {
            assert_eq!(terminal["type"], "failed");
            assert!(
                receipt.unwrap()["warnings"]
                    .as_array()
                    .is_some_and(|w| !w.is_empty())
            );
        } else {
            assert_eq!(terminal["type"], "completed");
            if let Some(receipt) = receipt {
                assert_eq!(receipt["libraries"].as_array().unwrap().len(), 1);
                assert!(
                    receipt["hits"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|h| h["text"] == "")
                );
            }
        }
    }
    side.shutdown();
    side.wait_for_shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "isolated knowledge benchmark with three local inference and storage endpoints"]
async fn knowledge_rag_local_e2e() {
    let root = PathBuf::from(std::env::var_os("TOOLBOX_RAG_RUN").unwrap())
        .canonicalize()
        .unwrap();
    let data = PathBuf::from(std::env::var_os("TOOLBOX_RAG_DATA").unwrap())
        .canonicalize()
        .unwrap();
    assert!(root.join(".isolated-rag").is_file());
    std::fs::create_dir_all(root.join("parsed")).unwrap();
    let db = Persistence::for_test(
        &root.join("isolated-rag.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    assert!(db.is_available());
    let ids = if root.join("ids.json").exists() {
        read_json(&root.join("ids.json"))
    } else {
        configure(&db, &data, &root).await
    };
    let tasks = TaskRegistry::default();
    let permits = Arc::new(Semaphore::new(4));
    let docs = KnowledgeDocumentService::new(&db, &root, tasks.clone(), permits.clone()).unwrap();
    match std::env::var("TOOLBOX_RAG_STAGE").unwrap().as_str() {
        "revision" => revision_probe(&docs, &ids, &root).await,
        "ingest" | "parents" => ingest(&docs, &data, &root, &ids, false).await,
        "pdf" => ingest(&docs, &data, &root, &ids, true).await,
        "checks" => check_boundaries(&db, &docs, &root, &ids, tasks, permits).await,
        "history" => history::run(&db, &docs, &root, &ids, tasks, permits).await,
        "queries" => {
            let ai = Arc::new(AiService::new(AiRepository::from_persistence(&db)).unwrap());
            let chat = AiChatService::new(&db, &root, tasks, permits, None)
                .with_knowledge_documents(docs.clone());
            for job in rows(&root.join("jobs.jsonl")) {
                let start_ms = chrono::Utc::now().timestamp_millis();
                let result = answer(&chat, &ai, &docs, &ids, &job).await;
                let outcome = match result {
                    Ok(v) => v,
                    Err(err) => json!({"status":"failed","code":err.code,"error":err.message}),
                };
                eprintln!(
                    "{} {} {}ms {}",
                    job["jobId"], outcome["status"], outcome["elapsedMs"], outcome["code"]
                );
                record(
                    &root.join("observations.jsonl"),
                    json!({"job":job,"result":outcome,"startedAtMs":start_ms,"finishedAtMs":chrono::Utc::now().timestamp_millis()}),
                );
            }
            chat.shutdown();
            chat.wait_for_shutdown().await;
        }
        _ => panic!("unknown isolated benchmark stage"),
    }
    docs.shutdown();
    docs.wait_for_shutdown().await;
    db.close().await;
}

// Let a loopback test build reproduce the exact IPC schema without building
// another copy of the entire desktop library. No workspace file is edited.
#[cfg(feature = "binding-export")]
#[test]
#[ignore = "requires an explicit isolated run directory"]
fn knowledge_rag_export_schema() {
    let root = PathBuf::from(std::env::var_os("TOOLBOX_RAG_RUN").unwrap());
    assert!(root.join(".isolated-rag").is_file());
    crate::export_bindings(&root.join("bindings.ts")).unwrap();
}
async fn revision_probe(docs: &Arc<KnowledgeDocumentService>, ids: &Value, root: &Path) {
    use crate::modules::knowledge::documents::KnowledgeDocumentRequest;
    let base = ids["libraries"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    let id = uid();
    let path = format!("更新验证-{id}.txt");
    let request = |expected: Option<String>, content: &[u8]| UploadKnowledgeDocumentRequest {
        process_after_upload: true,
        knowledge_base_id: base.clone(),
        document_id: id.clone(),
        relative_path: path.clone(),
        tags: vec!["独立验证".into()],
        engine: ParserEngineKind::MarkItDown,
        content_base64: STANDARD.encode(content),
        expected_revision: expected,
    };
    let entry = || KnowledgeDocumentRequest {
        knowledge_base_id: base.clone(),
        document_id: id.clone(),
    };
    let file = root.join("revision.jsonl");
    let stamp = || chrono::Utc::now().timestamp_millis();
    let prefix = (0..256)
        .map(|n| format!("地形图第{n}处道路标记"))
        .collect::<String>();
    let original = format!("{prefix}虹桥渡口校验码为GLASS421");
    let edited = format!("{prefix}虹桥渡口校验码为MOON8721");
    let initial_start = stamp();
    docs.upload(request(None, original.as_bytes()))
        .await
        .unwrap();
    let original_doc = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let q = docs.queue_progress().await.unwrap();
            if q.waiting + q.processing == 0 {
                break documents(docs, ids)
                    .await
                    .into_iter()
                    .find(|d| d.id == id)
                    .unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(original_doc.status, KnowledgeDocumentStatus::Completed);
    assert!(original_doc.chunk_count > 2);
    let revision = original_doc.updated_at.clone();
    record(
        &file,
        json!({"phase":"initial","startMs":initial_start,"endMs":stamp(),"chunks":original_doc.chunk_count,"revision":revision}),
    );
    let start = stamp();
    let same = docs
        .upload(request(Some(revision.clone()), original.as_bytes()))
        .await
        .unwrap();
    assert_eq!(same.updated_at, revision);
    record(
        &file,
        json!({"phase":"same","startMs":start,"endMs":stamp(),"revision":same.updated_at}),
    );
    let start = stamp();
    let current = docs
        .upload(request(Some(revision.clone()), edited.as_bytes()))
        .await
        .unwrap();
    assert_ne!(current.updated_at, revision);
    assert_eq!(current.chunk_count, original_doc.chunk_count);
    record(
        &file,
        json!({"phase":"edited","startMs":start,"endMs":stamp(),"chunks":current.chunk_count,"revision":current.updated_at}),
    );
    let start = stamp();
    let stale = docs
        .upload(request(Some(revision.clone()), original.as_bytes()))
        .await
        .unwrap_err();
    assert_eq!(stale.code, "knowledge.document.revision_conflict");
    assert!(docs.read_evidence(&base, &id, &revision).await.is_err());
    let failed = docs
        .upload(request(Some(current.updated_at.clone()), &[0xff]))
        .await
        .unwrap_err();
    assert_eq!(failed.code, "knowledge.document.encoding");
    let actual = docs
        .read_evidence(&base, &id, &current.updated_at)
        .await
        .unwrap();
    assert_eq!(actual.content, edited);
    record(
        &file,
        json!({"phase":"rollback","startMs":start,"endMs":stamp(),"conflict":stale.code,"rejected":failed.code,"keptPublishedText":true,"oldReferenceInvalid":true}),
    );
    let mut tags = request(Some(current.updated_at.clone()), edited.as_bytes());
    tags.tags = vec!["标签修订".into()];
    let start = stamp();
    let tagged = docs.upload(tags).await.unwrap();
    assert_eq!(tagged.tags, ["标签修订"]);
    record(
        &file,
        json!({"phase":"tags","startMs":start,"endMs":stamp(),"revision":tagged.updated_at}),
    );
    let selection = KnowledgeSelection {
        scope: KnowledgeScope::Selected {
            ids: vec![base.clone()],
        },
        options: serde_json::from_value(json!({"mode":"hybrid","vectorWeight":0.2,"topK":3}))
            .unwrap(),
    };
    let scope = docs.prepare_search(selection).await.unwrap();
    let receipt = docs
        .search(&scope, "虹桥渡口校验码 MOON8721", &CancellationToken::new())
        .await
        .unwrap();
    assert!(receipt.hits.iter().any(|hit| hit.document_id == id
        && hit.citation.is_some()
        && hit.version == tagged.updated_at
        && hit.text.contains("MOON8721")));
    assert!(!receipt.hits.iter().any(|hit| hit.text.contains("GLASS421")));
    record(
        &file,
        json!({"phase":"read","newVersion":true,"oldTextAbsent":true,"elapsedMs":receipt.elapsed_ms}),
    );
    docs.delete(entry()).await.unwrap();
    assert!(
        docs.read_evidence(&base, &id, &tagged.updated_at)
            .await
            .is_err()
    );
    record(&file, json!({"phase":"delete","removed":true}));
}
