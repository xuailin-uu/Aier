use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    error::{AppErrorDto, AppResult},
    modules::mcp_market::domain::McpMarketCategoryCounts,
};

const SCHEMA_VERSION: u32 = 1;
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Clone)]
pub struct McpMarketCacheRepository {
    directory: PathBuf,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Snapshot {
    schema_version: u32,
    revision: u64,
    data: McpMarketCategoryCounts,
}

impl McpMarketCacheRepository {
    pub fn new(app_data: &Path) -> Self {
        Self {
            directory: app_data.join("mcp-market"),
        }
    }

    // Called only from the service's bounded blocking worker, under its single-flight lock.
    pub fn load(&self) -> AppResult<Option<McpMarketCategoryCounts>> {
        Ok(self.load_snapshot()?.map(|snapshot| snapshot.data))
    }

    fn load_snapshot(&self) -> AppResult<Option<Snapshot>> {
        let mut best: Option<Snapshot> = None;
        for slot in 0..2 {
            let path = self.directory.join(format!("category-counts-{slot}.json"));
            let file = match File::open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(cache_error("无法读取 MCP 分类数量缓存")),
            };
            let mut bytes = Vec::new();
            file.take(MAX_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| cache_error("无法读取 MCP 分类数量缓存"))?;
            if bytes.len() as u64 > MAX_BYTES {
                continue;
            }
            let Ok(snapshot) = serde_json::from_slice::<Snapshot>(&bytes) else {
                continue;
            };
            if snapshot.schema_version != SCHEMA_VERSION || snapshot.data.validate().is_err() {
                continue;
            }
            if best
                .as_ref()
                .is_none_or(|previous| snapshot.revision > previous.revision)
            {
                best = Some(snapshot);
            }
        }
        Ok(best)
    }

    pub fn save(&self, data: McpMarketCategoryCounts) -> AppResult<()> {
        data.validate()?;
        let revision = self
            .load_snapshot()?
            .map_or(0, |snapshot| snapshot.revision)
            .checked_add(1)
            .ok_or_else(|| cache_error("分类缓存版本已达上限"))?;
        let payload = serde_json::to_vec(&Snapshot {
            schema_version: SCHEMA_VERSION,
            revision,
            data,
        })
        .map_err(|_| cache_error("无法序列化 MCP 分类数量缓存"))?;
        if payload.len() as u64 > MAX_BYTES {
            return Err(cache_error("MCP 分类数量缓存超过大小上限"));
        }
        fs::create_dir_all(&self.directory).map_err(|_| cache_error("无法创建 MCP 缓存目录"))?;
        // Two bounded slots preserve the previous valid snapshot if writing or renaming fails.
        let destination = self
            .directory
            .join(format!("category-counts-{}.json", revision % 2));
        let temporary = self.directory.join("category-counts.pending");
        let result = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&temporary)?;
            file.write_all(&payload)?;
            file.sync_all()?;
            drop(file);
            match fs::remove_file(&destination) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            fs::rename(&temporary, &destination)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
            return Err(cache_error("无法保存 MCP 分类数量缓存"));
        }
        Ok(())
    }
}

fn cache_error(message: &str) -> AppErrorDto {
    AppErrorDto::new("mcp_market.cache_unavailable", message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::mcp_market::domain::McpMarketCategoryCount;

    fn counts(total: u32) -> McpMarketCategoryCounts {
        McpMarketCategoryCounts {
            source_total_count: total,
            counts: vec![McpMarketCategoryCount {
                category: "developer".into(),
                count: total,
            }],
        }
    }

    #[test]
    fn persists_across_repository_instances_and_bounds_file_count() {
        let root = tempfile::tempdir().expect("temporary directory");
        let repository = McpMarketCacheRepository::new(root.path());
        assert!(repository.load().expect("empty cache").is_none());
        for total in 1..=5 {
            repository.save(counts(total)).expect("save cache");
        }
        let reopened = McpMarketCacheRepository::new(root.path());
        assert_eq!(
            reopened
                .load()
                .expect("read cache")
                .expect("saved")
                .source_total_count,
            5
        );
        assert_eq!(
            fs::read_dir(&repository.directory)
                .expect("cache directory")
                .count(),
            2
        );
    }

    #[test]
    fn recovers_previous_slot_when_latest_is_corrupt_and_ignores_pending_data() {
        let root = tempfile::tempdir().expect("temporary directory");
        let repository = McpMarketCacheRepository::new(root.path());
        repository.save(counts(1)).expect("first snapshot");
        repository.save(counts(2)).expect("second snapshot");
        fs::write(
            repository.directory.join("category-counts-0.json"),
            b"{broken",
        )
        .expect("corrupt latest");
        fs::write(
            repository.directory.join("category-counts.pending"),
            b"unfinished",
        )
        .expect("unfinished write");
        assert_eq!(
            repository
                .load()
                .expect("read cache")
                .expect("fallback")
                .source_total_count,
            1
        );
    }

    #[test]
    fn failed_save_keeps_previous_valid_snapshot() {
        let root = tempfile::tempdir().expect("temporary directory");
        let repository = McpMarketCacheRepository::new(root.path());
        repository.save(counts(1)).expect("first snapshot");
        fs::create_dir(repository.directory.join("category-counts.pending"))
            .expect("block temp write");
        assert!(repository.save(counts(2)).is_err());
        assert_eq!(
            repository
                .load()
                .expect("read cache")
                .expect("preserved")
                .source_total_count,
            1
        );
    }

    #[test]
    fn rejects_unknown_fields_versions_and_invalid_or_oversized_payloads() {
        let root = tempfile::tempdir().expect("temporary directory");
        let repository = McpMarketCacheRepository::new(root.path());
        fs::create_dir_all(&repository.directory).expect("cache directory");
        let path = repository.directory.join("category-counts-0.json");
        let valid = serde_json::json!({"schemaVersion": 1, "revision": 1,
            "data": {"sourceTotalCount": 1, "counts": [{"category": "developer", "count": 1}]}});
        for changed in [
            serde_json::json!({"schemaVersion": 99, "revision": 1, "data": valid["data"]}),
            serde_json::json!({"schemaVersion": 1, "revision": 1, "unknown": true, "data": valid["data"]}),
            serde_json::json!({"schemaVersion": 1, "revision": 1, "data": {"sourceTotalCount": 1,
                "counts": [{"category": "developer", "count": -1}]}}),
            serde_json::json!({"schemaVersion": 1, "revision": 1, "data": {"sourceTotalCount": 1,
                "counts": [{"category": "developer", "count": 1}, {"category": "developer", "count": 1}]}}),
        ] {
            fs::write(&path, serde_json::to_vec(&changed).expect("JSON"))
                .expect("invalid snapshot");
            assert!(repository.load().expect("read cache").is_none());
        }
        fs::write(&path, vec![b' '; MAX_BYTES as usize + 1]).expect("oversized snapshot");
        assert!(repository.load().expect("bounded read").is_none());
    }
}
