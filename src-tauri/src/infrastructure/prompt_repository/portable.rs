use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Read, Write},
    path::Path,
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Sqlite, Transaction};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{PromptRepository, insert_prompt_tags};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::cloud_document_files::{atomic_json, ensure_safe_path},
    modules::prompts::domain::{
        MAX_PROMPT_CATEGORIES, MAX_PROMPT_CONTENT_BYTES, MAX_PROMPT_TAGS, MAX_PROMPTS,
        PromptLibrary, validate_category_name, validate_prompt_input, validate_tag_name,
    },
};

const FORMAT: &str = "developer-toolbox.prompt-library";
// JSON can expand a UTF-8 byte to a six-byte escape. The remainder covers the
// bounded title and tag fields and their enclosing records.
const PACKAGE_BYTES: u64 =
    (MAX_PROMPTS as u64 * (6 * MAX_PROMPT_CONTENT_BYTES as u64 + 4_096)) + 128 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Package {
    format: String,
    schema_version: u8,
    library: PortableLibrary,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PortableLibrary {
    categories: Vec<String>,
    tags: Vec<String>,
    prompts: Vec<PortablePrompt>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PortablePrompt {
    title: String,
    content: String,
    category: Option<String>,
    tags: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Preview {
    pub(crate) new_prompts: usize,
    pub(crate) duplicate_prompts: usize,
    pub(crate) title_conflicts: usize,
    pub(crate) new_categories: usize,
    pub(crate) new_tags: usize,
    existing_digest: String,
    prompts: Vec<usize>,
}

impl PortableLibrary {
    fn from_library(library: PromptLibrary) -> Self {
        let mut portable = Self {
            categories: library.categories.into_iter().map(|row| row.name).collect(),
            tags: library.tags.into_iter().map(|row| row.name).collect(),
            prompts: library
                .prompts
                .into_iter()
                .map(|row| PortablePrompt {
                    title: row.title,
                    content: row.content,
                    category: row
                        .category
                        .map(|category| category.name.to_ascii_lowercase()),
                    tags: row
                        .tags
                        .into_iter()
                        .map(|tag| tag.name.to_ascii_lowercase())
                        .collect(),
                })
                .collect(),
        };
        portable.categories.sort_unstable();
        portable.tags.sort_unstable();
        for prompt in &mut portable.prompts {
            prompt.tags.sort_unstable();
        }
        portable
    }

    pub(crate) fn read(path: &Path) -> AppResult<Self> {
        ensure_safe_path(path).map_err(|_| invalid_package())?;
        let meta = std::fs::symlink_metadata(path).map_err(|_| invalid_package())?;
        if !meta.is_file() || meta.len() > PACKAGE_BYTES {
            return Err(invalid_package());
        }
        let file = File::open(path).map_err(|_| invalid_package())?;
        let package: Package =
            serde_json::from_reader(io::BufReader::new(file.take(PACKAGE_BYTES + 1)))
                .map_err(|_| invalid_package())?;
        if package.format != FORMAT
            || package.schema_version != 1
            || digest(&package.library)? != package.sha256
        {
            return Err(invalid_package());
        }
        package.library.validate()?;
        Ok(package.library)
    }

    pub(crate) fn write(self, path: &Path) -> AppResult<()> {
        let sha256 = digest(&self)?;
        atomic_json(
            path,
            &Package {
                format: FORMAT.into(),
                schema_version: 1,
                library: self,
                sha256,
            },
        )
        .map_err(|_| AppErrorDto::new("prompt.export_failed", "无法保存提示词数据包"))
    }

    fn validate(&self) -> AppResult<()> {
        if self.prompts.len() > MAX_PROMPTS as usize
            || self.categories.len() > MAX_PROMPT_CATEGORIES as usize
            || self.tags.len() > MAX_PROMPT_TAGS as usize
        {
            return Err(invalid_package());
        }
        let categories = metadata_names(&self.categories, validate_category_name)?;
        let tags = metadata_names(&self.tags, validate_tag_name)?;
        for prompt in &self.prompts {
            let validated = validate_prompt_input(
                prompt.title.clone(),
                prompt.content.clone(),
                None,
                Vec::new(),
            )
            .map_err(|_| invalid_package())?;
            if validated.title != prompt.title
                || prompt
                    .category
                    .as_ref()
                    .is_some_and(|item| !categories.contains(item))
                || prompt.tags.len() > crate::modules::prompts::domain::MAX_PROMPT_TAGS_PER_PROMPT
                || !prompt.tags.is_sorted_by(|left, right| left < right)
                || prompt.tags.iter().any(|item| !tags.contains(item))
            {
                return Err(invalid_package());
            }
        }
        Ok(())
    }

    fn preview(&self, existing: &PortableLibrary) -> AppResult<Preview> {
        let existing_categories: BTreeSet<_> = existing
            .categories
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect();
        let existing_tags: BTreeSet<_> = existing
            .tags
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect();
        let new_categories = self
            .categories
            .iter()
            .filter(|name| !existing_categories.contains(&name.to_ascii_lowercase()))
            .count();
        let new_tags = self
            .tags
            .iter()
            .filter(|name| !existing_tags.contains(&name.to_ascii_lowercase()))
            .count();
        let mut matching: BTreeSet<_> = existing.prompts.iter().collect();
        let names: BTreeSet<_> = existing
            .prompts
            .iter()
            .map(|item| item.title.as_str())
            .collect();
        let mut prompts = Vec::new();
        let mut duplicate_prompts = 0;
        let mut title_conflicts = 0;
        for (index, prompt) in self.prompts.iter().enumerate() {
            if !matching.insert(prompt) {
                duplicate_prompts += 1;
            } else {
                title_conflicts += usize::from(names.contains(prompt.title.as_str()));
                prompts.push(index);
            }
        }
        if existing.prompts.len() + prompts.len() > MAX_PROMPTS as usize
            || existing.categories.len() + new_categories > MAX_PROMPT_CATEGORIES as usize
            || existing.tags.len() + new_tags > MAX_PROMPT_TAGS as usize
        {
            return Err(AppErrorDto::new(
                "prompt.import_capacity",
                "导入将超过现有提示词、分类或标签容量",
            ));
        }
        Ok(Preview {
            new_prompts: prompts.len(),
            duplicate_prompts,
            title_conflicts,
            new_categories,
            new_tags,
            existing_digest: digest(existing)?,
            prompts,
        })
    }
}

impl PromptRepository {
    pub(crate) async fn portable_library(&self) -> AppResult<PortableLibrary> {
        Ok(PortableLibrary::from_library(self.list_library().await?))
    }

    pub(crate) async fn preview_portable(
        &self,
        source: Arc<PortableLibrary>,
    ) -> AppResult<Preview> {
        let existing = self.portable_library().await?;
        tokio::task::spawn_blocking(move || source.preview(&existing))
            .await
            .map_err(|_| write_failed())?
    }

    pub(crate) async fn apply_portable(
        &self,
        source: Arc<PortableLibrary>,
        approval: &Preview,
        cancel: &CancellationToken,
    ) -> AppResult<()> {
        check_cancelled(cancel)?;
        let mut transaction = self
            .pool()?
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| write_failed())?;
        let current = Self::list_library_on(&mut transaction).await?;
        let mut categories: BTreeMap<_, _> = current
            .categories
            .iter()
            .map(|row| (row.name.to_ascii_lowercase(), row.id.clone()))
            .collect();
        let mut tags: BTreeMap<_, _> = current
            .tags
            .iter()
            .map(|row| (row.name.to_ascii_lowercase(), row.id.clone()))
            .collect();
        let selected = source.clone();
        let planned = tokio::task::spawn_blocking(move || {
            selected.preview(&PortableLibrary::from_library(current))
        })
        .await
        .map_err(|_| write_failed())??;
        if approval != &planned {
            return Err(AppErrorDto::new(
                "prompt.import_stale",
                "提示词库在预览后发生变化，请重新预览导入",
            ));
        }

        let now = chrono::Utc::now().to_rfc3339();
        insert_metadata(
            &mut transaction,
            &source.categories,
            &mut categories,
            "INSERT INTO prompt_categories (id, name, created_at, updated_at) VALUES (?, ?, ?, ?)",
            &now,
            cancel,
        )
        .await?;
        insert_metadata(
            &mut transaction,
            &source.tags,
            &mut tags,
            "INSERT INTO prompt_tags (id, name, created_at, updated_at) VALUES (?, ?, ?, ?)",
            &now,
            cancel,
        )
        .await?;
        let mut order: i64 =
            sqlx::query_scalar("SELECT COALESCE(MAX(sort_order), -1) FROM prompts")
                .fetch_one(&mut *transaction)
                .await
                .map_err(|_| write_failed())?;
        for index in planned.prompts {
            check_cancelled(cancel)?;
            let prompt = &source.prompts[index];
            let category = prompt
                .category
                .as_ref()
                .map(|key| categories.get(key).ok_or_else(invalid_package))
                .transpose()?;
            let tag_ids = prompt
                .tags
                .iter()
                .map(|key| tags.get(key).cloned().ok_or_else(invalid_package))
                .collect::<AppResult<Vec<_>>>()?;
            order = order.checked_add(1).ok_or_else(write_failed)?;
            let id = Uuid::new_v4().to_string();
            sqlx::query("INSERT INTO prompts (id, title, content, category_id, sort_order, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
                .bind(&id).bind(&prompt.title).bind(&prompt.content).bind(category).bind(order).bind(&now).bind(&now)
                .execute(&mut *transaction).await.map_err(|_| write_failed())?;
            insert_prompt_tags(&mut transaction, &id, &tag_ids, &now).await?;
        }
        check_cancelled(cancel)?;
        transaction.commit().await.map_err(|_| write_failed())
    }
}

async fn insert_metadata(
    transaction: &mut Transaction<'_, Sqlite>,
    names: &[String],
    ids: &mut BTreeMap<String, String>,
    statement: &'static str,
    now: &str,
    cancel: &CancellationToken,
) -> AppResult<()> {
    for name in names {
        check_cancelled(cancel)?;
        let key = name.to_ascii_lowercase();
        if let std::collections::btree_map::Entry::Vacant(entry) = ids.entry(key) {
            let id = Uuid::new_v4().to_string();
            sqlx::query(statement)
                .bind(&id)
                .bind(name)
                .bind(now)
                .bind(now)
                .execute(&mut **transaction)
                .await
                .map_err(|_| write_failed())?;
            entry.insert(id);
        }
    }
    Ok(())
}

fn metadata_names(
    names: &[String],
    validate: fn(String) -> AppResult<String>,
) -> AppResult<BTreeSet<String>> {
    let mut unique = BTreeSet::new();
    for name in names {
        if validate(name.clone()).as_ref().ok() != Some(name)
            || !unique.insert(name.to_ascii_lowercase())
        {
            return Err(invalid_package());
        }
    }
    Ok(unique)
}

fn digest(library: &PortableLibrary) -> AppResult<String> {
    struct DigestOutput(Sha256);
    impl Write for DigestOutput {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut output = DigestOutput(Sha256::new());
    serde_json::to_writer(&mut output, library).map_err(|_| invalid_package())?;
    Ok(format!("{:x}", output.0.finalize()))
}

fn invalid_package() -> AppErrorDto {
    AppErrorDto::new(
        "prompt.package_invalid",
        "提示词数据包格式、摘要或关联无法验证",
    )
}
fn write_failed() -> AppErrorDto {
    AppErrorDto::new("prompt.import_failed", "无法写入提示词库")
}
fn check_cancelled(cancel: &CancellationToken) -> AppResult<()> {
    if cancel.is_cancelled() {
        Err(AppErrorDto::new(
            "prompt.import_cancelled",
            "已取消提示词导入",
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::infrastructure::{database::Persistence, protection::TestDataProtector};

    #[tokio::test]
    async fn round_trip_keeps_relations_and_conflicts_and_rejects_stale_approval() {
        let fixture = tempfile::tempdir().unwrap();
        let original = fixture.path().join("source.sqlite");
        let target = fixture.path().join("target.sqlite");
        let source_store = Persistence::for_test(&original, Arc::new(TestDataProtector)).await;
        let target_store = Persistence::for_test(&target, Arc::new(TestDataProtector)).await;
        let source = PromptRepository::from_persistence(&source_store);
        let destination = PromptRepository::from_persistence(&target_store);
        let category = source.create_category("共享分类").await.unwrap();
        let tag = source.create_tag("Rust").await.unwrap();
        source
            .create_prompt(
                &validate_prompt_input(
                    "同名标题".into(),
                    "导入内容".into(),
                    Some(category.id),
                    vec![tag.id],
                )
                .unwrap(),
            )
            .await
            .unwrap();

        let path = fixture.path().join("prompts.json");
        source
            .portable_library()
            .await
            .unwrap()
            .write(&path)
            .unwrap();
        let package = Arc::new(PortableLibrary::read(&path).unwrap());
        let stale = destination.preview_portable(package.clone()).await.unwrap();
        destination
            .create_prompt(
                &validate_prompt_input("同名标题".into(), "现有内容".into(), None, Vec::new())
                    .unwrap(),
            )
            .await
            .unwrap();
        let cancel = CancellationToken::new();
        assert_eq!(
            destination
                .apply_portable(package.clone(), &stale, &cancel)
                .await
                .unwrap_err()
                .code,
            "prompt.import_stale"
        );
        let preview = destination.preview_portable(package.clone()).await.unwrap();
        assert_eq!((preview.new_prompts, preview.title_conflicts), (1, 1));

        let id = Uuid::new_v4();
        target_store
            .create_prompt_import_backup(&target, id)
            .await
            .unwrap();
        destination
            .apply_portable(package.clone(), &preview, &cancel)
            .await
            .unwrap();
        let library = destination.list_library().await.unwrap();
        assert_eq!(library.prompts.len(), 2);
        let imported = library
            .prompts
            .iter()
            .find(|prompt| prompt.content == "导入内容")
            .unwrap();
        assert_eq!(imported.category.as_ref().unwrap().name, "共享分类");
        assert_eq!(imported.tags[0].name, "Rust");
        let repeat = destination.preview_portable(package.clone()).await.unwrap();
        assert_eq!((repeat.new_prompts, repeat.duplicate_prompts), (0, 1));
        destination
            .apply_portable(package, &repeat, &cancel)
            .await
            .unwrap();
        assert_eq!(destination.list_library().await.unwrap().prompts.len(), 2);

        let backup = fixture
            .path()
            .join("database-recovery")
            .join(format!("pre-prompt-import-{id}/tools-desktop.sqlite3"));
        let backup = Persistence::for_test(&backup, Arc::new(TestDataProtector)).await;
        let protected = PromptRepository::from_persistence(&backup)
            .list_library()
            .await
            .unwrap();
        assert_eq!(protected.prompts[0].content, "现有内容");
        assert_eq!(protected.prompts.len(), 1);
        backup.close().await;
        target_store.close().await;
        source_store.close().await;
    }

    #[test]
    fn package_requires_matching_digest_and_existing_relations() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("prompts.json");
        let package = PortableLibrary {
            categories: Vec::new(),
            tags: Vec::new(),
            prompts: vec![PortablePrompt {
                title: "标题".into(),
                content: "正文".into(),
                category: Some("缺失".into()),
                tags: Vec::new(),
            }],
        };
        package.write(&path).unwrap();
        assert!(PortableLibrary::read(&path).is_err());
        let package = PortableLibrary {
            categories: Vec::new(),
            tags: Vec::new(),
            prompts: Vec::new(),
        };
        package.write(&path).unwrap();
        assert!(PortableLibrary::read(&path).is_ok());
        let content = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\"tags\":[]", "\"tags\":[\"changed\"]");
        std::fs::write(&path, content).unwrap();
        assert!(PortableLibrary::read(&path).is_err());
    }
}
