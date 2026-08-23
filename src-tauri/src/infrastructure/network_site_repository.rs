use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{AppErrorDto, AppResult};
use crate::modules::network::domain::{
    DeleteNetworkLatencySiteRequest, MAX_LATENCY_TEST_SITES, MAX_SPEED_TEST_SITES,
    NetworkLatencySite, SaveNetworkLatencySiteRequest, SaveSpeedTestSiteRequest, SpeedTestSite,
    validated_latency_site_input, validated_site_input,
};

const SCHEMA_VERSION: u32 = 1;
const MAX_CONFIG_BYTES: u64 = 64 * 1_024;
const MAX_STORED_GENERATIONS: usize = 3;
const FILE_PREFIX: &str = "sites-";
const FILE_SUFFIX: &str = ".json";
const LATENCY_FILE_PREFIX: &str = "latency-sites-";

const CLOUDFLARE_ICON_URL: &str = "https://www.cloudflare.com/img/logo-cloudflare-dark.svg";
const GITHUB_ICON_URL: &str = "https://github.githubassets.com/favicons/favicon.svg";
const GOOGLE_ICON_URL: &str =
    "https://www.gstatic.com/images/branding/googlelogo/svg/googlelogo_clr_74x24px.svg";
const YOUTUBE_ICON_URL: &str = "https://fonts.gstatic.com/s/i/productlogos/youtube/v9/192px.svg";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSites {
    schema_version: u32,
    generation: u64,
    sites: Vec<SpeedTestSite>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLatencySites {
    schema_version: u32,
    generation: u64,
    sites: Vec<NetworkLatencySite>,
}

#[derive(Debug, Clone, Default)]
struct RepositoryState {
    generation: u64,
    custom_sites: Vec<SpeedTestSite>,
    latency_generation: u64,
    custom_latency_sites: Vec<NetworkLatencySite>,
}

#[derive(Clone)]
pub struct NetworkSiteRepository {
    directory: Arc<PathBuf>,
    state: Arc<Mutex<RepositoryState>>,
}

impl NetworkSiteRepository {
    pub fn open(app_data: &Path) -> Self {
        let directory = app_data.join("network");
        let mut state = load(&directory).unwrap_or_else(|error| {
            tracing::warn!(%error, path = %directory.display(), "failed to load network test sites");
            RepositoryState::default()
        });
        match load_latency(&directory) {
            Ok((generation, sites)) => {
                state.latency_generation = generation;
                state.custom_latency_sites = sites;
            }
            Err(error) => {
                tracing::warn!(%error, path = %directory.display(), "failed to load latency test sites")
            }
        }
        Self {
            directory: Arc::new(directory),
            state: Arc::new(Mutex::new(state)),
        }
    }

    pub fn list(&self) -> Vec<SpeedTestSite> {
        let mut sites = built_in_sites();
        sites.extend(self.state.lock().custom_sites.clone());
        sites
    }

    pub fn list_latency(&self) -> Vec<NetworkLatencySite> {
        let mut sites = built_in_latency_sites();
        sites.extend(self.state.lock().custom_latency_sites.clone());
        sites
    }

    pub fn save(&self, request: SaveSpeedTestSiteRequest) -> AppResult<Vec<SpeedTestSite>> {
        let request = validated_site_input(request)?;
        let mut state = self.state.lock();
        let mut next = state.clone();
        let built_ins = built_in_sites();
        if request
            .id
            .as_ref()
            .is_some_and(|id| built_ins.iter().any(|site| &site.id == id))
        {
            return Err(AppErrorDto::new(
                "network.built_in_site_read_only",
                "内置测速站点不可编辑，可新增自定义站点",
            ));
        }

        let total_after_save =
            built_ins.len() + next.custom_sites.len() + usize::from(request.id.is_none());
        if total_after_save > MAX_SPEED_TEST_SITES {
            return Err(AppErrorDto::new(
                "network.site_limit_reached",
                "测速站点最多保存 16 个",
            ));
        }

        let normalized_url = request.url.to_ascii_lowercase();
        if next.custom_sites.iter().any(|site| {
            site.url.to_ascii_lowercase() == normalized_url
                && request.id.as_deref() != Some(site.id.as_str())
        }) || built_ins
            .iter()
            .any(|site| site.url.to_ascii_lowercase() == normalized_url)
        {
            return Err(
                AppErrorDto::new("network.duplicate_site_url", "该测速网址已经存在")
                    .with_field("url"),
            );
        }

        match request.id {
            Some(id) => {
                let site = next
                    .custom_sites
                    .iter_mut()
                    .find(|site| site.id == id)
                    .ok_or_else(|| {
                        AppErrorDto::new("network.site_not_found", "测速站点不存在或已被删除")
                    })?;
                site.name = request.name;
                site.url = request.url;
                site.icon_url = request.icon_url;
                site.svg_path = request.svg_path;
            }
            None => next.custom_sites.push(SpeedTestSite {
                id: Uuid::new_v4().to_string(),
                name: request.name,
                url: request.url,
                icon_url: request.icon_url,
                svg_path: request.svg_path,
                built_in: false,
            }),
        }
        next.custom_sites
            .sort_by(|left, right| left.name.cmp(&right.name));
        next.generation = next.generation.saturating_add(1);
        persist(&self.directory, &next)?;
        *state = next;
        let mut sites = built_ins;
        sites.extend(state.custom_sites.clone());
        Ok(sites)
    }

    pub fn delete(&self, id: &str) -> AppResult<Vec<SpeedTestSite>> {
        if built_in_sites().iter().any(|site| site.id == id) {
            return Err(AppErrorDto::new(
                "network.built_in_site_read_only",
                "内置测速站点不可删除",
            ));
        }
        let mut state = self.state.lock();
        let mut next = state.clone();
        let previous_len = next.custom_sites.len();
        next.custom_sites.retain(|site| site.id != id);
        if previous_len == next.custom_sites.len() {
            return Err(AppErrorDto::new(
                "network.site_not_found",
                "测速站点不存在或已被删除",
            ));
        }
        next.generation = next.generation.saturating_add(1);
        persist(&self.directory, &next)?;
        *state = next;
        let mut sites = built_in_sites();
        sites.extend(state.custom_sites.clone());
        Ok(sites)
    }

    pub fn save_latency(
        &self,
        request: SaveNetworkLatencySiteRequest,
    ) -> AppResult<Vec<NetworkLatencySite>> {
        let request = validated_latency_site_input(request)?;
        let mut state = self.state.lock();
        let mut next = state.clone();
        let built_ins = built_in_latency_sites();
        if request
            .id
            .as_ref()
            .is_some_and(|id| built_ins.iter().any(|site| &site.id == id))
        {
            return Err(AppErrorDto::new(
                "network.built_in_latency_site_read_only",
                "内置延迟站点不可编辑，可新增自定义站点",
            ));
        }
        let total_after_save =
            built_ins.len() + next.custom_latency_sites.len() + usize::from(request.id.is_none());
        if total_after_save > MAX_LATENCY_TEST_SITES {
            return Err(AppErrorDto::new(
                "network.latency_site_limit_reached",
                "延迟检测站点最多保存 16 个",
            ));
        }
        let normalized_url = request.url.to_ascii_lowercase();
        if next.custom_latency_sites.iter().any(|site| {
            site.url.to_ascii_lowercase() == normalized_url
                && request.id.as_deref() != Some(site.id.as_str())
        }) || built_ins
            .iter()
            .any(|site| site.url.to_ascii_lowercase() == normalized_url)
        {
            return Err(AppErrorDto::new(
                "network.duplicate_latency_site_url",
                "该延迟检测网址已经存在",
            )
            .with_field("url"));
        }

        match request.id {
            Some(id) => {
                let site = next
                    .custom_latency_sites
                    .iter_mut()
                    .find(|site| site.id == id)
                    .ok_or_else(|| {
                        AppErrorDto::new(
                            "network.latency_site_not_found",
                            "延迟检测站点不存在或已被删除",
                        )
                    })?;
                site.name = request.name;
                site.url = request.url;
                site.icon_url = request.icon_url;
                site.icon_name = request.icon_name;
            }
            None => next.custom_latency_sites.push(NetworkLatencySite {
                id: Uuid::new_v4().to_string(),
                name: request.name,
                url: request.url,
                icon_url: request.icon_url,
                icon_name: request.icon_name,
                built_in: false,
            }),
        }
        next.custom_latency_sites
            .sort_by(|left, right| left.name.cmp(&right.name));
        next.latency_generation = next.latency_generation.saturating_add(1);
        persist_latency(&self.directory, &next)?;
        *state = next;
        let mut sites = built_ins;
        sites.extend(state.custom_latency_sites.clone());
        Ok(sites)
    }

    pub fn delete_latency(
        &self,
        request: DeleteNetworkLatencySiteRequest,
    ) -> AppResult<Vec<NetworkLatencySite>> {
        if built_in_latency_sites()
            .iter()
            .any(|site| site.id == request.id)
        {
            return Err(AppErrorDto::new(
                "network.built_in_latency_site_read_only",
                "内置延迟站点不可删除",
            ));
        }
        let mut state = self.state.lock();
        let mut next = state.clone();
        let previous_len = next.custom_latency_sites.len();
        next.custom_latency_sites
            .retain(|site| site.id != request.id);
        if previous_len == next.custom_latency_sites.len() {
            return Err(AppErrorDto::new(
                "network.latency_site_not_found",
                "延迟检测站点不存在或已被删除",
            ));
        }
        next.latency_generation = next.latency_generation.saturating_add(1);
        persist_latency(&self.directory, &next)?;
        *state = next;
        let mut sites = built_in_latency_sites();
        sites.extend(state.custom_latency_sites.clone());
        Ok(sites)
    }
}

fn built_in_sites() -> Vec<SpeedTestSite> {
    vec![
        SpeedTestSite {
            id: "builtin-cloudflare".to_string(),
            name: "Cloudflare 下载".to_string(),
            url: "https://speed.cloudflare.com/__down?bytes=8000000".to_string(),
            icon_url: Some(CLOUDFLARE_ICON_URL.to_string()),
            svg_path: String::new(),
            built_in: true,
        },
        SpeedTestSite {
            id: "builtin-github".to_string(),
            name: "GitHub 下载".to_string(),
            url: "https://github.com/".to_string(),
            icon_url: Some(GITHUB_ICON_URL.to_string()),
            svg_path: String::new(),
            built_in: true,
        },
    ]
}

fn built_in_latency_sites() -> Vec<NetworkLatencySite> {
    vec![
        NetworkLatencySite {
            id: "builtin-latency-github".to_string(),
            name: "GitHub".to_string(),
            url: "https://www.github.com".to_string(),
            icon_url: Some(GITHUB_ICON_URL.to_string()),
            icon_name: "GitHub".to_string(),
            built_in: true,
        },
        NetworkLatencySite {
            id: "builtin-latency-google".to_string(),
            name: "Google".to_string(),
            url: "https://www.google.com".to_string(),
            icon_url: Some(GOOGLE_ICON_URL.to_string()),
            icon_name: "Google".to_string(),
            built_in: true,
        },
        NetworkLatencySite {
            id: "builtin-latency-youtube".to_string(),
            name: "YouTube".to_string(),
            url: "https://www.youtube.com".to_string(),
            icon_url: Some(YOUTUBE_ICON_URL.to_string()),
            icon_name: "YouTube".to_string(),
            built_in: true,
        },
    ]
}

fn load(directory: &Path) -> AppResult<RepositoryState> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Ok(RepositoryState::default());
    };
    let mut candidates = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            parse_generation(&name).map(|generation| (generation, entry.path()))
        })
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
            continue;
        }
        let Ok(contents) = fs::read(&path) else {
            continue;
        };
        let Ok(stored) = serde_json::from_slice::<StoredSites>(&contents) else {
            continue;
        };
        if stored.schema_version != SCHEMA_VERSION
            || stored.generation != generation
            || stored.sites.len() + built_in_sites().len() > MAX_SPEED_TEST_SITES
            || stored.sites.iter().any(|site| {
                site.built_in
                    || validated_site_input(SaveSpeedTestSiteRequest {
                        id: Some(site.id.clone()),
                        name: site.name.clone(),
                        url: site.url.clone(),
                        icon_url: site.icon_url.clone(),
                        svg_path: site.svg_path.clone(),
                    })
                    .is_err()
            })
        {
            continue;
        }
        return Ok(RepositoryState {
            generation: latest_generation,
            custom_sites: stored.sites,
            latency_generation: 0,
            custom_latency_sites: Vec::new(),
        });
    }
    Ok(RepositoryState {
        generation: latest_generation,
        custom_sites: Vec::new(),
        latency_generation: 0,
        custom_latency_sites: Vec::new(),
    })
}

fn persist(directory: &Path, state: &RepositoryState) -> AppResult<()> {
    fs::create_dir_all(directory).map_err(|error| storage_error(error, "无法创建网络配置目录"))?;
    let payload = serde_json::to_vec_pretty(&StoredSites {
        schema_version: SCHEMA_VERSION,
        generation: state.generation,
        sites: state.custom_sites.clone(),
    })
    .map_err(|error| storage_error(error, "无法序列化测速站点"))?;
    if payload.len() as u64 > MAX_CONFIG_BYTES {
        return Err(AppErrorDto::new(
            "storage.config_too_large",
            "测速站点配置超过大小限制",
        ));
    }

    let final_path = directory.join(file_name(state.generation));
    let temporary_path = directory.join(format!(".network-{}.tmp", Uuid::new_v4()));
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
        return Err(storage_error(error, "无法保存测速站点"));
    }
    prune_old_generations(directory);
    Ok(())
}

fn load_latency(directory: &Path) -> AppResult<(u64, Vec<NetworkLatencySite>)> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Ok((0, Vec::new()));
    };
    let mut candidates = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            parse_latency_generation(&name).map(|generation| (generation, entry.path()))
        })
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
            continue;
        }
        let Ok(contents) = fs::read(&path) else {
            continue;
        };
        let Ok(stored) = serde_json::from_slice::<StoredLatencySites>(&contents) else {
            continue;
        };
        if stored.schema_version != SCHEMA_VERSION
            || stored.generation != generation
            || stored.sites.len() + built_in_latency_sites().len() > MAX_LATENCY_TEST_SITES
            || stored.sites.iter().any(|site| {
                site.built_in
                    || validated_latency_site_input(SaveNetworkLatencySiteRequest {
                        id: Some(site.id.clone()),
                        name: site.name.clone(),
                        url: site.url.clone(),
                        icon_url: site.icon_url.clone(),
                        icon_name: site.icon_name.clone(),
                    })
                    .is_err()
            })
        {
            continue;
        }
        return Ok((latest_generation, stored.sites));
    }
    Ok((latest_generation, Vec::new()))
}

fn persist_latency(directory: &Path, state: &RepositoryState) -> AppResult<()> {
    fs::create_dir_all(directory).map_err(|error| storage_error(error, "无法创建网络配置目录"))?;
    let payload = serde_json::to_vec_pretty(&StoredLatencySites {
        schema_version: SCHEMA_VERSION,
        generation: state.latency_generation,
        sites: state.custom_latency_sites.clone(),
    })
    .map_err(|error| storage_error(error, "无法序列化延迟检测站点"))?;
    if payload.len() as u64 > MAX_CONFIG_BYTES {
        return Err(AppErrorDto::new(
            "storage.config_too_large",
            "延迟检测站点配置超过大小限制",
        ));
    }
    let final_path = directory.join(latency_file_name(state.latency_generation));
    let temporary_path = directory.join(format!(".network-latency-{}.tmp", Uuid::new_v4()));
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
        return Err(storage_error(error, "无法保存延迟检测站点"));
    }
    prune_old_latency_generations(directory);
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
            tracing::debug!(%error, path = %path.display(), "failed to prune old network config");
        }
    }
}

fn file_name(generation: u64) -> String {
    format!("{FILE_PREFIX}{generation:020}{FILE_SUFFIX}")
}

fn parse_generation(name: &str) -> Option<u64> {
    name.strip_prefix(FILE_PREFIX)?
        .strip_suffix(FILE_SUFFIX)?
        .parse()
        .ok()
}

fn latency_file_name(generation: u64) -> String {
    format!("{LATENCY_FILE_PREFIX}{generation:020}{FILE_SUFFIX}")
}

fn parse_latency_generation(name: &str) -> Option<u64> {
    name.strip_prefix(LATENCY_FILE_PREFIX)?
        .strip_suffix(FILE_SUFFIX)?
        .parse()
        .ok()
}

fn prune_old_latency_generations(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut generations = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            parse_latency_generation(&name).map(|generation| (generation, entry.path()))
        })
        .collect::<Vec<_>>();
    generations.sort_unstable_by_key(|candidate| std::cmp::Reverse(candidate.0));
    for (_, path) in generations.into_iter().skip(MAX_STORED_GENERATIONS) {
        if let Err(error) = fs::remove_file(&path) {
            tracing::debug!(%error, path = %path.display(), "failed to prune old latency config");
        }
    }
}

fn storage_error(error: impl std::fmt::Display, message: &'static str) -> AppErrorDto {
    tracing::warn!(%error, "network site storage operation failed");
    AppErrorDto::new("storage.write_failed", message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(name: &str, url: &str) -> SaveSpeedTestSiteRequest {
        SaveSpeedTestSiteRequest {
            id: None,
            name: name.to_string(),
            url: url.to_string(),
            icon_url: None,
            svg_path: "M2 2h20v20H2Z".to_string(),
        }
    }

    fn latency_request(name: &str, url: &str) -> SaveNetworkLatencySiteRequest {
        SaveNetworkLatencySiteRequest {
            id: None,
            name: name.to_string(),
            url: url.to_string(),
            icon_url: None,
            icon_name: name.to_string(),
        }
    }

    #[test]
    fn custom_sites_survive_reopen_and_delete() {
        let directory = tempfile::tempdir().expect("tempdir");
        let repository = NetworkSiteRepository::open(directory.path());
        let sites = repository
            .save(request("测试", "https://example.com/download"))
            .expect("save");
        let custom = sites.iter().find(|site| !site.built_in).expect("custom");

        let reopened = NetworkSiteRepository::open(directory.path());
        assert!(reopened.list().iter().any(|site| site.id == custom.id));
        reopened.delete(&custom.id).expect("delete");
        assert!(reopened.list().iter().all(|site| site.id != custom.id));
    }

    #[test]
    fn duplicate_urls_and_built_in_deletion_are_rejected() {
        let directory = tempfile::tempdir().expect("tempdir");
        let repository = NetworkSiteRepository::open(directory.path());
        repository
            .save(request("一", "https://example.com/download"))
            .expect("first");
        let error = repository
            .save(request("二", "https://example.com/download"))
            .expect_err("duplicate");
        assert_eq!(error.code, "network.duplicate_site_url");
        assert!(repository.delete("builtin-cloudflare").is_err());
    }

    #[test]
    fn failed_persist_rolls_back_in_memory_state() {
        let parent_file = tempfile::NamedTempFile::new().expect("temp file");
        let repository = NetworkSiteRepository::open(parent_file.path());

        assert!(
            repository
                .save(request("测试", "https://example.com/download"))
                .is_err()
        );
        assert!(repository.list().iter().all(|site| site.built_in));
    }

    #[test]
    fn latency_sites_survive_reopen_and_delete() {
        let directory = tempfile::tempdir().expect("tempdir");
        let repository = NetworkSiteRepository::open(directory.path());
        let sites = repository
            .save_latency(latency_request("测试", "https://example.com/health"))
            .expect("save");
        let custom = sites.iter().find(|site| !site.built_in).expect("custom");

        let reopened = NetworkSiteRepository::open(directory.path());
        assert!(
            reopened
                .list_latency()
                .iter()
                .any(|site| site.id == custom.id)
        );
        reopened
            .delete_latency(DeleteNetworkLatencySiteRequest {
                id: custom.id.clone(),
            })
            .expect("delete");
        assert!(
            reopened
                .list_latency()
                .iter()
                .all(|site| site.id != custom.id)
        );
    }

    #[test]
    fn built_in_latency_sites_match_requested_links_and_official_svg_icons() {
        let sites = built_in_latency_sites();

        assert_eq!(sites.len(), 3);
        assert!(sites.iter().all(|site| site.built_in));
        assert!(sites.iter().all(|site| {
            site.icon_url
                .as_deref()
                .is_some_and(|url| url.starts_with("https://") && url.ends_with(".svg"))
        }));
        assert_eq!(
            sites
                .iter()
                .map(|site| site.url.as_str())
                .collect::<Vec<_>>(),
            vec![
                "https://www.github.com",
                "https://www.google.com",
                "https://www.youtube.com",
            ]
        );
    }
}
