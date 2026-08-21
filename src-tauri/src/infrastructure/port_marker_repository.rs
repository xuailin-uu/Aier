use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{AppErrorDto, AppResult};

const SCHEMA_VERSION: u32 = 1;
const MAX_MARKED_PORTS: usize = 1_024;
const MAX_STORED_GENERATIONS: usize = 3;
const MAX_LOAD_CANDIDATES: usize = 64;
const MAX_CONFIG_BYTES: u64 = 64 * 1024;
const FILE_PREFIX: &str = "development-ports-";
const FILE_SUFFIX: &str = ".json";

#[derive(Clone)]
pub struct PortMarkerRepository {
    inner: Arc<PortMarkerRepositoryInner>,
}

struct PortMarkerRepositoryInner {
    directory: PathBuf,
    state: Mutex<MarkerState>,
}

#[derive(Clone, Default)]
struct MarkerState {
    generation: u64,
    ports: HashSet<u16>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredMarkers {
    schema_version: u32,
    generation: u64,
    ports: Vec<u16>,
}

impl PortMarkerRepository {
    pub fn open(app_data: &Path) -> Self {
        let directory = app_data.join("port-processes");
        let state = load_latest(&directory).unwrap_or_else(|error| {
            tracing::warn!(%error, "failed to load development port markers");
            MarkerState::default()
        });
        Self {
            inner: Arc::new(PortMarkerRepositoryInner {
                directory,
                state: Mutex::new(state),
            }),
        }
    }

    pub fn marked_ports(&self) -> HashSet<u16> {
        self.inner.state.lock().ports.clone()
    }

    pub fn set_marked(&self, port: u16, marked: bool) -> AppResult<()> {
        if port == 0 {
            return Err(AppErrorDto::new(
                "system.port_invalid",
                "端口必须在 1 到 65535 之间",
            ));
        }

        let mut state = self.inner.state.lock();
        if state.ports.contains(&port) == marked {
            return Ok(());
        }

        let mut ports = state.ports.clone();
        if marked {
            if ports.len() >= MAX_MARKED_PORTS {
                return Err(AppErrorDto::new(
                    "storage.resource_limit",
                    "开发端口标记已达到数量上限",
                ));
            }
            ports.insert(port);
        } else {
            ports.remove(&port);
        }
        let generation = state.generation.checked_add(1).ok_or_else(|| {
            AppErrorDto::new("storage.generation_overflow", "开发端口标记版本无效")
        })?;
        persist(&self.inner.directory, generation, &ports)?;
        state.generation = generation;
        state.ports = ports;
        Ok(())
    }
}

fn load_latest(directory: &Path) -> AppResult<MarkerState> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(MarkerState::default());
        }
        Err(error) => {
            tracing::warn!(%error, path = %directory.display(), "failed to read marker directory");
            return Err(storage_error("无法读取开发端口标记"));
        }
    };
    let mut candidates = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            parse_generation(&name).map(|generation| (generation, entry.path()))
        })
        .take(MAX_LOAD_CANDIDATES)
        .collect::<Vec<_>>();
    candidates.sort_unstable_by_key(|candidate| std::cmp::Reverse(candidate.0));
    let latest_generation = candidates
        .first()
        .map(|candidate| candidate.0)
        .unwrap_or_default();

    for (generation, path) in candidates {
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if metadata.len() > MAX_CONFIG_BYTES {
            tracing::warn!(path = %path.display(), "development port marker file is too large");
            continue;
        }
        let Ok(contents) = fs::read(&path) else {
            continue;
        };
        let Ok(stored) = serde_json::from_slice::<StoredMarkers>(&contents) else {
            tracing::warn!(path = %path.display(), "development port marker file is invalid");
            continue;
        };
        if stored.schema_version != SCHEMA_VERSION
            || stored.generation != generation
            || stored.ports.len() > MAX_MARKED_PORTS
            || stored.ports.contains(&0)
        {
            tracing::warn!(path = %path.display(), "development port marker fields are invalid");
            continue;
        }
        let ports = stored.ports.into_iter().collect::<HashSet<_>>();
        if ports.len() > MAX_MARKED_PORTS {
            continue;
        }
        return Ok(MarkerState {
            generation: latest_generation,
            ports,
        });
    }
    Ok(MarkerState {
        generation: latest_generation,
        ports: HashSet::new(),
    })
}

fn persist(directory: &Path, generation: u64, ports: &HashSet<u16>) -> AppResult<()> {
    fs::create_dir_all(directory).map_err(|error| {
        tracing::warn!(%error, path = %directory.display(), "failed to create marker directory");
        storage_error("无法创建开发端口标记目录")
    })?;

    let mut sorted_ports = ports.iter().copied().collect::<Vec<_>>();
    sorted_ports.sort_unstable();
    let payload = serde_json::to_vec_pretty(&StoredMarkers {
        schema_version: SCHEMA_VERSION,
        generation,
        ports: sorted_ports,
    })
    .map_err(|error| {
        tracing::warn!(%error, "failed to serialize development port markers");
        storage_error("无法序列化开发端口标记")
    })?;

    let final_path = directory.join(marker_file_name(generation));
    let temporary_path = directory.join(format!(".markers-{}.tmp", Uuid::new_v4()));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary_path)?;
        file.write_all(&payload)?;
        file.sync_all()?;
        fs::rename(&temporary_path, &final_path)?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary_path);
        tracing::warn!(%error, path = %final_path.display(), "failed to persist development port markers");
        return Err(storage_error("无法保存开发端口标记"));
    }
    prune_old_generations(directory);
    Ok(())
}

fn prune_old_generations(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut generations = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            parse_generation(&name).map(|generation| (generation, entry.path()))
        })
        .collect::<Vec<_>>();
    generations.sort_unstable_by_key(|candidate| std::cmp::Reverse(candidate.0));
    for (_, path) in generations.into_iter().skip(MAX_STORED_GENERATIONS) {
        if let Err(error) = fs::remove_file(&path) {
            tracing::debug!(%error, path = %path.display(), "failed to prune old marker generation");
        }
    }
}

fn marker_file_name(generation: u64) -> String {
    format!("{FILE_PREFIX}{generation:020}{FILE_SUFFIX}")
}

fn parse_generation(name: &str) -> Option<u64> {
    name.strip_prefix(FILE_PREFIX)?
        .strip_suffix(FILE_SUFFIX)?
        .parse()
        .ok()
}

fn storage_error(message: &'static str) -> AppErrorDto {
    AppErrorDto::new("storage.write_failed", message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_survive_repository_reopen_and_removal() {
        let directory = tempfile::tempdir().expect("temp dir");
        let repository = PortMarkerRepository::open(directory.path());
        repository.set_marked(12_345, true).expect("mark port");
        assert!(repository.marked_ports().contains(&12_345));

        let reopened = PortMarkerRepository::open(directory.path());
        assert!(reopened.marked_ports().contains(&12_345));
        reopened.set_marked(12_345, false).expect("unmark port");

        let reopened = PortMarkerRepository::open(directory.path());
        assert!(!reopened.marked_ports().contains(&12_345));
    }

    #[test]
    fn invalid_newer_generation_falls_back_to_last_valid_file() {
        let directory = tempfile::tempdir().expect("temp dir");
        let repository = PortMarkerRepository::open(directory.path());
        repository.set_marked(12_345, true).expect("mark port");
        let marker_directory = directory.path().join("port-processes");
        fs::write(marker_directory.join(marker_file_name(2)), b"{invalid")
            .expect("write invalid marker file");

        let reopened = PortMarkerRepository::open(directory.path());
        assert!(reopened.marked_ports().contains(&12_345));
        reopened
            .set_marked(54_321, true)
            .expect("write after recovery");
        let reopened = PortMarkerRepository::open(directory.path());
        assert!(reopened.marked_ports().contains(&12_345));
        assert!(reopened.marked_ports().contains(&54_321));
    }
}
