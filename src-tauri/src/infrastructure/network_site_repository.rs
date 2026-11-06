use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{AppErrorDto, AppResult};
use crate::modules::network::domain::{
    BUILT_IN_SPEED_TEST_SITES, DeleteNetworkLatencySiteRequest, MAX_LATENCY_TEST_SITES,
    MAX_SPEED_TEST_SITES, NetworkLatencySite, SaveNetworkLatencySiteRequest,
    SaveSpeedTestSiteRequest, SpeedTestSite, validated_latency_site_input, validated_site_input,
};

const LATENCY_SCHEMA_VERSION: u32 = 2;
const SPEED_SCHEMA_VERSION: u32 = 2;
const MAX_CONFIG_BYTES: u64 = 64 * 1_024;
const MAX_STORED_GENERATIONS: usize = 3;
const FILE_PREFIX: &str = "sites-";
const FILE_SUFFIX: &str = ".json";
const LATENCY_FILE_PREFIX: &str = "latency-sites-";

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

#[derive(Debug, Clone)]
struct RepositoryState {
    generation: u64,
    speed_sites: Vec<SpeedTestSite>,
    latency_generation: u64,
    latency_sites: Vec<NetworkLatencySite>,
}

impl Default for RepositoryState {
    fn default() -> Self {
        Self {
            generation: 0,
            speed_sites: built_in_sites(),
            latency_generation: 0,
            latency_sites: built_in_latency_sites(),
        }
    }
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
                state.latency_sites = sites;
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
        self.state.lock().speed_sites.clone()
    }

    pub fn list_latency(&self) -> Vec<NetworkLatencySite> {
        self.state.lock().latency_sites.clone()
    }

    pub fn save(&self, request: SaveSpeedTestSiteRequest) -> AppResult<Vec<SpeedTestSite>> {
        let request = validated_site_input(request)?;
        let mut state = self.state.lock();
        let mut next = state.clone();
        let total_after_save = next.speed_sites.len() + usize::from(request.id.is_none());
        if total_after_save > MAX_SPEED_TEST_SITES {
            return Err(AppErrorDto::new(
                "network.site_limit_reached",
                format!("测速站点最多保存 {MAX_SPEED_TEST_SITES} 个"),
            ));
        }

        let normalized_url = request.url.to_ascii_lowercase();
        if next.speed_sites.iter().any(|site| {
            site.url.to_ascii_lowercase() == normalized_url
                && request.id.as_deref() != Some(site.id.as_str())
        }) {
            return Err(
                AppErrorDto::new("network.duplicate_site_url", "该测速网址已经存在")
                    .with_field("url"),
            );
        }

        match request.id {
            Some(id) => {
                let site = next
                    .speed_sites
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
            None => next.speed_sites.push(SpeedTestSite {
                id: Uuid::new_v4().to_string(),
                name: request.name,
                url: request.url,
                icon_url: request.icon_url,
                svg_path: request.svg_path,
                built_in: false,
            }),
        }
        next.generation = next.generation.saturating_add(1);
        persist(&self.directory, &next)?;
        *state = next;
        Ok(state.speed_sites.clone())
    }

    pub fn delete(&self, id: &str) -> AppResult<Vec<SpeedTestSite>> {
        let mut state = self.state.lock();
        let mut next = state.clone();
        let previous_len = next.speed_sites.len();
        next.speed_sites.retain(|site| site.id != id);
        if previous_len == next.speed_sites.len() {
            return Err(AppErrorDto::new(
                "network.site_not_found",
                "测速站点不存在或已被删除",
            ));
        }
        next.generation = next.generation.saturating_add(1);
        persist(&self.directory, &next)?;
        *state = next;
        Ok(state.speed_sites.clone())
    }

    pub fn save_latency(
        &self,
        request: SaveNetworkLatencySiteRequest,
    ) -> AppResult<Vec<NetworkLatencySite>> {
        let request = validated_latency_site_input(request)?;
        let mut state = self.state.lock();
        let mut next = state.clone();
        let total_after_save = next.latency_sites.len() + usize::from(request.id.is_none());
        if total_after_save > MAX_LATENCY_TEST_SITES {
            return Err(AppErrorDto::new(
                "network.latency_site_limit_reached",
                "延迟检测站点最多保存 16 个",
            ));
        }
        let normalized_url = request.url.to_ascii_lowercase();
        if next.latency_sites.iter().any(|site| {
            site.url.to_ascii_lowercase() == normalized_url
                && request.id.as_deref() != Some(site.id.as_str())
        }) {
            return Err(AppErrorDto::new(
                "network.duplicate_latency_site_url",
                "该延迟检测网址已经存在",
            )
            .with_field("url"));
        }

        match request.id {
            Some(id) => {
                let site = next
                    .latency_sites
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
            None => next.latency_sites.push(NetworkLatencySite {
                id: Uuid::new_v4().to_string(),
                name: request.name,
                url: request.url,
                icon_url: request.icon_url,
                icon_name: request.icon_name,
                built_in: false,
            }),
        }
        next.latency_generation = next.latency_generation.saturating_add(1);
        persist_latency(&self.directory, &next)?;
        *state = next;
        Ok(state.latency_sites.clone())
    }

    pub fn delete_latency(
        &self,
        request: DeleteNetworkLatencySiteRequest,
    ) -> AppResult<Vec<NetworkLatencySite>> {
        let mut state = self.state.lock();
        let mut next = state.clone();
        let previous_len = next.latency_sites.len();
        next.latency_sites.retain(|site| site.id != request.id);
        if previous_len == next.latency_sites.len() {
            return Err(AppErrorDto::new(
                "network.latency_site_not_found",
                "延迟检测站点不存在或已被删除",
            ));
        }
        next.latency_generation = next.latency_generation.saturating_add(1);
        persist_latency(&self.directory, &next)?;
        *state = next;
        Ok(state.latency_sites.clone())
    }
}

fn built_in_sites() -> Vec<SpeedTestSite> {
    const SITES: [(&str, &str, &str, &str); BUILT_IN_SPEED_TEST_SITES] = [
        (
            "deepseek",
            "DeepSeek",
            "https://www.deepseek.com/favicon.ico",
            "deepseek.ico",
        ),
        (
            "douyin",
            "抖音",
            "https://www.douyin.com/favicon.ico",
            "douyin.ico",
        ),
        (
            "bilibili",
            "哔哩哔哩",
            "https://www.bilibili.com/favicon.ico",
            "bilibili.ico",
        ),
        ("jd", "京东", "https://www.jd.com/favicon.ico", "jd.ico"),
        ("qq", "腾讯QQ", "https://im.qq.com/favicon.ico", "qq.ico"),
        (
            "wechat",
            "微信",
            "https://res.wx.qq.com/a/wx_fed/assets/res/NTI4MWU5.ico",
            "wechat.png",
        ),
        (
            "feishu",
            "飞书",
            "https://www.feishu.cn/favicon.ico",
            "feishu.ico",
        ),
        (
            "xiaohongshu",
            "小红书",
            "https://www.xiaohongshu.com/favicon.ico",
            "xiaohongshu.ico",
        ),
    ];
    SITES
        .into_iter()
        .map(|(id, name, url, icon)| SpeedTestSite {
            id: format!("builtin-{id}"),
            name: name.to_string(),
            url: url.to_string(),
            icon_url: Some(format!("/network-sites/{icon}")),
            svg_path: String::new(),
            built_in: true,
        })
        .collect()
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
        if !matches!(stored.schema_version, 1 | SPEED_SCHEMA_VERSION)
            || stored.generation != generation
            || (stored.schema_version == 1 && stored.sites.iter().any(|site| site.built_in))
        {
            continue;
        }
        let mut sites = if stored.schema_version == 1 {
            built_in_sites()
        } else {
            Vec::new()
        };
        sites.extend(stored.sites);
        if !valid_stored_speed_sites(&sites) {
            continue;
        }
        return Ok(RepositoryState {
            generation: latest_generation,
            speed_sites: sites,
            ..RepositoryState::default()
        });
    }
    Ok(RepositoryState {
        generation: latest_generation,
        ..RepositoryState::default()
    })
}

fn valid_stored_speed_sites(sites: &[SpeedTestSite]) -> bool {
    if sites.len() > MAX_SPEED_TEST_SITES {
        return false;
    }
    let defaults = built_in_sites();
    let mut ids = HashSet::new();
    let mut urls = HashSet::new();
    sites.iter().all(|site| {
        !site.id.is_empty()
            && site.id.len() <= 128
            && ids.insert(&site.id)
            && urls.insert(site.url.to_ascii_lowercase())
            && site.built_in == defaults.iter().any(|default| default.id == site.id)
            && validated_site_input(SaveSpeedTestSiteRequest {
                id: Some(site.id.clone()),
                name: site.name.clone(),
                url: site.url.clone(),
                icon_url: site.icon_url.clone(),
                svg_path: if site.built_in && site.svg_path.is_empty() {
                    "M0 0".to_string()
                } else {
                    site.svg_path.clone()
                },
            })
            .is_ok()
    })
}

fn persist(directory: &Path, state: &RepositoryState) -> AppResult<()> {
    fs::create_dir_all(directory).map_err(|error| storage_error(error, "无法创建网络配置目录"))?;
    let payload = serde_json::to_vec_pretty(&StoredSites {
        schema_version: SPEED_SCHEMA_VERSION,
        generation: state.generation,
        sites: state.speed_sites.clone(),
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
        return Ok((0, built_in_latency_sites()));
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
        if !matches!(stored.schema_version, 1 | LATENCY_SCHEMA_VERSION)
            || stored.generation != generation
            || (stored.schema_version == 1 && stored.sites.iter().any(|site| site.built_in))
        {
            continue;
        }
        let mut sites = if stored.schema_version == 1 {
            built_in_latency_sites()
        } else {
            Vec::new()
        };
        sites.extend(stored.sites);
        let defaults = built_in_latency_sites();
        let mut ids = HashSet::new();
        let mut urls = HashSet::new();
        if sites.len() > MAX_LATENCY_TEST_SITES
            || sites.iter().any(|site| {
                site.id.is_empty()
                    || site.id.len() > 128
                    || !ids.insert(&site.id)
                    || !urls.insert(site.url.to_ascii_lowercase())
                    || site.built_in != defaults.iter().any(|default| default.id == site.id)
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
        return Ok((latest_generation, sites));
    }
    Ok((latest_generation, built_in_latency_sites()))
}

fn persist_latency(directory: &Path, state: &RepositoryState) -> AppResult<()> {
    fs::create_dir_all(directory).map_err(|error| storage_error(error, "无法创建网络配置目录"))?;
    let payload = serde_json::to_vec_pretty(&StoredLatencySites {
        schema_version: LATENCY_SCHEMA_VERSION,
        generation: state.latency_generation,
        sites: state.latency_sites.clone(),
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
    fn domestic_defaults_have_official_endpoints_and_bundled_icons() {
        let sites = built_in_sites();
        assert_eq!(sites.len(), 8);
        assert_eq!(
            sites
                .iter()
                .map(|site| site.name.as_str())
                .collect::<Vec<_>>(),
            vec![
                "DeepSeek",
                "抖音",
                "哔哩哔哩",
                "京东",
                "腾讯QQ",
                "微信",
                "飞书",
                "小红书"
            ]
        );
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../public");
        for site in sites {
            assert!(site.built_in);
            assert!(site.url.starts_with("https://"));
            assert!(site.url.ends_with("/favicon.ico") || site.id == "builtin-wechat");
            let icon = site.icon_url.expect("official favicon");
            let bytes = fs::read(root.join(icon.trim_start_matches('/'))).expect("bundled icon");
            assert!(bytes.starts_with(b"\x00\x00\x01\x00") || bytes.starts_with(b"\x89PNG"));
        }
    }

    #[test]
    fn legacy_fourteen_custom_sites_survive_the_new_default_nodes() {
        let directory = tempfile::tempdir().expect("tempdir");
        let network = directory.path().join("network");
        fs::create_dir_all(&network).expect("network directory");
        let custom = (0..14)
            .map(|index| SpeedTestSite {
                id: format!("legacy-{index}"),
                name: format!("旧站点{index}"),
                url: format!("https://example.com/probe/{index}"),
                icon_url: None,
                svg_path: "M0 0Z".to_string(),
                built_in: false,
            })
            .collect();
        fs::write(
            network.join(file_name(1)),
            serde_json::to_vec(&StoredSites {
                schema_version: 1,
                generation: 1,
                sites: custom,
            })
            .expect("old config"),
        )
        .expect("write");
        let repository = NetworkSiteRepository::open(directory.path());
        assert_eq!(repository.list().len(), MAX_SPEED_TEST_SITES);
        assert_eq!(
            repository
                .list()
                .iter()
                .filter(|site| !site.built_in)
                .count(),
            14
        );
        assert_eq!(
            repository
                .save(request("溢出", "https://example.com/overflow"))
                .expect_err("full")
                .code,
            "network.site_limit_reached"
        );
    }

    #[test]
    fn built_in_edits_and_removal_survive_reopen() {
        let directory = tempfile::tempdir().expect("tempdir");
        let repository = NetworkSiteRepository::open(directory.path());
        let original = repository.list()[0].clone();
        let mut edit = request("自定义 DeepSeek", &original.url);
        edit.id = Some(original.id.clone());
        edit.icon_url = original.icon_url.clone();
        repository
            .save(edit)
            .expect("edit built in with bundled icon");
        let reopened = NetworkSiteRepository::open(directory.path());
        let sites = reopened.list();
        assert_eq!(sites[0].id, original.id);
        assert_eq!(sites[0].name, "自定义 DeepSeek");
        assert_eq!(sites[0].icon_url, original.icon_url);
        reopened.delete(&original.id).expect("remove built in");
        assert!(
            NetworkSiteRepository::open(directory.path())
                .list()
                .iter()
                .all(|site| site.id != original.id)
        );
        assert_eq!(
            reopened
                .delete(&original.id)
                .expect_err("already deleted")
                .code,
            "network.site_not_found"
        );
    }

    #[test]
    fn empty_speed_site_snapshot_stays_empty() {
        let directory = tempfile::tempdir().expect("tempdir");
        let repository = NetworkSiteRepository::open(directory.path());
        for site in repository.list() {
            repository.delete(&site.id).expect("remove");
        }
        let reopened = NetworkSiteRepository::open(directory.path());
        assert!(reopened.list().is_empty());
        assert_eq!(
            reopened
                .save(request("新站点", "https://example.com/new"))
                .expect("add after empty")
                .len(),
            1
        );
    }

    #[test]
    fn invalid_snapshot_recovers_previous_generation() {
        let directory = tempfile::tempdir().expect("tempdir");
        let repository = NetworkSiteRepository::open(directory.path());
        repository.delete("builtin-deepseek").expect("remove");
        let network = directory.path().join("network");
        let mut invalid = repository.list();
        invalid.push(invalid[0].clone());
        fs::write(
            network.join(file_name(2)),
            serde_json::to_vec(&StoredSites {
                schema_version: SPEED_SCHEMA_VERSION,
                generation: 2,
                sites: invalid,
            })
            .expect("serialize"),
        )
        .expect("write invalid duplicate");
        fs::write(
            network.join(file_name(3)),
            br#"{"schema_version":2,"generation":3,"sites":[],"unknown":true}"#,
        )
        .expect("write unknown field");
        let reopened = NetworkSiteRepository::open(directory.path());
        assert_eq!(reopened.list().len(), BUILT_IN_SPEED_TEST_SITES - 1);
        assert!(
            reopened
                .list()
                .iter()
                .all(|site| site.id != "builtin-deepseek")
        );
        reopened
            .delete("builtin-jd")
            .expect("write new generation after invalid files");
        assert_eq!(
            NetworkSiteRepository::open(directory.path()).list().len(),
            BUILT_IN_SPEED_TEST_SITES - 2
        );
    }

    #[test]
    fn invalid_builtin_metadata_and_unsafe_icons_are_rejected() {
        let defaults = built_in_sites();
        let mut sites = defaults.clone();
        sites[0].built_in = false;
        assert!(!valid_stored_speed_sites(&sites));
        let mut sites = defaults.clone();
        sites[0].id = "spoofed".to_string();
        assert!(!valid_stored_speed_sites(&sites));
        let mut sites = defaults;
        sites[0].icon_url = Some("/network-sites/../../secret.svg".to_string());
        assert!(!valid_stored_speed_sites(&sites));
    }

    #[test]
    fn failed_builtin_mutations_roll_back_in_memory() {
        let parent_file = tempfile::NamedTempFile::new().expect("file");
        let repository = NetworkSiteRepository::open(parent_file.path());
        let original = repository.list()[0].clone();
        let mut edit = request("改名", &original.url);
        edit.id = Some(original.id.clone());
        assert!(repository.save(edit).is_err());
        assert_eq!(repository.list()[0].name, original.name);
        assert!(repository.delete(&original.id).is_err());
        assert_eq!(repository.list().len(), BUILT_IN_SPEED_TEST_SITES);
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
    fn duplicate_urls_are_rejected() {
        let directory = tempfile::tempdir().expect("tempdir");
        let repository = NetworkSiteRepository::open(directory.path());
        repository
            .save(request("一", "https://example.com/download"))
            .expect("first");
        let error = repository
            .save(request("二", "https://example.com/download"))
            .expect_err("duplicate");
        assert_eq!(error.code, "network.duplicate_site_url");
        assert!(repository.delete("missing-site").is_err());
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
    fn default_latency_sites_can_be_edited_removed_and_kept_empty() {
        let directory = tempfile::tempdir().expect("tempdir");
        let repository = NetworkSiteRepository::open(directory.path());
        let original = repository.list_latency()[0].clone();
        let mut edit = latency_request("编辑 GitHub", &original.url);
        edit.id = Some(original.id.clone());
        edit.icon_url = original.icon_url;
        repository.save_latency(edit).expect("edit default");
        let reopened = NetworkSiteRepository::open(directory.path());
        assert_eq!(reopened.list_latency()[0].name, "编辑 GitHub");
        for site in reopened.list_latency() {
            reopened
                .delete_latency(DeleteNetworkLatencySiteRequest { id: site.id })
                .expect("remove");
        }
        assert!(
            NetworkSiteRepository::open(directory.path())
                .list_latency()
                .is_empty()
        );
        assert_eq!(
            reopened
                .delete_latency(DeleteNetworkLatencySiteRequest { id: original.id })
                .expect_err("missing")
                .code,
            "network.latency_site_not_found"
        );
    }

    #[test]
    fn legacy_latency_config_upgrades_without_losing_custom_sites() {
        let directory = tempfile::tempdir().expect("tempdir");
        let network = directory.path().join("network");
        fs::create_dir_all(&network).expect("directory");
        let site = NetworkLatencySite {
            id: "legacy".to_string(),
            name: "旧站点".to_string(),
            url: "https://example.com/probe".to_string(),
            icon_url: None,
            icon_name: "Globe".to_string(),
            built_in: false,
        };
        fs::write(
            network.join(latency_file_name(1)),
            serde_json::to_vec(&StoredLatencySites {
                schema_version: 1,
                generation: 1,
                sites: vec![site],
            })
            .expect("serialize"),
        )
        .expect("legacy config");
        let repository = NetworkSiteRepository::open(directory.path());
        assert_eq!(repository.list_latency().len(), 4);
        repository
            .delete_latency(DeleteNetworkLatencySiteRequest {
                id: "builtin-latency-google".to_string(),
            })
            .expect("upgrade and remove");
        let reopened = NetworkSiteRepository::open(directory.path());
        assert_eq!(reopened.list_latency().len(), 3);
        assert!(
            reopened
                .list_latency()
                .iter()
                .any(|site| site.id == "legacy")
        );
    }

    #[test]
    fn failed_latency_mutations_keep_the_original_list() {
        let file = tempfile::NamedTempFile::new().expect("file");
        let repository = NetworkSiteRepository::open(file.path());
        let original = repository.list_latency()[0].clone();
        let mut edit = latency_request("更名", &original.url);
        edit.id = Some(original.id.clone());
        assert!(repository.save_latency(edit).is_err());
        assert!(
            repository
                .delete_latency(DeleteNetworkLatencySiteRequest { id: original.id })
                .is_err()
        );
        assert_eq!(repository.list_latency()[0].name, original.name);
        assert_eq!(repository.list_latency().len(), 3);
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
