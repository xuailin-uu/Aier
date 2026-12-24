//! Human-readable WebDAV files are a projection of the immutable revision log.
//! Keep the last published paths/hashes separately so renames and remote edits
//! cannot silently replace an unrelated file with the same display name.
use super::*;
use crate::modules::quick_drafts::service::decode_text;
use reqwest::header::{HeaderMap, HeaderValue, IF_MATCH};
use serde::{Deserialize, Serialize};

const MANIFEST: &str = "files.json";
const MAX_MANIFEST: usize = 512 * 1024;
const MAX_STAGED: usize = 16;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    path: Vec<String>,
    meta: CloudDocumentMeta,
    hash: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    entries: Vec<Entry>,
}
struct Observed {
    hash: String,
    etag: Option<String>,
}
pub(super) struct Projection {
    entries: Vec<Entry>,
    original: Vec<u8>,
    etag: Option<String>,
    observed: HashMap<Vec<String>, Observed>,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn manifest_url(dav: &Dav) -> AppResult<Url> {
    dav.path_url(&[METADATA_FOLDER.into(), MANIFEST.into()], false)
}
fn guard(etag: Option<&str>) -> AppResult<HeaderMap> {
    let etag = etag.ok_or_else(|| {
        cloud_error(
            "sync_protocol",
            "远端未提供可用的强版本标记（ETag/DAV:getetag），未覆盖已有文件；本地内容已保留",
        )
    })?;
    let mut headers = HeaderMap::new();
    headers.insert(
        IF_MATCH,
        HeaderValue::from_str(etag)
            .map_err(|_| cloud_error("sync_protocol", "远端版本标记无效"))?,
    );
    Ok(headers)
}
fn stage_guard(etag: Option<&str>) -> AppResult<HeaderMap> {
    // A UUID staging resource has one application owner and is never reused.
    // Its source validator is optional; Overwrite:F protects the destination.
    // Do not use this for mutable published files, manifests or legacy paths.
    etag.map_or_else(|| Ok(HeaderMap::new()), |etag| guard(Some(etag)))
}
fn ensure_written(status: StatusCode) -> AppResult<()> {
    if status == StatusCode::PRECONDITION_FAILED {
        return Err(cloud_error(
            "sync_modified",
            "远端在同步期间发生变化，请重新同步；本地修订已保留",
        ));
    }
    expected(status, &[200, 201, 204], "无法更新远端文档")
}
fn checked_envelope(data: &[u8], item: &RemoteRevision) -> AppResult<CloudDocument> {
    let envelope: SyncEnvelope = serde_json::from_slice(data)
        .map_err(|_| cloud_error("invalid_sync_data", "远端修订格式无效"))?;
    let document = envelope.document;
    document.meta.validate()?;
    validate_document_content(document.meta.kind, &document.meta.id, &document.content)?;
    let payload = stored_content_bytes(document.meta.kind, &document.content)?;
    if envelope.schema_version != 1
        || RemoteRevision::from_meta(&document.meta) != *item
        || document.waiting_for_sync
        || document.meta.content_bytes as usize != payload.len()
        || document.meta.content_hash != digest(&payload)
        || document.meta.created_at.len() > 64
        || document.meta.updated_at.len() > 64
    {
        return Err(cloud_error("invalid_sync_data", "远端修订校验失败"));
    }
    drop(payload);
    Ok(document)
}

// Nutstore ignores If-None-Match on PUT. Stage under an unguessable name and
// publish with MOVE/Overwrite:F, which also protects a file created after GET.
// Failed/cancelled staging is bounded and recovered on the next sync after the
// maximum lifetime of a PUT/verify/MOVE group (under 120s), without racing
// another device's staging. A whole paced sync may span many such batches.
pub(super) async fn create_file(dav: &mut Dav, target: Url, body: Vec<u8>) -> AppResult<()> {
    let deadline = dav.operation_deadline;
    dav.operation_deadline = deadline.min(Instant::now() + Duration::from_secs(120));
    let result = create_file_inner(dav, target, body).await;
    dav.operation_deadline = deadline;
    result
}

async fn create_file_inner(dav: &mut Dav, target: Url, body: Vec<u8>) -> AppResult<()> {
    if dav.staged >= MAX_STAGED {
        return Err(cloud_error(
            "sync_budget",
            "同步临时文件已达上限，请五分钟后重试清理",
        ));
    }
    let name = format!(
        "stage-{}-{}.tmp",
        chrono::Utc::now().timestamp(),
        uuid::Uuid::new_v4()
    );
    let source = dav.path_url(&[METADATA_FOLDER.into(), name], false)?;
    dav.staged += 1;
    let (status, _) = dav
        .request(
            Method::PUT,
            source.clone(),
            Some(body.clone()),
            None,
            64 * 1024,
        )
        .await?;
    expected(status, &[201], "无法暂存远端文档")?;
    let (status, saved, etag) = dav
        .request_raw(
            Method::GET,
            source.clone(),
            None,
            MAX_SNAPSHOT_BYTES,
            HeaderMap::new(),
        )
        .await?;
    expected(status, &[200], "无法验证暂存文档")?;
    if saved != body {
        return Err(cloud_error(
            "invalid_sync_data",
            "暂存文件校验失败，未发布到文件目录",
        ));
    }
    let mut headers = stage_guard(etag.as_deref())?;
    headers.insert(
        "Destination",
        HeaderValue::from_str(target.as_str())
            .map_err(|_| cloud_error("invalid_sync_data", "文档目标无效"))?,
    );
    headers.insert("Overwrite", HeaderValue::from_static("F"));
    let (status, _, _) = dav
        .request_details(
            Method::from_bytes(b"MOVE").map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
            source.clone(),
            None,
            64 * 1024,
            headers,
        )
        .await?;
    if status == StatusCode::CREATED {
        dav.staged -= 1;
        return Ok(());
    }
    let cleanup = dav
        .request_details(
            Method::DELETE,
            source,
            None,
            64 * 1024,
            stage_guard(etag.as_deref())?,
        )
        .await;
    if cleanup.is_ok_and(|(status, _, _)| matches!(status.as_u16(), 200 | 204 | 404)) {
        dav.staged -= 1;
    }
    if status == StatusCode::PRECONDITION_FAILED {
        return Err(cloud_error(
            "sync_modified",
            "远端出现同名文件，未覆盖，请重新同步确认",
        ));
    }
    expected(status, &[201], "无法发布远端文档")
}

async fn create_folder(service: &CloudDocumentService, dav: &mut Dav, url: Url) -> AppResult<()> {
    let (status, _) = dav
        .request(
            Method::from_bytes(b"MKCOL").map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
            url.clone(),
            None,
            None,
            65536,
        )
        .await?;
    if status == StatusCode::CREATED {
        return Ok(());
    }
    expected(status, &[403, 405], "无法创建原名文件夹")?;
    let create_status = status;
    let (status, bytes) = dav
        .request(
            Method::from_bytes(b"PROPFIND")
                .map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
            url,
            None,
            Some("0"),
            128 * 1024,
        )
        .await?;
    if status == StatusCode::NOT_FOUND && create_status == StatusCode::FORBIDDEN {
        expected(create_status, &[201], "无法创建原名文件夹")?;
    }
    expected(status, &[207], "同名文件不是可用目录，未覆盖远端文件")?;
    service
        .run(None, move |_| {
            use quick_xml::{Reader, events::Event};
            let mut reader = Reader::from_reader(bytes.as_slice());
            let mut collection = false;
            loop {
                match reader
                    .read_event()
                    .map_err(|_| cloud_error("invalid_sync_data", "远端目录格式无效"))?
                {
                    Event::Empty(event) | Event::Start(event)
                        if event.local_name().as_ref() == b"collection" =>
                    {
                        collection = true
                    }
                    Event::DocType(_) => {
                        return Err(cloud_error(
                            "invalid_sync_data",
                            "远端目录不允许 XML 文档类型",
                        ));
                    }
                    Event::Eof => break,
                    _ => {}
                }
            }
            if !collection {
                return Err(cloud_error(
                    "sync_path_conflict",
                    "远端存在与文件夹同名的文件，未覆盖",
                ));
            }
            Ok(())
        })
        .await
}

pub(super) async fn recover_stages(
    service: &CloudDocumentService,
    dav: &mut Dav,
    listing: Vec<u8>,
) -> AppResult<()> {
    let stages = service
        .run(None, move |_| {
            use quick_xml::{Reader, events::Event};
            let mut reader = Reader::from_reader(listing.as_slice());
            let mut stages = Vec::new();
            loop {
                match reader
                    .read_event()
                    .map_err(|_| cloud_error("invalid_sync_data", "同步目录格式无效"))?
                {
                    Event::Start(event) if event.local_name().as_ref() == b"href" => {
                        let text = reader
                            .read_text(event.name())
                            .map_err(|_| cloud_error("invalid_sync_data", "临时文件路径无效"))?;
                        let text = text.decode().map_err(|_| {
                            cloud_error("invalid_sync_data", "临时文件路径编码无效")
                        })?;
                        let name = text.rsplit('/').next().unwrap_or_default();
                        if let Some((timestamp, id)) = name
                            .strip_prefix("stage-")
                            .and_then(|value| value.strip_suffix(".tmp"))
                            .and_then(|value| value.split_once('-'))
                            && let Ok(timestamp) = timestamp.parse::<i64>()
                            && timestamp > 0
                            && validate_id(id).is_ok()
                        {
                            stages.push((name.to_owned(), timestamp));
                        }
                        if stages.len() > MAX_STAGED {
                            return Err(cloud_error(
                                "sync_budget",
                                "远端临时文件超过预算，已停止同步",
                            ));
                        }
                    }
                    Event::DocType(_) => {
                        return Err(cloud_error(
                            "invalid_sync_data",
                            "同步目录不允许 XML 文档类型",
                        ));
                    }
                    Event::Eof => break,
                    _ => {}
                }
            }
            Ok(stages)
        })
        .await?;
    dav.staged = stages.len();
    let now = chrono::Utc::now().timestamp();
    for (name, timestamp) in stages {
        if now.saturating_sub(timestamp) < 300 {
            continue;
        }
        let url = dav.path_url(&[METADATA_FOLDER.into(), name], false)?;
        let (status, _, etag) = dav
            .request_details(
                Method::HEAD,
                url.clone(),
                None,
                MAX_SNAPSHOT_BYTES,
                HeaderMap::new(),
            )
            .await?;
        if status == StatusCode::NOT_FOUND {
            dav.staged -= 1;
            continue;
        }
        expected(status, &[200], "无法验证过期暂存文件")?;
        let (status, _, _) = dav
            .request_details(
                Method::DELETE,
                url,
                None,
                64 * 1024,
                stage_guard(etag.as_deref())?,
            )
            .await?;
        if status == StatusCode::NOT_FOUND {
            dav.staged -= 1;
            continue;
        }
        ensure_written(status)?;
        dav.staged -= 1;
    }
    Ok(())
}

impl Projection {
    pub(super) async fn load(dav: &mut Dav) -> AppResult<Self> {
        let (status, data, etag) = dav
            .request_details(
                Method::GET,
                manifest_url(dav)?,
                None,
                MAX_MANIFEST,
                HeaderMap::new(),
            )
            .await?;
        if status == StatusCode::NOT_FOUND {
            return Ok(Self {
                entries: Vec::new(),
                original: Vec::new(),
                etag: None,
                observed: HashMap::new(),
            });
        }
        expected(status, &[200], "无法读取文件同步清单")?;
        // The manifest is small and bounded; parsing/validation is moved to the
        // service's shared blocking budget in receive_edits below.
        Ok(Self {
            entries: Vec::new(),
            original: data,
            etag,
            observed: HashMap::new(),
        })
    }

    pub(super) async fn receive_edits(
        &mut self,
        service: &CloudDocumentService,
        dav: &mut Dav,
        report: &mut CloudSyncReport,
    ) -> AppResult<()> {
        if !self.original.is_empty() {
            let bytes = self.original.clone();
            self.entries = service
                .run(None, move |_| {
                    let manifest: Manifest = serde_json::from_slice(&bytes)
                        .map_err(|_| cloud_error("invalid_sync_data", "文件同步清单无效"))?;
                    if manifest.schema_version != 1 || manifest.entries.len() > MAX_REVISIONS {
                        return Err(cloud_error(
                            "invalid_sync_data",
                            "文件同步清单版本或数量无效",
                        ));
                    }
                    validate_entries(&manifest.entries)?;
                    Ok(manifest.entries)
                })
                .await?;
        }
        for entry in &mut self.entries {
            dav.check()?;
            let source = entry.clone();
            let local = service
                .run(None, move |files| {
                    Ok(files
                        .read_revision(&source.meta.id, &source.meta.revision)
                        .ok())
                })
                .await?;
            let original = if let Some(document) = local {
                document
            } else {
                let item = RemoteRevision::from_meta(&entry.meta);
                let (status, data) = dav
                    .request(
                        Method::GET,
                        dav.file_url(&item.name)?,
                        None,
                        None,
                        MAX_ENVELOPE,
                    )
                    .await?;
                expected(status, &[200], "文件清单的原始修订缺失，请重试")?;
                service
                    .run(None, move |_| checked_envelope(&data, &item))
                    .await?
            };
            if original.meta != entry.meta {
                return Err(cloud_error(
                    "invalid_sync_data",
                    "文件同步清单与原始修订不匹配",
                ));
            }
            let expected_hash = service
                .run(None, move |_| {
                    Ok(digest(&transfer_content_bytes(&original)?))
                })
                .await?;
            if expected_hash != entry.hash {
                return Err(cloud_error(
                    "invalid_sync_data",
                    "文件同步清单正文校验不匹配",
                ));
            }
            if entry.meta.kind == CloudDocumentKind::Folder {
                continue;
            }
            let (status, bytes, etag) = dav
                .request_details(
                    Method::GET,
                    dav.path_url(&entry.path, false)?,
                    None,
                    MAX_SNAPSHOT_BYTES,
                    HeaderMap::new(),
                )
                .await?;
            if status == StatusCode::NOT_FOUND {
                continue;
            }
            expected(status, &[200], "无法读取远端正文")?;
            let meta = entry.meta.clone();
            let (hash, incoming) = service
                .run(None, move |_| {
                    let hash = digest(&bytes);
                    Ok((hash, (bytes, meta)))
                })
                .await?;
            if hash != entry.hash {
                let (bytes, mut meta) = incoming;
                let changed = service
                    .run(None, move |files| {
                        // A previous attempt may have written the native file
                        // before losing its manifest acknowledgement. Reuse the
                        // already received revision instead of inventing a conflict.
                        if let Ok(current) = files.read(&meta.id)
                            && !current.waiting_for_sync
                            && !current.meta.deleted
                            && transfer_content_bytes(&current)? == bytes
                        {
                            return Ok((current.meta, (false, false)));
                        }
                        let (content, encoding) = if meta.kind == CloudDocumentKind::Binary {
                            (binary_content(&bytes), meta.encoding)
                        } else {
                            decode_text(&bytes).map_err(|_| {
                                cloud_error(
                                    "invalid_sync_data",
                                    "远端正文不是受支持的文本编码，本地内容已保留",
                                )
                            })?
                        };
                        validate_document_content(meta.kind, &meta.id, &content)?;
                        let key = format!(
                            "webdav-content:{}:{}:{}",
                            meta.id,
                            meta.revision,
                            digest(&bytes)
                        );
                        let hash = Sha256::digest(key.as_bytes());
                        let mut id = [0; 16];
                        id.copy_from_slice(&hash[..16]);
                        meta.base_revision = Some(meta.revision.clone());
                        meta.revision = uuid::Uuid::from_bytes(id).to_string();
                        meta.encoding = encoding;
                        let payload = stored_content_bytes(meta.kind, &content)?;
                        meta.content_hash = digest(&payload);
                        meta.content_bytes = payload.len() as u32;
                        drop(payload);
                        // Derive a stable timestamp too: retries on another device
                        // must not assign different metadata to the same revision.
                        meta.last_operation = None;
                        let document = CloudDocument {
                            meta: meta.clone(),
                            content,
                            waiting_for_sync: false,
                        };
                        let applied = files.receive_sync(document, false)?;
                        Ok((meta, applied))
                    })
                    .await?;
                report.downloaded += u32::from(changed.1.0);
                report.conflicts += u32::from(changed.1.1);
                entry.meta = changed.0;
                entry.hash = hash.clone();
            }
            self.observed
                .insert(entry.path.clone(), Observed { hash, etag });
        }
        Ok(())
    }

    pub(super) async fn publish(
        &mut self,
        service: &CloudDocumentService,
        dav: &mut Dav,
        catalog: Vec<CloudDocumentMeta>,
        verified: &HashSet<String>,
    ) -> AppResult<()> {
        let entries = service.run(None, move |_| project(&catalog)).await?;
        // Recovery never scans arbitrary local history or downloads extra
        // revisions: only records already verified by this bounded sync qualify.
        let mut history_budget = MAX_TRANSFER;
        for mut entry in entries.clone() {
            dav.check()?;
            let url = dav.path_url(&entry.path, entry.meta.kind == CloudDocumentKind::Folder)?;
            if entry.meta.kind == CloudDocumentKind::Folder {
                create_folder(service, dav, url).await?;
                continue;
            }
            let meta = entry.meta.clone();
            let (bytes, hash) = service
                .run(None, move |files| {
                    let document = files.read(&meta.id)?;
                    if document.waiting_for_sync || document.meta != meta {
                        return Err(cloud_error("sync_modified", "文档已改变，请重新同步"));
                    }
                    let bytes = transfer_content_bytes(&document)?;
                    if bytes.len() > content_limit(meta.kind) {
                        return Err(cloud_error("sync_budget", "原编码文档超过传输大小限制"));
                    }
                    let hash = digest(&bytes);
                    Ok((bytes, hash))
                })
                .await?;
            entry.hash = hash.clone();
            if !self.observed.contains_key(&entry.path) {
                let (status, bytes, etag) = dav
                    .request_details(
                        Method::GET,
                        url.clone(),
                        None,
                        MAX_SNAPSHOT_BYTES,
                        HeaderMap::new(),
                    )
                    .await?;
                if status != StatusCode::NOT_FOUND {
                    expected(status, &[200], "无法读取同名远端文件")?;
                    let hash = service.run(None, move |_| Ok(digest(&bytes))).await?;
                    self.observed
                        .insert(entry.path.clone(), Observed { hash, etag });
                }
            }
            let observed = self.observed.get(&entry.path);
            if observed.is_some_and(|value| value.hash == hash) {
                continue;
            }
            if let Some(value) = observed {
                let mut owned = self.entries.iter().any(|old| {
                    old.meta.id == entry.meta.id && old.path == entry.path && old.hash == value.hash
                });
                if !owned {
                    let revisions = verified
                        .iter()
                        .filter_map(|name| RemoteRevision::parse(name).ok())
                        .filter(|item| item.id == entry.meta.id && !item.folder)
                        .collect::<Vec<_>>();
                    let current = entry.meta.clone();
                    let observed_hash = value.hash.clone();
                    let remaining = history_budget;
                    let (matches, scanned) = service.run(None, move |files| {
                        if files.meta(&current.id)? != current {
                            return Err(cloud_error("sync_modified", "文档已改变，请重新同步"));
                        }
                        let mut scanned = 0usize;
                        for item in revisions {
                            files.check()?;
                            let Ok(meta) = files.read_revision_meta(&item.id, &item.revision) else { continue; };
                            if meta.deleted || meta.name != current.name || meta.kind != current.kind
                                || meta.parent_id != current.parent_id || RemoteRevision::from_meta(&meta) != item {
                                continue;
                            }
                            // UTF-8 and binary transfer hashes equal their stored
                            // hashes; inspect metadata before reading old payloads.
                            if (meta.kind == CloudDocumentKind::Binary || meta.encoding == crate::modules::quick_drafts::domain::QuickDraftEncoding::Utf8)
                                && meta.content_hash != observed_hash { continue; }
                            let size = meta.content_bytes as usize;
                            if size > remaining.saturating_sub(scanned) {
                                return Err(cloud_error("sync_budget", "历史修订核对超过安全读取预算，本地和远端文件已保留"));
                            }
                            scanned += size;
                            let document = files.read_revision(&item.id, &item.revision)?;
                            let bytes = transfer_content_bytes(&document)?;
                            if bytes.len() <= content_limit(current.kind) && digest(&bytes) == observed_hash {
                                return Ok((true, scanned));
                            }
                        }
                        Ok((false, scanned))
                    }).await?;
                    history_budget = history_budget.saturating_sub(scanned);
                    owned = matches;
                }
                if !owned {
                    return Err(cloud_error(
                        "sync_path_conflict",
                        "远端存在同名的其他文件，已保留双方内容；请在应用中重命名后再同步",
                    ));
                }
                let (status, _, _) = dav
                    .request_details(
                        Method::PUT,
                        url.clone(),
                        Some(bytes.clone()),
                        64 * 1024,
                        guard(value.etag.as_deref())?,
                    )
                    .await?;
                ensure_written(status)?;
            } else {
                create_file(dav, url.clone(), bytes.clone()).await?;
            }
            let (status, saved) = dav
                .request(Method::GET, url, None, None, MAX_SNAPSHOT_BYTES)
                .await?;
            expected(status, &[200], "无法校验远端正文")?;
            if saved != bytes {
                return Err(cloud_error(
                    "sync_modified",
                    "远端正文校验失败，请重新同步；原始修订已保留",
                ));
            }
        }
        let paths = entries
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<HashSet<_>>();
        for old in &self.entries {
            if old.meta.kind == CloudDocumentKind::Folder || paths.contains(&old.path) {
                continue;
            }
            if let Some(value) = self.observed.get(&old.path) {
                if value.hash != old.hash {
                    return Err(cloud_error("sync_modified", "远端旧文件已改变，未删除"));
                }
                let (status, _, _) = dav
                    .request_details(
                        Method::DELETE,
                        dav.path_url(&old.path, false)?,
                        None,
                        64 * 1024,
                        guard(value.etag.as_deref())?,
                    )
                    .await?;
                if status != StatusCode::NOT_FOUND {
                    ensure_written(status)?;
                }
            }
        }
        let next = service
            .run(None, move |files| {
                let mut entries = entries;
                for entry in &mut entries {
                    let document = files.read(&entry.meta.id)?;
                    if document.meta != entry.meta {
                        return Err(cloud_error("sync_modified", "文档已改变，请重新同步"));
                    }
                    entry.hash = digest(&transfer_content_bytes(&document)?);
                }
                serde_json::to_vec(&Manifest {
                    schema_version: 1,
                    entries,
                })
                .map_err(|_| cloud_error("invalid_sync_data", "无法保存文件同步清单"))
            })
            .await?;
        if next.len() > MAX_MANIFEST {
            return Err(cloud_error("sync_budget", "文件清单超过大小限制"));
        }
        if next == self.original {
            return Ok(());
        }
        if self.original.is_empty() {
            create_file(dav, manifest_url(dav)?, next.clone()).await?;
        } else {
            let (status, _, _) = dav
                .request_details(
                    Method::PUT,
                    manifest_url(dav)?,
                    Some(next.clone()),
                    64 * 1024,
                    guard(self.etag.as_deref())?,
                )
                .await?;
            ensure_written(status)?;
        }
        let (status, saved) = dav
            .request(Method::GET, manifest_url(dav)?, None, None, MAX_MANIFEST)
            .await?;
        expected(status, &[200], "无法确认文件同步清单")?;
        if saved != next {
            return Err(cloud_error("sync_modified", "同步清单已改变，请再次同步"));
        }
        Ok(())
    }
}

fn validate_entries(entries: &[Entry]) -> AppResult<()> {
    let mut ids = HashSet::new();
    let mut paths = HashSet::new();
    for entry in entries {
        entry.meta.validate()?;
        if entry.meta.deleted
            || entry.path.is_empty()
            || entry.path.len() > MAX_DEPTH
            || entry.path.last() != Some(&entry.meta.name)
            || entry.path[0].eq_ignore_ascii_case(METADATA_FOLDER)
            || entry.hash.len() != 64
            || !entry.hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !ids.insert(&entry.meta.id)
            || !paths.insert(
                entry
                    .path
                    .iter()
                    .map(|name| name.to_lowercase())
                    .collect::<Vec<_>>(),
            )
        {
            return Err(cloud_error(
                "invalid_sync_data",
                "同步清单包含重复或非法路径",
            ));
        }
        for name in &entry.path {
            validate_name(name)?;
        }
        let parent = entry
            .meta
            .parent_id
            .as_ref()
            .and_then(|id| entries.iter().find(|other| &other.meta.id == id));
        if entry.path.len() == 1 {
            if entry.meta.parent_id.is_some() {
                return Err(cloud_error("invalid_sync_data", "同步清单父目录缺失"));
            }
        } else if !parent.is_some_and(|parent| {
            parent.meta.kind == CloudDocumentKind::Folder
                && parent.path == entry.path[..entry.path.len() - 1]
        }) {
            return Err(cloud_error("invalid_sync_data", "同步清单父目录不匹配"));
        }
    }
    Ok(())
}

fn project(catalog: &[CloudDocumentMeta]) -> AppResult<Vec<Entry>> {
    let mut entries = Vec::new();
    for meta in catalog {
        if meta.deleted {
            continue;
        }
        let mut path = vec![meta.name.clone()];
        let mut parent = meta.parent_id.as_ref();
        let mut hidden = false;
        for _ in 0..MAX_DEPTH {
            let Some(id) = parent else {
                break;
            };
            let folder = catalog
                .iter()
                .find(|item| &item.id == id && item.kind == CloudDocumentKind::Folder)
                .ok_or_else(|| cloud_error("invalid_parent", "同步父目录缺失"))?;
            if folder.deleted {
                hidden = true;
                break;
            }
            path.push(folder.name.clone());
            parent = folder.parent_id.as_ref();
        }
        if hidden {
            continue;
        }
        if parent.is_some() {
            return Err(cloud_error("invalid_parent", "同步目录过深或存在循环"));
        }
        path.reverse();
        entries.push(Entry {
            path,
            meta: meta.clone(),
            hash: digest(b""),
        });
    }
    validate_entries(&entries)?;
    entries.sort_by(|a, b| a.path.len().cmp(&b.path.len()).then(a.path.cmp(&b.path)));
    Ok(entries)
}

/// No receive/publish calls: inspect bytes and provenance without changing heads.
#[cfg(all(test, windows))]
pub(super) async fn inspect_path_conflicts(dav: &mut Dav, root: &std::path::Path) -> AppResult<()> {
    use crate::infrastructure::cloud_document_files::CloudDocumentFiles;
    let (status, listing_bytes) = dav
        .request(
            Method::from_bytes(b"PROPFIND")
                .map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
            dav.path_url(&[METADATA_FOLDER.into()], true)?,
            None,
            Some("1"),
            2 * 1024 * 1024,
        )
        .await?;
    expected(status, &[207], "无法只读检查同步目录")?;
    let revisions = listing(&listing_bytes)?;
    let names = revisions
        .iter()
        .map(|item| item.name.clone())
        .collect::<HashSet<_>>();
    let projection = Projection::load(dav).await?;
    let manifest = if projection.original.is_empty() {
        Vec::new()
    } else {
        let manifest: Manifest = serde_json::from_slice(&projection.original)
            .map_err(|_| cloud_error("invalid_sync_data", "文件同步清单无效"))?;
        validate_entries(&manifest.entries)?;
        manifest.entries
    };
    let files = CloudDocumentFiles::open_read_only(root)?;
    let catalog = files.catalog()?;
    if catalog.len() > MAX_REVISIONS {
        return Err(cloud_error("sync_budget", "只读检查超过文档预算"));
    }
    let entries = project(&catalog)?;
    let candidates = entries
        .into_iter()
        .filter(|entry| {
            entry.meta.kind != CloudDocumentKind::Folder
                && !manifest.iter().any(|old| old.path == entry.path)
        })
        .collect::<Vec<_>>();
    eprintln!(
        "CLOUD_READONLY_CONFLICT localEntries={} manifestEntries={} unrecordedPaths={} remoteRevisions={}",
        catalog.len(),
        manifest.len(),
        candidates.len(),
        revisions.len()
    );
    let mut scanned_bytes = 0usize;
    for (index, entry) in candidates.into_iter().take(6).enumerate() {
        let files = CloudDocumentFiles::open_read_only(root)?;
        let document = files.read(&entry.meta.id)?;
        let current_hash = digest(&transfer_content_bytes(&document)?);
        let mut history = Vec::new();
        for item in revisions
            .iter()
            .filter(|item| item.id == entry.meta.id && !item.folder)
        {
            let Ok(document) = files.read_revision(&item.id, &item.revision) else {
                continue;
            };
            if RemoteRevision::from_meta(&document.meta) != *item
                || document.meta.name != entry.meta.name
                || document.meta.kind != entry.meta.kind
                || document.meta.parent_id != entry.meta.parent_id
            {
                continue;
            }
            let bytes = transfer_content_bytes(&document)?;
            scanned_bytes += bytes.len();
            if scanned_bytes > 32 * 1024 * 1024 {
                return Err(cloud_error("sync_budget", "只读修订检查超过字节预算"));
            }
            history.push((digest(&bytes), names.contains(&item.name)));
        }
        let (status, bytes, _) = dav
            .request_details(
                Method::GET,
                dav.path_url(&entry.path, false)?,
                None,
                MAX_SNAPSHOT_BYTES,
                HeaderMap::new(),
            )
            .await?;
        let remote_hash = digest(&bytes);
        eprintln!(
            "CLOUD_READONLY_CONFLICT candidate={} status={} matchesCurrent={} matchesSameDocumentHistory={} matchingHistoryCount={}",
            index + 1,
            status.as_u16(),
            remote_hash == current_hash,
            history
                .iter()
                .any(|(hash, exists)| hash == &remote_hash && *exists),
            history
                .iter()
                .filter(|(hash, _)| hash == &remote_hash)
                .count()
        );
    }
    eprintln!("CLOUD_READONLY_CONFLICT_DONE requests={}", dav.requests);
    Ok(())
}

pub(super) async fn migrate_legacy(
    service: &CloudDocumentService,
    dav: &mut Dav,
    item: &RemoteRevision,
    exists: bool,
    validated_hash: Option<&str>,
) -> AppResult<()> {
    let source = dav.path_url(std::slice::from_ref(&item.name), false)?;
    let target = dav.file_url(&item.name)?;
    let (status, old, etag) = dav
        .request_details(
            Method::GET,
            source.clone(),
            None,
            MAX_ENVELOPE,
            HeaderMap::new(),
        )
        .await?;
    if status == StatusCode::NOT_FOUND {
        return Ok(());
    }
    expected(status, &[200], "无法读取旧同步记录")?;
    if exists {
        let (status, saved) = dav
            .request(Method::GET, target, None, None, MAX_ENVELOPE)
            .await?;
        expected(status, &[200], "无法验证旧同步记录")?;
        if saved != old {
            return Err(cloud_error(
                "invalid_sync_data",
                "旧记录与元数据中的相同修订不一致，已保留原文件",
            ));
        }
        let (status, _, _) = dav
            .request_details(
                Method::DELETE,
                source,
                None,
                64 * 1024,
                guard(etag.as_deref())?,
            )
            .await?;
        if status != StatusCode::NOT_FOUND {
            ensure_written(status)?;
        }
    } else {
        let hash = service.run(None, move |_| Ok(digest(&old))).await?;
        if validated_hash != Some(hash.as_str()) {
            return Err(cloud_error(
                "sync_modified",
                "旧同步记录已改变，未移动原文件，请重新同步",
            ));
        }
        let mut headers = guard(etag.as_deref())?;
        headers.insert(
            "Destination",
            HeaderValue::from_str(target.as_str())
                .map_err(|_| cloud_error("invalid_sync_data", "迁移目标无效"))?,
        );
        headers.insert("Overwrite", HeaderValue::from_static("F"));
        let (status, _, _) = dav
            .request_details(
                Method::from_bytes(b"MOVE")
                    .map_err(|_| cloud_error("sync_protocol", "协议无效"))?,
                source,
                None,
                64 * 1024,
                headers,
            )
            .await?;
        ensure_written(status)?;
    }
    Ok(())
}
