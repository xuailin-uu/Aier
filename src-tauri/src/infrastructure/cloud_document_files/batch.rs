//! Frozen plans make retries safe after a lost response or partial publication.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const MAX_RULES: usize = 200;
const MAX_COPY_ENTITIES: usize = 2_000;
const MAX_COPY_BYTES: u64 = 50 * 1024 * 1024;
const MAX_PLAN_BYTES: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchPlan {
    request: CloudBatchRequest,
    targets: Vec<CloudDocumentMeta>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyPlan {
    source: CloudCopySource,
    parent_id: Option<String>,
    entries: Vec<CloudDocumentMeta>,
}

fn derived_id(operation: &str, source: &str) -> String {
    let digest = Sha256::digest(format!("cloud-copy-v1:{operation}:{source}"));
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Uuid::from_bytes(bytes).to_string()
}
fn plan_read<T: DeserializeOwned>(path: &Path) -> AppResult<T> {
    serde_json::from_slice(&read_bounded(path, MAX_PLAN_BYTES)?)
        .map_err(|_| cloud_error("invalid_plan", "批处理恢复记录损坏，原文档保持不变"))
}
fn lineage(
    meta: &CloudDocumentMeta,
    map: &HashMap<&str, &CloudDocumentMeta>,
) -> AppResult<Vec<String>> {
    let mut result = Vec::new();
    let mut parent = meta.parent_id.as_deref();
    while let Some(id) = parent {
        if result.len() >= MAX_DEPTH || result.iter().any(|value| value == id) {
            return Err(cloud_error("invalid_parent", "目录关系存在循环"));
        }
        let ancestor = map
            .get(id)
            .ok_or_else(|| cloud_error("invalid_parent", "父目录尚未到齐"))?;
        result.push(id.to_owned());
        parent = ancestor.parent_id.as_deref();
    }
    result.reverse();
    Ok(result)
}

impl CloudDocumentFiles {
    fn write_plan(&self, path: &Path, plan: &impl Serialize) -> AppResult<()> {
        self.check()?;
        let bytes = serde_json::to_vec(plan).map_err(io_error)?;
        if bytes.len() > MAX_PLAN_BYTES {
            return Err(cloud_error("batch_limit", "批处理恢复记录超过 2 MiB"));
        }
        self.ensure_capacity(bytes.len() as u64)?;
        ensure_safe_path(path)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(io_error)?;
        }
        atomic_json(path, plan)
    }

    pub fn batch(&self, request: CloudBatchRequest) -> AppResult<CloudBatchReport> {
        // Same serialized worker and cancellation owner, extended bounded batch deadline.
        let files = Self {
            root: self.root.clone(),
            library: self.library.clone(),
            cancellation: self.cancellation.clone(),
            deadline: Instant::now() + Duration::from_secs(120),
            #[cfg(test)]
            interrupt_before_publish: self.interrupt_before_publish,
            #[cfg(test)]
            fail_copy_root: self.fail_copy_root,
        };
        files.batch_inner(request)
    }

    fn batch_inner(&self, request: CloudBatchRequest) -> AppResult<CloudBatchReport> {
        validate_id(&request.operation_id)?;
        if request.rules.is_empty() || request.rules.len() > MAX_RULES {
            return Err(cloud_error("batch_limit", "批量选择规则必须为 1 至 200 项"));
        }
        let mut seen = HashSet::new();
        for rule in &request.rules {
            validate_id(&rule.id)?;
            validate_id(&rule.expected_revision)?;
            if !seen.insert(&rule.id) {
                return Err(cloud_error("invalid_selection", "批量选择不能包含重复规则"));
            }
        }
        if let CloudBatchAction::Move(Some(parent)) = &request.action {
            validate_id(parent)?;
        }
        let path = self
            .root
            .join("operations")
            .join(format!("{}.json", request.operation_id));
        let plan: BatchPlan = if path.try_exists().map_err(io_error)? {
            let saved: BatchPlan = plan_read(&path)?;
            if saved.request != request {
                return Err(cloud_error(
                    "operation_conflict",
                    "操作标识已用于不同的批处理",
                ));
            }
            saved
        } else {
            let entries = self.catalog()?;
            let map = entries
                .iter()
                .map(|meta| (meta.id.as_str(), meta))
                .collect::<HashMap<_, _>>();
            let rules = request
                .rules
                .iter()
                .map(|rule| (rule.id.as_str(), rule))
                .collect::<HashMap<_, _>>();
            for rule in &request.rules {
                let meta = map
                    .get(rule.id.as_str())
                    .ok_or_else(|| cloud_error("not_found", "所选项目不存在"))?;
                if meta.revision != rule.expected_revision {
                    return Err(cloud_error(
                        "revision_conflict",
                        "所选项目已更新，请刷新后重新选择",
                    ));
                }
            }
            let mut selected = HashSet::new();
            let mut lines = HashMap::new();
            for meta in &entries {
                let Ok(ancestors) = lineage(meta, &map) else {
                    continue;
                };
                if !meta.deleted && !ancestors.iter().any(|id| map[id.as_str()].deleted) {
                    let rule = std::iter::once(meta.id.as_str())
                        .chain(ancestors.iter().rev().map(String::as_str))
                        .find_map(|id| rules.get(id));
                    if rule.is_some_and(|rule| rule.selected) {
                        selected.insert(meta.id.as_str());
                    }
                }
                lines.insert(meta.id.as_str(), ancestors);
            }
            // A folder with any excluded descendant cannot be processed as a whole.
            let mut partial = HashSet::new();
            for meta in &entries {
                if !meta.deleted
                    && !selected.contains(meta.id.as_str())
                    && lines.get(meta.id.as_str()).is_some_and(|ancestors| {
                        !ancestors.iter().any(|id| map[id.as_str()].deleted)
                    })
                {
                    for id in lines.get(meta.id.as_str()).into_iter().flatten() {
                        partial.insert(id.as_str());
                    }
                }
            }
            let full = selected
                .difference(&partial)
                .copied()
                .collect::<HashSet<_>>();
            let mut targets = entries
                .iter()
                .filter(|meta| {
                    full.contains(meta.id.as_str())
                        && !lines[meta.id.as_str()]
                            .iter()
                            .any(|id| full.contains(id.as_str()))
                })
                .cloned()
                .collect::<Vec<_>>();
            targets.sort_by(|a, b| a.id.cmp(&b.id));
            if targets.is_empty() || targets.len() > MAX_RULES {
                return Err(cloud_error(
                    "batch_limit",
                    "去重后的批量目标必须为 1 至 200 项，请缩小选择范围",
                ));
            }
            let plan = BatchPlan { request, targets };
            self.write_plan(&path, &plan)?;
            plan
        };
        if plan.targets.len() > MAX_RULES {
            return Err(cloud_error("invalid_plan", "批处理目标超过限制"));
        }
        let catalog = self.catalog()?;
        let map = catalog
            .iter()
            .map(|meta| (meta.id.as_str(), meta))
            .collect::<HashMap<_, _>>();
        let mut items = Vec::with_capacity(plan.targets.len());
        for target in plan.targets {
            target.validate()?;
            let result = self.check().and_then(|()| match &plan.request.action {
                CloudBatchAction::Copy => self.copy_document(CopyCloudDocumentRequest {
                    id: target.id.clone(),
                    expected_revision: target.revision.clone(),
                    copy_id: derived_id(&plan.request.operation_id, &target.id),
                    parent_id: target.parent_id.clone(),
                }),
                action => self.change_with_operation(
                    ChangeCloudDocumentRequest {
                        id: target.id.clone(),
                        expected_revision: target.revision.clone(),
                        change: match action {
                            CloudBatchAction::Move(parent) => {
                                CloudDocumentChange::Move(parent.clone())
                            }
                            _ => CloudDocumentChange::Trash,
                        },
                    },
                    Some(&plan.request.operation_id),
                ),
            });
            let ancestors = lineage(&target, &map).unwrap_or_default();
            let (result_id, error) = match result {
                Ok(document) => (Some(document.meta.id), None),
                Err(error) => (None, Some(error)),
            };
            items.push(CloudBatchItem {
                id: target.id,
                name: target.name,
                revision: target.revision,
                ancestors,
                result_id,
                error,
            });
        }
        Ok(CloudBatchReport { items })
    }

    pub(super) fn copy_folder(
        &self,
        request: CopyCloudDocumentRequest,
        source: CloudDocument,
        catalog: Vec<CloudDocumentMeta>,
    ) -> AppResult<CloudDocument> {
        if source.meta.deleted {
            return Err(cloud_error("deleted", "请先恢复文件夹"));
        }
        self.validate_parent(Some(&source.meta.id), source.meta.parent_id.as_deref())?;
        let parent_depth =
            self.validate_parent(Some(&source.meta.id), request.parent_id.as_deref())?;
        let path = self
            .root
            .join("documents")
            .join(&request.copy_id)
            .join("copy-plan.json");
        let source_key = CloudCopySource {
            id: request.id.clone(),
            revision: request.expected_revision.clone(),
        };
        let plan: CopyPlan = if path.try_exists().map_err(io_error)? {
            let plan: CopyPlan = plan_read(&path)?;
            if plan.source != source_key || plan.parent_id != request.parent_id {
                return Err(cloud_error("operation_conflict", "目录副本标识已被使用"));
            }
            plan
        } else {
            let map = catalog
                .iter()
                .map(|meta| (meta.id.as_str(), meta))
                .collect::<HashMap<_, _>>();
            let mut sources = vec![source.meta.clone()];
            for meta in &catalog {
                if meta.id == source.meta.id || meta.deleted {
                    continue;
                }
                let Ok(ancestors) = lineage(meta, &map) else {
                    continue;
                };
                if let Some(position) = ancestors.iter().position(|id| id == &source.meta.id) {
                    if ancestors.iter().any(|id| map[id.as_str()].deleted) {
                        continue;
                    }
                    if parent_depth + ancestors.len() - position >= MAX_DEPTH {
                        return Err(cloud_error("depth_limit", "副本超过 32 层"));
                    }
                    sources.push(meta.clone());
                }
            }
            if sources.len() > MAX_COPY_ENTITIES
                || catalog.len() + sources.len() > MAX_ENTITIES
                || sources
                    .iter()
                    .map(|meta| u64::from(meta.content_bytes))
                    .sum::<u64>()
                    > MAX_COPY_BYTES
            {
                return Err(cloud_error(
                    "batch_limit",
                    "目录副本最多 2,000 项、50 MiB，且不能超过文档库预算",
                ));
            }
            let mut name = None;
            for suffix in 1..=MAX_ENTITIES {
                let ending = format!(" - 副本 {suffix}");
                let candidate = format!(
                    "{}{}",
                    source
                        .meta
                        .name
                        .chars()
                        .take(160 - ending.chars().count())
                        .collect::<String>(),
                    ending
                );
                if check_name_collision(&catalog, None, request.parent_id.as_deref(), &candidate)
                    .is_ok()
                {
                    name = Some(candidate);
                    break;
                }
            }
            let name = name.ok_or_else(|| cloud_error("name_conflict", "无法生成副本名称"))?;
            let ids = sources
                .iter()
                .map(|meta| {
                    (
                        meta.id.clone(),
                        if meta.id == request.id {
                            request.copy_id.clone()
                        } else {
                            derived_id(&request.copy_id, &meta.id)
                        },
                    )
                })
                .collect::<HashMap<_, _>>();
            let now = chrono::Utc::now().to_rfc3339();
            let entries = sources
                .into_iter()
                .map(|mut meta| {
                    let original = meta.id.clone();
                    meta.copied_from = Some(CloudCopySource {
                        id: original.clone(),
                        revision: meta.revision.clone(),
                    });
                    meta.id = ids[&original].clone();
                    meta.parent_id = if original == request.id {
                        request.parent_id.clone()
                    } else {
                        meta.parent_id.as_ref().and_then(|id| ids.get(id)).cloned()
                    };
                    if original == request.id {
                        meta.name = name.clone();
                    }
                    meta.revision = uuid::Uuid::new_v4().to_string();
                    meta.base_revision = None;
                    meta.last_operation = None;
                    meta.pinned = false;
                    meta.created_at = now.clone();
                    meta.updated_at = now.clone();
                    meta
                })
                .collect();
            let plan = CopyPlan {
                source: source_key,
                parent_id: request.parent_id.clone(),
                entries,
            };
            self.write_plan(&path, &plan)?;
            plan
        };
        if plan.entries.is_empty()
            || plan.entries.len() > MAX_COPY_ENTITIES
            || plan.entries[0].id != request.copy_id
        {
            return Err(cloud_error("invalid_plan", "目录副本恢复记录无效"));
        }
        let copy_map = plan
            .entries
            .iter()
            .map(|entry| (entry.id.as_str(), entry))
            .collect::<HashMap<_, _>>();
        if copy_map.len() != plan.entries.len()
            || plan.entries[0].kind != CloudDocumentKind::Folder
            || plan.entries[0].parent_id != request.parent_id
        {
            return Err(cloud_error("invalid_plan", "目录副本结构无效"));
        }
        for entry in &plan.entries {
            entry.validate()?;
            let mut current = entry;
            let mut depth = parent_depth;
            while current.id != request.copy_id {
                depth += 1;
                if depth >= MAX_DEPTH {
                    return Err(cloud_error("depth_limit", "副本恢复后的目录超过 32 层"));
                }
                current = current
                    .parent_id
                    .as_deref()
                    .and_then(|id| copy_map.get(id))
                    .copied()
                    .filter(|parent| parent.kind == CloudDocumentKind::Folder)
                    .ok_or_else(|| cloud_error("invalid_plan", "目录副本父项缺失"))?;
            }
        }
        let known = self.catalog()?;
        if known.len()
            + plan
                .entries
                .iter()
                .filter(|entry| !known.iter().any(|meta| meta.id == entry.id))
                .count()
            > MAX_ENTITIES
            || plan
                .entries
                .iter()
                .map(|entry| u64::from(entry.content_bytes))
                .sum::<u64>()
                > MAX_COPY_BYTES
        {
            return Err(cloud_error("batch_limit", "副本恢复将超过文档库预算"));
        }
        // Children may be committed first but stay hidden until the root head is published.
        for entry in plan.entries.iter().skip(1).chain(plan.entries.first()) {
            self.check()?;
            #[cfg(test)]
            if self.fail_copy_root && entry.id == request.copy_id {
                return Err(cloud_error("copy_interrupted", "模拟根目录发布前中断"));
            }
            entry.validate()?;
            let original = entry
                .copied_from
                .as_ref()
                .ok_or_else(|| cloud_error("invalid_plan", "副本来源缺失"))?;
            let expected_id = if original.id == request.id {
                request.copy_id.clone()
            } else {
                derived_id(&request.copy_id, &original.id)
            };
            if entry.id != expected_id {
                return Err(cloud_error("invalid_plan", "副本标识不匹配"));
            }
            if let Some(existing) = self.catalog()?.iter().find(|meta| meta.id == entry.id) {
                if existing.copied_from != entry.copied_from {
                    return Err(cloud_error("id_conflict", "副本标识已经使用"));
                }
                continue;
            }
            if entry.id == request.copy_id {
                check_name_collision(
                    &self.catalog()?,
                    None,
                    request.parent_id.as_deref(),
                    &entry.name,
                )?;
            }
            let document = self.read_revision(&original.id, &original.revision)?;
            if document.meta.content_hash != entry.content_hash
                || document.meta.content_bytes != entry.content_bytes
            {
                return Err(cloud_error("invalid_plan", "副本内容与冻结修订不匹配"));
            }
            let mut meta = entry.clone();
            // An interrupted revision directory is immutable; retry writes a fresh revision.
            meta.revision = uuid::Uuid::new_v4().to_string();
            let content = copy_content(meta.kind, &meta.id, &document.content)?;
            self.publish(meta, &content)?;
        }
        self.read(&request.copy_id)
    }
}
