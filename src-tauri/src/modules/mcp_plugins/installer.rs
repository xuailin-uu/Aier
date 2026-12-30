use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use reqwest::{Url, redirect::Policy};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;

use super::{
    domain::{
        DOCKER_CONTAINER_PREFIX, DOCKER_OWNER_LABEL, MAX_STORED_ARGUMENTS, MAX_STORED_ENVIRONMENT,
        McpConfigField, McpConfigFieldKind, McpPluginPathKind, StoredArgument, StoredCleanupSpec,
        StoredInstallSpec, StoredLaunchSpec,
    },
    resolver::{
        PublicOnlyDnsResolver, ResolvedInstallOption, ResolvedLaunch, validate_download_url,
    },
};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::process_job::ProcessJob,
};

const NODE_VERSION: &str = "24.20.0";
const NODE_WIN_X64_SHA256: &str =
    "6cac9ffbca8f6a47091e4b5c772e0606049c3871cb67d900c0cedde630e545ba";
const NODE_WIN_ARM64_SHA256: &str =
    "31c6799744de8a54601643098040c68c3697e56c94e407d61d0e5fa5f34191d7";
const MAX_DOWNLOAD_BYTES: usize = 256 * 1024 * 1024;
const MAX_ARCHIVE_FILES: usize = 20_000;
const MAX_EXTRACTED_BYTES: u64 = 1024 * 1024 * 1024;
const INSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const COMMAND_OUTPUT_BYTES: usize = 64 * 1024;
const PROCESS_MEMORY_BYTES: usize = 512 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct McpArtifactInstaller {
    root: Arc<PathBuf>,
    client: reqwest::Client,
    runtime_lock: Arc<tokio::sync::Mutex<()>>,
}

pub(crate) struct InstalledLaunch {
    pub spec: StoredInstallSpec,
    pub artifact_path: Option<String>,
}

pub(crate) struct RetiredArtifact {
    original: PathBuf,
    retired: PathBuf,
}

struct LocalInstallContext<'a> {
    plugin_id: &'a str,
    fields: &'a [McpConfigField],
    cancellation: &'a CancellationToken,
}

impl McpArtifactInstaller {
    pub fn new(app_data: &Path) -> AppResult<Self> {
        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            .timeout(INSTALL_TIMEOUT)
            .dns_resolver(Arc::new(PublicOnlyDnsResolver))
            .user_agent(concat!(
                "Developer-Toolbox-MCP-Installer/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .map_err(|_| installer_error("client_failed", "无法初始化 MCP 下载客户端"))?;
        Ok(Self {
            root: Arc::new(app_data.join("mcp")),
            client,
            runtime_lock: Arc::new(tokio::sync::Mutex::new(())),
        })
    }

    pub async fn install(
        &self,
        plugin_id: &str,
        option: &ResolvedInstallOption,
        cancellation: &CancellationToken,
    ) -> AppResult<InstalledLaunch> {
        match &option.launch {
            ResolvedLaunch::Remote { url, headers } => Ok(InstalledLaunch {
                spec: StoredInstallSpec {
                    agent_timeouts: Default::default(),
                    schema_version: 1,
                    fields: option.public.fields.clone(),
                    transport: option.public.transport,
                    launch: StoredLaunchSpec::Remote {
                        url: url.clone(),
                        headers: headers.clone(),
                    },
                    oauth_supported: option.public.oauth_supported,
                },
                artifact_path: None,
            }),
            ResolvedLaunch::Npm {
                package,
                version,
                entry,
                args,
                environment,
            } => {
                self.install_npm(
                    LocalInstallContext {
                        plugin_id,
                        fields: &option.public.fields,
                        cancellation,
                    },
                    package,
                    version,
                    entry.as_deref(),
                    args,
                    environment,
                )
                .await
            }
            ResolvedLaunch::Mcpb {
                url,
                sha256,
                args,
                environment,
            } => {
                self.install_mcpb(
                    LocalInstallContext {
                        plugin_id,
                        fields: &option.public.fields,
                        cancellation,
                    },
                    url,
                    sha256,
                    &option.public.version,
                    args,
                    environment,
                )
                .await
            }
            ResolvedLaunch::Docker {
                image,
                runtime_args,
                package_args,
                environment,
            } => {
                self.prepare_docker(
                    LocalInstallContext {
                        plugin_id,
                        fields: &option.public.fields,
                        cancellation,
                    },
                    image,
                    runtime_args,
                    package_args,
                    environment,
                )
                .await
            }
        }
    }

    pub async fn docker_available(&self, cancellation: &CancellationToken) -> bool {
        cfg!(windows) && locate_docker(cancellation).await.is_ok()
    }

    // This npm package fetches and verifies its native Windows binary on first use.
    // Its bootstrap writes progress to stdout, which cannot share an MCP transport.
    pub async fn prepare_codebase_binary(
        &self,
        plugin_id: &str,
        artifact_path: &str,
        spec: &StoredInstallSpec,
        cancellation: &CancellationToken,
    ) -> AppResult<()> {
        let StoredLaunchSpec::Stdio { command, args, .. } = &spec.launch else {
            return Ok(());
        };
        let artifact = Path::new(artifact_path);
        let package = artifact.join("node_modules").join("codebase-memory-mcp");
        let entry = package.join("bin.js");
        if !args
            .first()
            .is_some_and(|arg| Path::new(&arg.value) == entry)
        {
            return Ok(());
        }
        self.validated_artifact_path(plugin_id, artifact_path)?;
        if !validate_artifact_directory(self.root.as_ref(), artifact).await? {
            return Err(installer_error(
                "package_invalid",
                "codebase 插件目录不存在",
            ));
        }
        for relative in [
            "node_modules",
            "node_modules/codebase-memory-mcp",
            "node_modules/codebase-memory-mcp/bin",
        ] {
            match tokio::fs::symlink_metadata(artifact.join(relative)).await {
                Ok(metadata) if metadata.is_dir() && !metadata_is_reparse_point(&metadata) => {}
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound
                        && relative.ends_with("/bin") => {}
                _ => {
                    return Err(installer_error(
                        "package_invalid",
                        "codebase 原生安装目录无效",
                    ));
                }
            }
        }
        let binary = package.join("bin/codebase-memory-mcp.exe");
        match tokio::fs::symlink_metadata(&binary).await {
            Ok(metadata) if metadata.is_file() && !metadata_is_reparse_point(&metadata) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(installer_error("package_invalid", "codebase 原生入口无效")),
        }
        let entry = resolve_npm_entry(&package, Some("bin.js")).await?;
        run_lifecycle_command(
            Path::new(command),
            &[entry.to_string_lossy().into_owned(), "--version".into()],
            Some(artifact),
            cancellation,
            INSTALL_TIMEOUT,
            "native_bootstrap_failed",
            "无法下载或校验 codebase 的 Windows 可执行文件",
        )
        .await?;
        Ok(())
    }

    pub async fn remove_artifact(&self, plugin_id: &str, artifact_path: &str) -> AppResult<()> {
        let artifact = self.validated_artifact_path(plugin_id, artifact_path)?;
        if !validate_artifact_directory(self.root.as_ref(), &artifact).await? {
            return Ok(());
        }
        match tokio::fs::remove_dir_all(&artifact).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => {
                tracing::warn!(%error, path = %artifact.display(), "failed to remove MCP artifact");
                Err(installer_error(
                    "uninstall_failed",
                    "无法删除 MCP 插件安装文件",
                ))
            }
        }
    }

    pub async fn retire_artifact(
        &self,
        plugin_id: &str,
        artifact_path: &str,
    ) -> AppResult<Option<RetiredArtifact>> {
        let original = self.validated_artifact_path(plugin_id, artifact_path)?;
        if !validate_artifact_directory(self.root.as_ref(), &original).await? {
            return Ok(None);
        }
        let retired = self
            .root
            .join("plugins")
            .join(format!(".retired-{plugin_id}-{}", uuid::Uuid::new_v4()));
        tokio::fs::rename(&original, &retired)
            .await
            .map_err(|_| installer_error("uninstall_failed", "无法隔离 MCP 插件安装文件"))?;
        Ok(Some(RetiredArtifact { original, retired }))
    }

    pub async fn restore_retired_artifact(&self, artifact: &RetiredArtifact) -> AppResult<()> {
        if tokio::fs::try_exists(&artifact.original)
            .await
            .unwrap_or(false)
        {
            return Err(installer_error(
                "uninstall_rollback_failed",
                "无法恢复 MCP 插件安装文件",
            ));
        }
        tokio::fs::rename(&artifact.retired, &artifact.original)
            .await
            .map_err(|_| installer_error("uninstall_rollback_failed", "无法恢复 MCP 插件安装文件"))
    }

    pub async fn remove_retired_artifact(&self, artifact: RetiredArtifact) -> AppResult<()> {
        match tokio::fs::remove_dir_all(&artifact.retired).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => {
                tracing::warn!(%error, path = %artifact.retired.display(), "failed to remove retired MCP artifact");
                Err(installer_error(
                    "uninstall_failed",
                    "无法删除 MCP 插件安装文件",
                ))
            }
        }
    }

    async fn install_npm(
        &self,
        context: LocalInstallContext<'_>,
        package: &str,
        version: &str,
        entry: Option<&str>,
        args: &[StoredArgument],
        environment: &BTreeMap<String, String>,
    ) -> AppResult<InstalledLaunch> {
        let LocalInstallContext {
            plugin_id,
            fields,
            cancellation,
        } = context;
        require_windows()?;
        let runtime = self.ensure_node_runtime(cancellation).await?;
        let (staging, final_directory) = self.staging_paths(plugin_id)?;
        recreate_directory(&staging).await?;
        let cache = staging.join(".npm-cache");
        let install_args = npm_install_arguments(&runtime, &staging, &cache, package, version);
        #[cfg(all(test, windows))]
        let install_args = tests::offline_install_args(install_args);
        let install_result = run_lifecycle_command(
            &runtime.node,
            &install_args,
            Some(&staging),
            cancellation,
            INSTALL_TIMEOUT,
            "npm_install_failed",
            "无法安装 npm MCP 插件",
        )
        .await;
        if let Err(error) = install_result {
            cleanup_staging(&staging).await;
            return Err(error);
        }
        // npm's download cache belongs to this install only; retire it with the
        // staging directory instead of growing an application-wide cache.
        cleanup_staging(&cache).await;
        let package_directory = staging.join("node_modules").join(npm_package_path(package));
        let entry = match resolve_npm_entry(&package_directory, entry).await {
            Ok(entry) => entry,
            Err(error) => {
                cleanup_staging(&staging).await;
                return Err(error);
            }
        };
        let relative_entry = match entry.strip_prefix(&staging) {
            Ok(entry) => entry.to_path_buf(),
            Err(_) => {
                cleanup_staging(&staging).await;
                return Err(installer_error("package_invalid", "npm MCP 包入口无效"));
            }
        };
        if let Err(error) = replace_directory(&staging, &final_directory).await {
            cleanup_staging(&staging).await;
            return Err(error);
        }
        let final_entry = final_directory.join(relative_entry);
        let mut launch_args = vec![StoredArgument::literal(
            final_entry.to_string_lossy().into_owned(),
        )];
        launch_args.extend(args.iter().cloned());
        Ok(InstalledLaunch {
            spec: StoredInstallSpec {
                agent_timeouts: Default::default(),
                schema_version: 1,
                fields: fields.to_vec(),
                transport: super::domain::McpTransportKind::Stdio,
                launch: StoredLaunchSpec::Stdio {
                    command: runtime.node.to_string_lossy().into_owned(),
                    args: launch_args,
                    environment: environment.clone(),
                    working_directory: Some(final_directory.to_string_lossy().into_owned()),
                    cleanup: None,
                },
                oauth_supported: false,
            },
            artifact_path: Some(final_directory.to_string_lossy().into_owned()),
        })
    }

    async fn install_mcpb(
        &self,
        context: LocalInstallContext<'_>,
        url: &str,
        expected_sha256: &str,
        expected_version: &str,
        args: &[StoredArgument],
        environment: &BTreeMap<String, String>,
    ) -> AppResult<InstalledLaunch> {
        let LocalInstallContext {
            plugin_id,
            fields,
            cancellation,
        } = context;
        require_windows()?;
        validate_download_url(url)?;
        let runtime = self.ensure_node_runtime(cancellation).await?;
        let (staging, final_directory) = self.staging_paths(plugin_id)?;
        recreate_directory(&staging).await?;
        let archive_path = staging.with_extension("mcpb.download");
        if let Err(error) = self
            .download_to_file(url, &archive_path, expected_sha256, cancellation)
            .await
        {
            cleanup_file(&archive_path).await;
            cleanup_staging(&staging).await;
            return Err(error);
        }
        let archive = archive_path.clone();
        let destination = staging.clone();
        let extraction =
            match tokio::task::spawn_blocking(move || extract_zip_safely(&archive, &destination))
                .await
            {
                Ok(result) => result,
                Err(_) => Err(installer_error("archive_invalid", "无法解包 MCPB 插件")),
            };
        cleanup_file(&archive_path).await;
        if let Err(error) = extraction {
            cleanup_staging(&staging).await;
            return Err(error);
        }
        let manifest_path = staging.join("manifest.json");
        let manifest_bytes = match tokio::fs::read(&manifest_path).await {
            Ok(bytes) => bytes,
            Err(_) => {
                cleanup_staging(&staging).await;
                return Err(installer_error(
                    "mcpb_manifest_invalid",
                    "MCPB 缺少有效 manifest.json",
                ));
            }
        };
        if manifest_bytes.len() > MAX_RESPONSE_MANIFEST_BYTES {
            cleanup_staging(&staging).await;
            return Err(installer_error(
                "mcpb_manifest_invalid",
                "MCPB 清单超过大小上限",
            ));
        }
        let manifest: Value = match serde_json::from_slice(&manifest_bytes) {
            Ok(manifest) => manifest,
            Err(_) => {
                cleanup_staging(&staging).await;
                return Err(installer_error(
                    "mcpb_manifest_invalid",
                    "MCPB 清单格式无效",
                ));
            }
        };
        let manifest_version = manifest
            .get("manifest_version")
            .or_else(|| manifest.get("dxt_version"))
            .and_then(Value::as_str);
        if !matches!(manifest_version, Some("0.1" | "0.2" | "0.3"))
            || manifest.get("version").and_then(Value::as_str) != Some(expected_version)
        {
            cleanup_staging(&staging).await;
            return Err(installer_error(
                "mcpb_manifest_invalid",
                "MCPB 清单版本或包版本不匹配",
            ));
        }
        let server_type = manifest
            .pointer("/server/type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if server_type != "node" {
            cleanup_staging(&staging).await;
            return Err(installer_error(
                "mcpb_runtime_unsupported",
                "首版仅支持 Node 类型的 Windows MCPB 插件",
            ));
        }
        let entry = match manifest
            .pointer("/server/entry_point")
            .and_then(Value::as_str)
        {
            Some(entry) => entry,
            None => {
                cleanup_staging(&staging).await;
                return Err(installer_error(
                    "mcpb_manifest_invalid",
                    "MCPB 缺少服务入口",
                ));
            }
        };
        let entry = match safe_relative_path(entry) {
            Ok(entry) => entry,
            Err(error) => {
                cleanup_staging(&staging).await;
                return Err(error);
            }
        };
        let staging_entry = staging.join(&entry);
        let entry_is_file = tokio::fs::symlink_metadata(&staging_entry)
            .await
            .is_ok_and(|metadata| metadata.is_file() && !metadata_is_reparse_point(&metadata));
        if !entry_is_file {
            cleanup_staging(&staging).await;
            return Err(installer_error(
                "mcpb_manifest_invalid",
                "MCPB 服务入口不存在",
            ));
        }
        let (mut launch_args, manifest_environment) =
            match resolve_mcpb_launch(&manifest, &entry, &final_directory, fields) {
                Ok(launch) => launch,
                Err(error) => {
                    cleanup_staging(&staging).await;
                    return Err(error);
                }
            };
        launch_args.extend(args.iter().cloned());
        if launch_args.len() > MAX_STORED_ARGUMENTS {
            cleanup_staging(&staging).await;
            return Err(installer_error(
                "mcpb_manifest_invalid",
                "MCPB 启动参数超过安全上限",
            ));
        }
        let mut launch_environment = environment.clone();
        for (name, template) in manifest_environment {
            if launch_environment
                .insert(name, template.clone())
                .is_some_and(|existing| existing != template)
            {
                cleanup_staging(&staging).await;
                return Err(installer_error(
                    "mcpb_manifest_invalid",
                    "MCPB 环境变量定义与注册清单冲突",
                ));
            }
        }
        if launch_environment.len() > MAX_STORED_ENVIRONMENT {
            cleanup_staging(&staging).await;
            return Err(installer_error(
                "mcpb_manifest_invalid",
                "MCPB 环境变量超过安全上限",
            ));
        }
        if let Err(error) = replace_directory(&staging, &final_directory).await {
            cleanup_staging(&staging).await;
            return Err(error);
        }
        Ok(InstalledLaunch {
            spec: StoredInstallSpec {
                agent_timeouts: Default::default(),
                schema_version: 1,
                fields: fields.to_vec(),
                transport: super::domain::McpTransportKind::Stdio,
                launch: StoredLaunchSpec::Stdio {
                    command: runtime.node.to_string_lossy().into_owned(),
                    args: launch_args,
                    environment: launch_environment,
                    working_directory: Some(final_directory.to_string_lossy().into_owned()),
                    cleanup: None,
                },
                oauth_supported: false,
            },
            artifact_path: Some(final_directory.to_string_lossy().into_owned()),
        })
    }

    async fn prepare_docker(
        &self,
        context: LocalInstallContext<'_>,
        image: &str,
        runtime_args: &[StoredArgument],
        package_args: &[StoredArgument],
        environment: &BTreeMap<String, String>,
    ) -> AppResult<InstalledLaunch> {
        let LocalInstallContext {
            plugin_id,
            fields,
            cancellation,
        } = context;
        require_windows()?;
        if !image.contains("@sha256:") {
            return Err(installer_error(
                "docker_unpinned",
                "Docker MCP 镜像未固定 digest",
            ));
        }
        if !runtime_args.is_empty() {
            return Err(installer_error(
                "docker_arguments_unsupported",
                "Docker MCP 清单包含不支持的主机参数",
            ));
        }
        let docker = locate_docker(cancellation).await?;
        run_lifecycle_command(
            &docker,
            &["pull".into(), image.into()],
            None,
            cancellation,
            INSTALL_TIMEOUT,
            "docker_pull_failed",
            "无法拉取 Docker MCP 镜像",
        )
        .await?;
        let container_name = format!("{DOCKER_CONTAINER_PREFIX}{plugin_id}");
        let plugin_label = format!("com.developer-toolbox.mcp-plugin={plugin_id}");
        let mut args = vec![
            StoredArgument::literal("run"),
            StoredArgument::literal("--rm"),
            StoredArgument::literal("-i"),
            StoredArgument::literal("--name"),
            StoredArgument::literal(container_name.clone()),
            StoredArgument::literal("--stop-timeout"),
            StoredArgument::literal("2"),
            StoredArgument::literal("--label"),
            StoredArgument::literal(DOCKER_OWNER_LABEL),
            StoredArgument::literal("--label"),
            StoredArgument::literal(plugin_label),
        ];
        for name in environment.keys() {
            args.push(StoredArgument::literal("-e"));
            args.push(StoredArgument::literal(name));
        }
        args.push(StoredArgument::literal(image));
        args.extend(package_args.iter().cloned());
        Ok(InstalledLaunch {
            spec: StoredInstallSpec {
                agent_timeouts: Default::default(),
                schema_version: 1,
                fields: fields.to_vec(),
                transport: super::domain::McpTransportKind::Stdio,
                launch: StoredLaunchSpec::Stdio {
                    command: docker.to_string_lossy().into_owned(),
                    args,
                    environment: environment.clone(),
                    working_directory: None,
                    cleanup: Some(StoredCleanupSpec::DockerContainer {
                        command: docker.to_string_lossy().into_owned(),
                        name: container_name,
                    }),
                },
                oauth_supported: false,
            },
            artifact_path: None,
        })
    }

    async fn ensure_node_runtime(
        &self,
        cancellation: &CancellationToken,
    ) -> AppResult<NodeRuntime> {
        require_windows()?;
        let _runtime_guard = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(installer_error("cancelled", "MCP 安装已取消")),
            guard = self.runtime_lock.lock() => guard,
        };
        if let Some(runtime) = detect_system_node_runtime(cancellation).await? {
            return Ok(runtime);
        }
        let architecture = if cfg!(target_arch = "x86_64") {
            "x64"
        } else if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            return Err(installer_error(
                "architecture_unsupported",
                "当前 Windows 架构不支持本地 npm MCP 插件",
            ));
        };
        let runtime_root = self.root.join("runtime");
        let node_root = runtime_root.join(format!("node-{NODE_VERSION}-{architecture}"));
        let node = node_root.join("node.exe");
        let npm = node_root
            .join("node_modules")
            .join("npm")
            .join("bin")
            .join("npm-cli.js");
        if tokio::fs::try_exists(&node).await.unwrap_or(false)
            && tokio::fs::try_exists(&npm).await.unwrap_or(false)
        {
            return Ok(NodeRuntime { node, npm });
        }
        tokio::fs::create_dir_all(&runtime_root)
            .await
            .map_err(|_| installer_error("runtime_install_failed", "无法创建 MCP 运行时目录"))?;
        if tokio::fs::try_exists(&node_root).await.unwrap_or(false) {
            cleanup_staging(&node_root).await;
        }
        {
            let staging = runtime_root.join(format!(".node-{}", uuid::Uuid::new_v4()));
            recreate_directory(&staging).await?;
            let archive = staging.with_extension("zip.download");
            let url = format!(
                "https://nodejs.org/dist/v{NODE_VERSION}/node-v{NODE_VERSION}-win-{architecture}.zip"
            );
            let expected = if architecture == "x64" {
                NODE_WIN_X64_SHA256
            } else {
                NODE_WIN_ARM64_SHA256
            };
            if let Err(error) = self
                .download_to_file(&url, &archive, expected, cancellation)
                .await
            {
                cleanup_file(&archive).await;
                cleanup_staging(&staging).await;
                return Err(error);
            }
            let archive_for_worker = archive.clone();
            let staging_for_worker = staging.clone();
            let extraction = tokio::task::spawn_blocking(move || {
                extract_zip_safely_strip_single_root(&archive_for_worker, &staging_for_worker)
            })
            .await;
            cleanup_file(&archive).await;
            match extraction {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    cleanup_staging(&staging).await;
                    return Err(error);
                }
                Err(_) => {
                    cleanup_staging(&staging).await;
                    return Err(installer_error(
                        "runtime_install_failed",
                        "无法解包 Node 运行时",
                    ));
                }
            }
            if !tokio::fs::try_exists(staging.join("node.exe"))
                .await
                .unwrap_or(false)
                || !tokio::fs::try_exists(
                    staging
                        .join("node_modules")
                        .join("npm")
                        .join("bin")
                        .join("npm-cli.js"),
                )
                .await
                .unwrap_or(false)
            {
                cleanup_staging(&staging).await;
                return Err(installer_error(
                    "runtime_install_failed",
                    "Node 运行时安装包内容不完整",
                ));
            }
            if let Err(error) = replace_directory(&staging, &node_root).await {
                cleanup_staging(&staging).await;
                if !tokio::fs::try_exists(&node).await.unwrap_or(false) {
                    return Err(error);
                }
            }
        }
        if !tokio::fs::try_exists(&node).await.unwrap_or(false)
            || !tokio::fs::try_exists(&npm).await.unwrap_or(false)
        {
            return Err(installer_error(
                "runtime_install_failed",
                "MCP Node/npm 运行时安装不完整",
            ));
        }
        Ok(NodeRuntime { node, npm })
    }

    async fn download_to_file(
        &self,
        url: &str,
        path: &Path,
        expected_sha256: &str,
        cancellation: &CancellationToken,
    ) -> AppResult<()> {
        validate_download_url(url)?;
        let parsed = Url::parse(url)
            .map_err(|_| installer_error("download_url_invalid", "MCP 下载地址无效"))?;
        if parsed.host_str().is_none() {
            return Err(installer_error("download_url_invalid", "MCP 下载地址无效"));
        }
        let mut response = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(installer_error("cancelled", "MCP 安装已取消")),
            result = self.client.get(parsed).send() => result.map_err(|_| installer_error("download_failed", "无法下载 MCP 安装文件"))?,
        };
        if response.status().is_redirection() || !response.status().is_success() {
            return Err(installer_error("download_failed", "无法下载 MCP 安装文件"));
        }
        if response
            .content_length()
            .is_some_and(|size| size > MAX_DOWNLOAD_BYTES as u64)
        {
            return Err(installer_error(
                "download_too_large",
                "MCP 安装文件超过大小上限",
            ));
        }
        let mut file = tokio::fs::File::create(path)
            .await
            .map_err(|_| installer_error("download_failed", "无法保存 MCP 安装文件"))?;
        let mut digest = Sha256::new();
        let mut total = 0_usize;
        loop {
            let chunk = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(installer_error("cancelled", "MCP 安装已取消")),
                result = response.chunk() => result.map_err(|_| installer_error("download_failed", "无法下载 MCP 安装文件"))?,
            };
            let Some(chunk) = chunk else { break };
            total = total.saturating_add(chunk.len());
            if total > MAX_DOWNLOAD_BYTES {
                return Err(installer_error(
                    "download_too_large",
                    "MCP 安装文件超过大小上限",
                ));
            }
            digest.update(&chunk);
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
                .await
                .map_err(|_| installer_error("download_failed", "无法保存 MCP 安装文件"))?;
        }
        tokio::io::AsyncWriteExt::flush(&mut file)
            .await
            .map_err(|_| installer_error("download_failed", "无法保存 MCP 安装文件"))?;
        let actual = format!("{:x}", digest.finalize());
        if !actual.eq_ignore_ascii_case(expected_sha256) {
            let _ = tokio::fs::remove_file(path).await;
            return Err(installer_error("hash_mismatch", "MCP 安装文件校验失败"));
        }
        Ok(())
    }

    fn staging_paths(&self, plugin_id: &str) -> AppResult<(PathBuf, PathBuf)> {
        if plugin_id.is_empty()
            || !plugin_id
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
        {
            return Err(installer_error("invalid_request", "MCP 插件标识无效"));
        }
        let plugins = self.root.join("plugins");
        Ok((
            plugins.join(format!(".{plugin_id}-{}", uuid::Uuid::new_v4())),
            plugins.join(plugin_id),
        ))
    }

    fn validated_artifact_path(&self, plugin_id: &str, artifact_path: &str) -> AppResult<PathBuf> {
        let expected = self.root.join("plugins").join(plugin_id);
        let artifact = PathBuf::from(artifact_path);
        if artifact != expected || !artifact.starts_with(self.root.as_ref()) {
            return Err(installer_error(
                "artifact_path_invalid",
                "MCP 插件安装目录无效",
            ));
        }
        Ok(artifact)
    }
}

fn resolve_mcpb_launch(
    manifest: &Value,
    entry: &Path,
    final_directory: &Path,
    fields: &[McpConfigField],
) -> AppResult<(Vec<StoredArgument>, BTreeMap<String, String>)> {
    if manifest
        .pointer("/compatibility/platforms")
        .and_then(Value::as_array)
        .is_some_and(|platforms| {
            !platforms
                .iter()
                .any(|platform| platform.as_str() == Some("win32"))
        })
    {
        return Err(installer_error(
            "mcpb_platform_unsupported",
            "该 MCPB 未声明支持 Windows",
        ));
    }
    let config = manifest.pointer("/server/mcp_config");
    let Some(config) = config else {
        return Ok((
            vec![StoredArgument::literal(
                final_directory.join(entry).to_string_lossy().into_owned(),
            )],
            BTreeMap::new(),
        ));
    };
    let config = config
        .as_object()
        .ok_or_else(|| installer_error("mcpb_manifest_invalid", "MCPB 启动配置格式无效"))?;
    let windows_override = config
        .get("platform_overrides")
        .and_then(Value::as_object)
        .and_then(|overrides| overrides.get("win32"))
        .map(|value| {
            value.as_object().ok_or_else(|| {
                installer_error("mcpb_manifest_invalid", "MCPB Windows 启动配置无效")
            })
        })
        .transpose()?;
    let command = windows_override
        .and_then(|override_config| override_config.get("command"))
        .or_else(|| config.get("command"))
        .and_then(Value::as_str)
        .unwrap_or("node");
    if !matches!(command.to_ascii_lowercase().as_str(), "node" | "node.exe") {
        return Err(installer_error(
            "mcpb_runtime_unsupported",
            "Node MCPB 只能使用应用管理的 Node 运行时",
        ));
    }

    let user_config = manifest.get("user_config").and_then(Value::as_object);
    let args_value = windows_override
        .and_then(|override_config| override_config.get("args"))
        .or_else(|| config.get("args"));
    let mut arguments = Vec::<StoredArgument>::new();
    if let Some(args_value) = args_value {
        let args = args_value
            .as_array()
            .ok_or_else(|| installer_error("mcpb_manifest_invalid", "MCPB 启动参数格式无效"))?;
        if args.len() > MAX_STORED_ARGUMENTS {
            return Err(installer_error(
                "mcpb_manifest_invalid",
                "MCPB 启动参数超过安全上限",
            ));
        }
        for value in args {
            let value = value
                .as_str()
                .ok_or_else(|| installer_error("mcpb_manifest_invalid", "MCPB 启动参数格式无效"))?;
            let argument = render_mcpb_template(value, final_directory, fields, user_config)?;
            if !argument.include_if.is_empty()
                && let Some(previous) = arguments.last_mut()
                && previous.include_if.is_empty()
                && previous.value.starts_with('-')
            {
                previous.include_if.clone_from(&argument.include_if);
            }
            arguments.push(argument);
        }
    }
    let final_entry = final_directory.join(entry).to_string_lossy().into_owned();
    if arguments.is_empty() {
        arguments.push(StoredArgument::literal(final_entry));
    } else {
        if !arguments[0].include_if.is_empty()
            || !mcpb_entry_matches(&arguments[0].value, entry, &final_entry)
        {
            return Err(installer_error(
                "mcpb_manifest_invalid",
                "MCPB Node 启动入口与包内文件不一致",
            ));
        }
        arguments[0] = StoredArgument::literal(final_entry);
    }

    let mut environment = BTreeMap::new();
    merge_mcpb_environment(
        &mut environment,
        config.get("env"),
        final_directory,
        fields,
        user_config,
    )?;
    if let Some(override_config) = windows_override {
        merge_mcpb_environment(
            &mut environment,
            override_config.get("env"),
            final_directory,
            fields,
            user_config,
        )?;
    }
    Ok((arguments, environment))
}

fn merge_mcpb_environment(
    environment: &mut BTreeMap<String, String>,
    value: Option<&Value>,
    final_directory: &Path,
    fields: &[McpConfigField],
    user_config: Option<&serde_json::Map<String, Value>>,
) -> AppResult<()> {
    let Some(value) = value else { return Ok(()) };
    let entries = value
        .as_object()
        .ok_or_else(|| installer_error("mcpb_manifest_invalid", "MCPB 环境变量格式无效"))?;
    if entries.len() > MAX_STORED_ENVIRONMENT {
        return Err(installer_error(
            "mcpb_manifest_invalid",
            "MCPB 环境变量超过安全上限",
        ));
    }
    for (name, value) in entries {
        if name.is_empty()
            || name.len() > 128
            || !name
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
        {
            return Err(installer_error(
                "mcpb_manifest_invalid",
                "MCPB 环境变量名称无效",
            ));
        }
        let value = value
            .as_str()
            .ok_or_else(|| installer_error("mcpb_manifest_invalid", "MCPB 环境变量值无效"))?;
        let rendered = render_mcpb_template(value, final_directory, fields, user_config)?;
        environment.insert(name.clone(), rendered.value);
    }
    Ok(())
}

fn render_mcpb_template(
    value: &str,
    final_directory: &Path,
    fields: &[McpConfigField],
    user_config: Option<&serde_json::Map<String, Value>>,
) -> AppResult<StoredArgument> {
    if value.len() > 4096 || value.contains('\0') {
        return Err(installer_error(
            "mcpb_manifest_invalid",
            "MCPB 配置模板无效",
        ));
    }
    let directory = final_directory.to_string_lossy();
    let expanded = value
        .replace("${__dirname}", &directory)
        .replace("${pathSeparator}", "\\")
        .replace("${/}", "\\");
    let mut output = String::with_capacity(expanded.len());
    let mut include_if = Vec::new();
    let mut rest = expanded.as_str();
    while let Some(start) = rest.find("${") {
        output.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find('}')
            .ok_or_else(|| installer_error("mcpb_manifest_invalid", "MCPB 配置模板无效"))?;
        let token = &after[..end];
        let id = token
            .strip_prefix("user_config.")
            .ok_or_else(|| installer_error("mcpb_manifest_invalid", "MCPB 包含不支持的配置变量"))?;
        validate_mcpb_user_field(id, fields, user_config)?;
        output.push('{');
        output.push_str(id);
        output.push('}');
        if !include_if.iter().any(|existing| existing == id) {
            include_if.push(id.to_owned());
        }
        rest = &after[end + 1..];
    }
    output.push_str(rest);
    if output.len() > 4096 || output.contains("${") {
        return Err(installer_error(
            "mcpb_manifest_invalid",
            "MCPB 配置模板超过安全上限",
        ));
    }
    Ok(StoredArgument {
        value: output,
        include_if,
    })
}

fn validate_mcpb_user_field(
    id: &str,
    fields: &[McpConfigField],
    user_config: Option<&serde_json::Map<String, Value>>,
) -> AppResult<()> {
    let definition = user_config
        .and_then(|config| config.get(id))
        .and_then(Value::as_object)
        .ok_or_else(|| installer_error("mcpb_config_unsupported", "MCPB 配置未在包清单中声明"))?;
    let field = fields.iter().find(|field| field.id == id).ok_or_else(|| {
        installer_error(
            "mcpb_config_unsupported",
            "MCPB 必填配置未由市场安装清单提供",
        )
    })?;
    if definition
        .get("multiple")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || definition
            .get("sensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            && !field.secret
        || definition
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            && !field.required
    {
        return Err(installer_error(
            "mcpb_config_unsupported",
            "MCPB 配置要求与市场安装清单不一致",
        ));
    }
    let compatible = match definition.get("type").and_then(Value::as_str) {
        Some("string") => matches!(
            field.kind,
            McpConfigFieldKind::Text | McpConfigFieldKind::Secret | McpConfigFieldKind::Choice
        ),
        Some("number") => field.kind == McpConfigFieldKind::Number,
        Some("boolean") => field.kind == McpConfigFieldKind::Boolean,
        Some("directory") => {
            field.kind == McpConfigFieldKind::Path
                && field.path_kind == Some(McpPluginPathKind::Directory)
        }
        Some("file") => {
            field.kind == McpConfigFieldKind::Path
                && field.path_kind == Some(McpPluginPathKind::File)
        }
        _ => false,
    };
    if !compatible {
        return Err(installer_error(
            "mcpb_config_unsupported",
            "MCPB 配置类型与市场安装清单不一致",
        ));
    }
    Ok(())
}

fn mcpb_entry_matches(value: &str, entry: &Path, final_entry: &str) -> bool {
    if value.replace('\\', "/") == final_entry.replace('\\', "/") {
        return true;
    }
    safe_relative_path(value).is_ok_and(|candidate| candidate == entry)
}

async fn validate_artifact_directory(root: &Path, artifact: &Path) -> AppResult<bool> {
    let plugins = root.join("plugins");
    for path in [root, plugins.as_path(), artifact] {
        let metadata = match tokio::fs::symlink_metadata(path).await {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(false);
            }
            Err(_) => {
                return Err(installer_error(
                    "artifact_path_invalid",
                    "MCP 插件安装目录无效",
                ));
            }
        };
        if !metadata.is_dir() || metadata_is_reparse_point(&metadata) {
            return Err(installer_error(
                "artifact_path_invalid",
                "MCP 插件安装目录无效",
            ));
        }
    }
    Ok(true)
}

#[cfg(windows)]
fn metadata_is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn metadata_is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

const MAX_RESPONSE_MANIFEST_BYTES: usize = 1024 * 1024;

struct NodeRuntime {
    node: PathBuf,
    npm: PathBuf,
}

async fn resolve_npm_entry(
    package_directory: &Path,
    configured_entry: Option<&str>,
) -> AppResult<PathBuf> {
    let bytes = tokio::fs::read(package_directory.join("package.json"))
        .await
        .map_err(|_| installer_error("package_invalid", "npm MCP 包缺少 package.json"))?;
    if bytes.len() > MAX_RESPONSE_MANIFEST_BYTES {
        return Err(installer_error(
            "package_invalid",
            "npm MCP 包清单超过大小上限",
        ));
    }
    let manifest: Value = serde_json::from_slice(&bytes)
        .map_err(|_| installer_error("package_invalid", "npm MCP 包清单格式无效"))?;
    let entry = configured_entry
        .or_else(|| declared_npm_entry(&manifest))
        .ok_or_else(|| {
            installer_error(
                "package_invalid",
                "npm MCP 包没有可自动识别的启动入口，请在手动配置中填写包内启动入口",
            )
        })?;
    let entry = safe_relative_path(entry)?;
    let path = package_directory.join(entry);
    let metadata = tokio::fs::symlink_metadata(&path)
        .await
        .map_err(|_| installer_error("package_invalid", "npm MCP 包启动入口不存在"))?;
    if !metadata.is_file() || metadata_is_reparse_point(&metadata) {
        return Err(installer_error(
            "package_invalid",
            "npm MCP 包启动入口不是安全的普通文件",
        ));
    }
    let canonical_package = tokio::fs::canonicalize(package_directory)
        .await
        .map_err(|_| installer_error("package_invalid", "npm MCP 包目录无效"))?;
    let canonical_entry = tokio::fs::canonicalize(&path)
        .await
        .map_err(|_| installer_error("package_invalid", "npm MCP 包启动入口无效"))?;
    if !canonical_entry.starts_with(canonical_package) {
        return Err(installer_error(
            "package_invalid",
            "npm MCP 包启动入口超出包目录",
        ));
    }
    Ok(path)
}

fn declared_npm_entry(manifest: &Value) -> Option<&str> {
    let binary = match manifest.get("bin") {
        Some(Value::String(value)) => Some(value.as_str()),
        Some(Value::Object(values)) if values.len() == 1 => {
            values.values().next().and_then(Value::as_str)
        }
        Some(Value::Object(values)) => {
            manifest
                .get("name")
                .and_then(Value::as_str)
                .and_then(|package_name| {
                    let executable_name = package_name.rsplit('/').next().unwrap_or(package_name);
                    values
                        .get(package_name)
                        .or_else(|| values.get(executable_name))
                        .and_then(Value::as_str)
                })
        }
        _ => None,
    };
    binary.or_else(|| manifest.get("main").and_then(Value::as_str))
}

fn npm_package_path(package: &str) -> PathBuf {
    package.split('/').collect()
}

fn safe_relative_path(value: &str) -> AppResult<PathBuf> {
    let path = Path::new(value);
    if value.contains(['\\', ':'])
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_) | Component::CurDir))
        || path.components().any(|component| match component {
            Component::Normal(value) => !is_safe_windows_component(&value.to_string_lossy()),
            Component::CurDir => false,
            _ => true,
        })
    {
        return Err(installer_error(
            "archive_path_invalid",
            "MCP 安装包包含不安全路径",
        ));
    }
    Ok(path.to_path_buf())
}

fn is_safe_windows_component(value: &str) -> bool {
    if value.is_empty() || value.ends_with([' ', '.']) || value.chars().any(char::is_control) {
        return false;
    }
    let base = value
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && matches!(base.as_bytes()[3], b'1'..=b'9'))
}

fn extract_zip_safely(archive: &Path, destination: &Path) -> AppResult<()> {
    extract_zip(archive, destination, false)
}

fn extract_zip_safely_strip_single_root(archive: &Path, destination: &Path) -> AppResult<()> {
    extract_zip(archive, destination, true)
}

fn extract_zip(archive: &Path, destination: &Path, strip_root: bool) -> AppResult<()> {
    let file = std::fs::File::open(archive)
        .map_err(|_| installer_error("archive_invalid", "无法读取 MCP 安装包"))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|_| installer_error("archive_invalid", "MCP 安装包格式无效"))?;
    if archive.len() > MAX_ARCHIVE_FILES {
        return Err(installer_error(
            "archive_too_large",
            "MCP 安装包文件数量超过上限",
        ));
    }
    let mut extracted = 0_u64;
    let mut archive_root = None::<std::ffi::OsString>;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|_| installer_error("archive_invalid", "MCP 安装包格式无效"))?;
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(installer_error(
                "archive_path_invalid",
                "MCP 安装包包含符号链接",
            ));
        }
        let enclosed = entry
            .enclosed_name()
            .ok_or_else(|| installer_error("archive_path_invalid", "MCP 安装包包含不安全路径"))?;
        let relative = if strip_root {
            let mut components = enclosed.components();
            let root = match components.next() {
                Some(Component::Normal(root)) => root.to_os_string(),
                _ => {
                    return Err(installer_error(
                        "archive_path_invalid",
                        "MCP 安装包缺少唯一根目录",
                    ));
                }
            };
            if archive_root
                .as_ref()
                .is_some_and(|expected| expected != &root)
            {
                return Err(installer_error(
                    "archive_path_invalid",
                    "MCP 安装包包含多个根目录",
                ));
            }
            archive_root.get_or_insert(root);
            components.as_path().to_path_buf()
        } else {
            enclosed.to_path_buf()
        };
        if relative.as_os_str().is_empty() {
            continue;
        }
        let relative = safe_relative_path(&relative.to_string_lossy())?;
        let target = destination.join(&relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&target)
                .map_err(|_| installer_error("archive_invalid", "无法创建 MCP 安装目录"))?;
            continue;
        }
        extracted = extracted.saturating_add(entry.size());
        if extracted > MAX_EXTRACTED_BYTES {
            return Err(installer_error(
                "archive_too_large",
                "MCP 安装包解包大小超过上限",
            ));
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|_| installer_error("archive_invalid", "无法创建 MCP 安装目录"))?;
        }
        let mut output = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&target)
            .map_err(|_| installer_error("archive_invalid", "无法写入 MCP 安装文件"))?;
        let entry_size = entry.size();
        let copied = std::io::copy(&mut entry.take(entry_size), &mut output)
            .map_err(|_| installer_error("archive_invalid", "无法解包 MCP 安装文件"))?;
        if copied != entry_size {
            return Err(installer_error("archive_invalid", "MCP 安装包文件长度无效"));
        }
        output
            .flush()
            .map_err(|_| installer_error("archive_invalid", "无法写入 MCP 安装文件"))?;
    }
    Ok(())
}

fn npm_install_arguments(
    runtime: &NodeRuntime,
    staging: &Path,
    cache: &Path,
    package: &str,
    version: &str,
) -> Vec<String> {
    vec![
        runtime.npm.to_string_lossy().into_owned(),
        "install".into(),
        "--prefix".into(),
        staging.to_string_lossy().into_owned(),
        "--ignore-scripts".into(),
        "--save-exact".into(),
        "--engine-strict".into(),
        "--no-audit".into(),
        "--no-fund".into(),
        "--userconfig=NUL".into(),
        format!(
            "--globalconfig={}",
            staging.join(".empty-global.npmrc").display()
        ),
        "--cache".into(),
        cache.to_string_lossy().into_owned(),
        "--registry=https://registry.npmjs.org/".into(),
        format!("{package}@{version}"),
    ]
}

// Probe only a bounded number of PATH entries and one Node/npm pair. The actual
// install always uses absolute paths and a private prefix, never a global install.
async fn detect_system_node_runtime(
    cancellation: &CancellationToken,
) -> AppResult<Option<NodeRuntime>> {
    let Some(path) = std::env::var_os("PATH") else {
        return Ok(None);
    };
    for directory in std::env::split_paths(&path).take(64) {
        if cancellation.is_cancelled() {
            return Err(installer_error("cancelled", "MCP 安装已取消"));
        }
        if !directory.is_absolute() {
            continue;
        }
        let node = directory.join("node.exe");
        let npm = directory
            .join("node_modules")
            .join("npm")
            .join("bin")
            .join("npm-cli.js");
        if !tokio::fs::try_exists(&node).await.unwrap_or(false)
            || !tokio::fs::try_exists(&npm).await.unwrap_or(false)
        {
            continue;
        }
        let node_version = run_lifecycle_command(
            &node,
            &["--version".into()],
            Some(&directory),
            cancellation,
            Duration::from_secs(5),
            "runtime_unavailable",
            "本机 Node.js 不可用",
        )
        .await;
        let node_version = match node_version {
            Ok(output) if runtime_version_at_least(&output, 22) => output,
            Err(error)
                if matches!(
                    error.code.as_str(),
                    "mcp_plugin.cancelled" | "mcp_plugin.process_cleanup_failed"
                ) =>
            {
                return Err(error);
            }
            _ => return Ok(None),
        };
        let npm_version = run_lifecycle_command(
            &node,
            &[
                npm.to_string_lossy().into_owned(),
                "--version".into(),
                "--userconfig=NUL".into(),
            ],
            Some(&directory),
            cancellation,
            Duration::from_secs(5),
            "runtime_unavailable",
            "本机 npm 不可用",
        )
        .await;
        match npm_version {
            Ok(output) if runtime_version_at_least(&output, 10) => {
                tracing::info!(node_version = %String::from_utf8_lossy(&node_version).trim(), "using detected Node/npm for MCP install");
                return Ok(Some(NodeRuntime { node, npm }));
            }
            Err(error)
                if matches!(
                    error.code.as_str(),
                    "mcp_plugin.cancelled" | "mcp_plugin.process_cleanup_failed"
                ) =>
            {
                return Err(error);
            }
            _ => return Ok(None),
        }
    }
    Ok(None)
}

fn runtime_version_at_least(output: &[u8], minimum: u32) -> bool {
    let Ok(version) = std::str::from_utf8(output) else {
        return false;
    };
    let version = version.trim().trim_start_matches('v');
    let parts = version.split('.').collect::<Vec<_>>();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        && parts[0].parse::<u32>().is_ok_and(|major| major >= minimum)
}

fn npm_install_error(stderr: &[u8]) -> AppErrorDto {
    // Only translate known codes; npm output can contain paths, URLs or secrets.
    let output = String::from_utf8_lossy(stderr);
    let code = output
        .lines()
        .find_map(|line| {
            line.strip_prefix("npm error code ")
                .or_else(|| line.strip_prefix("npm ERR! code "))
        })
        .map(str::trim);
    match code {
        Some("E404" | "ETARGET") => installer_error(
            "npm_package_not_found",
            "npm 包或指定版本不存在，请检查包名和版本",
        ),
        Some("EBADENGINE") => installer_error(
            "npm_engine_unsupported",
            "当前 Node.js/npm 版本不满足该插件要求",
        ),
        Some("EACCES" | "EPERM") => installer_error(
            "npm_access_denied",
            "无法写入 MCP 安装目录，请检查目录权限或文件占用",
        ),
        Some(
            "ENOTFOUND"
            | "EAI_AGAIN"
            | "ECONNRESET"
            | "ECONNREFUSED"
            | "ETIMEDOUT"
            | "CERT_HAS_EXPIRED"
            | "UNABLE_TO_VERIFY_LEAF_SIGNATURE",
        ) => installer_error(
            "npm_network_failed",
            "无法连接 npm 包仓库，请检查网络或证书后重试",
        )
        .retryable(),
        _ => installer_error(
            "npm_install_failed",
            "npm MCP 插件安装失败，请检查网络、包版本及本机运行环境后重试",
        ),
    }
}

async fn run_lifecycle_command(
    command: &Path,
    args: &[String],
    current_directory: Option<&Path>,
    cancellation: &CancellationToken,
    timeout: Duration,
    error_code: &'static str,
    error_message: &'static str,
) -> AppResult<Vec<u8>> {
    let mut process = super::background_command(command);
    process
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for name in ["SystemRoot", "WINDIR", "COMSPEC", "TEMP", "TMP", "PATHEXT"] {
        if let Some(value) = std::env::var_os(name) {
            process.env(name, value);
        }
    }
    if let Some(root) = std::env::var_os("SystemRoot") {
        let system = PathBuf::from(root).join("System32");
        if let Ok(path) =
            std::env::join_paths([system.clone(), system.join("WindowsPowerShell/v1.0")])
        {
            process.env("PATH", path);
        }
    }
    if let Some(directory) = current_directory {
        process.current_dir(directory);
    }
    let mut child = process.spawn().map_err(|error| {
        tracing::warn!(%error, executable = %command.display(), "failed to start MCP lifecycle command");
        installer_error(error_code, error_message)
    })?;
    let job = match ProcessJob::attach_with_process_budget(
        child.id(),
        Some((16, PROCESS_MEMORY_BYTES)),
    ) {
        Ok(job) => job,
        Err(_) => {
            let _ = child.start_kill();
            if !matches!(
                tokio::time::timeout(Duration::from_secs(2), child.wait()).await,
                Ok(Ok(_))
            ) {
                return Err(installer_error(
                    "process_cleanup_failed",
                    "MCP 安装进程未能完整释放",
                ));
            }
            return Err(installer_error(
                "process_isolation_failed",
                "无法隔离 MCP 安装进程",
            ));
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let mut output_task =
        tokio::spawn(async move { tokio::join!(read_bounded(stdout), read_bounded(stderr)) });
    let wait = tokio::select! {
        biased;
        _ = cancellation.cancelled() => {
            job.terminate();
            Err(installer_error("cancelled", "MCP 安装已取消"))
        }
        result = tokio::time::timeout(timeout, child.wait()) => match result {
            Ok(Ok(status)) if status.success() => Ok(()),
            Ok(Ok(status)) => {
                tracing::warn!(exit_code = status.code(), error_code, "MCP lifecycle command failed");
                Err(installer_error(error_code, error_message))
            },
            Ok(Err(_)) => Err(installer_error(error_code, error_message)),
            Err(_) => {
                job.terminate();
                Err(installer_error("install_timeout", "MCP 安装操作超时"))
            }
        },
    };
    let (stdout, stderr) =
        match tokio::time::timeout(Duration::from_secs(2), &mut output_task).await {
            Ok(Ok(output)) => output,
            Ok(Err(_)) => (Vec::new(), Vec::new()),
            Err(_) => {
                output_task.abort();
                let _ = output_task.await;
                (Vec::new(), Vec::new())
            }
        };
    let cleanup =
        tokio::task::spawn_blocking(move || job.terminate_and_wait(Duration::from_secs(2))).await;
    if !matches!(cleanup, Ok(Ok(()))) {
        return Err(installer_error(
            "process_cleanup_failed",
            "MCP 安装进程未能完整释放",
        ));
    }
    wait.map(|()| stdout).map_err(|error| {
        if error.code == "mcp_plugin.npm_install_failed" {
            npm_install_error(&stderr)
        } else {
            error
        }
    })
}

async fn read_bounded(stream: Option<impl tokio::io::AsyncRead + Unpin>) -> Vec<u8> {
    let Some(mut stream) = stream else {
        return Vec::new();
    };
    let mut output = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let remaining = COMMAND_OUTPUT_BYTES.saturating_sub(output.len());
                output.extend_from_slice(&chunk[..read.min(remaining)]);
            }
        }
    }
    output
}

async fn locate_docker(cancellation: &CancellationToken) -> AppResult<PathBuf> {
    let system_root = std::env::var_os("SystemRoot")
        .ok_or_else(|| installer_error("docker_unavailable", "本机未检测到 Docker Desktop"))?;
    let where_exe = PathBuf::from(system_root)
        .join("System32")
        .join("where.exe");
    let mut command = super::background_command(&where_exe);
    command
        .arg("docker.exe")
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(installer_error("cancelled", "MCP 安装已取消")),
        result = tokio::time::timeout(Duration::from_secs(5), command.output()) => result
            .map_err(|_| installer_error("docker_unavailable", "本机未检测到 Docker Desktop"))?
            .map_err(|_| installer_error("docker_unavailable", "本机未检测到 Docker Desktop"))?,
    };
    if !output.status.success() || output.stdout.len() > 32 * 1024 {
        return Err(installer_error(
            "docker_unavailable",
            "本机未检测到 Docker Desktop",
        ));
    }
    let path = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| installer_error("docker_unavailable", "本机未检测到 Docker Desktop"))?;
    Ok(path)
}

async fn recreate_directory(path: &Path) -> AppResult<()> {
    if tokio::fs::try_exists(path).await.unwrap_or(false) {
        tokio::fs::remove_dir_all(path)
            .await
            .map_err(|_| installer_error("install_failed", "无法清理 MCP 临时安装目录"))?;
    }
    tokio::fs::create_dir_all(path)
        .await
        .map_err(|_| installer_error("install_failed", "无法创建 MCP 安装目录"))
}

async fn replace_directory(staging: &Path, final_directory: &Path) -> AppResult<()> {
    if tokio::fs::try_exists(final_directory)
        .await
        .unwrap_or(false)
    {
        return Err(installer_error(
            "already_installed",
            "MCP 插件安装目录已存在",
        ));
    }
    if let Some(parent) = final_directory.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|_| installer_error("install_failed", "无法创建 MCP 安装目录"))?;
    }
    tokio::fs::rename(staging, final_directory)
        .await
        .map_err(|_| installer_error("install_failed", "无法提交 MCP 插件安装文件"))
}

async fn cleanup_staging(path: &Path) {
    if let Err(error) = tokio::fs::remove_dir_all(path).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %path.display(), "failed to clean MCP staging directory");
    }
}

async fn cleanup_file(path: &Path) {
    if let Err(error) = tokio::fs::remove_file(path).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %path.display(), "failed to clean MCP temporary download");
    }
}

fn require_windows() -> AppResult<()> {
    if cfg!(windows) {
        Ok(())
    } else {
        Err(installer_error(
            "windows_required",
            "本地 MCP 插件只能在 Windows 桌面应用中安装",
        ))
    }
}

fn installer_error(suffix: &'static str, message: &'static str) -> AppErrorDto {
    AppErrorDto::new(format!("mcp_plugin.{suffix}"), message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[tokio::test]
    async fn lifecycle_helper_has_no_console_window_and_keeps_stdout() {
        let probe = r#"Add-Type -Name ConsoleProbe -Namespace Mcp -MemberDefinition '[System.Runtime.InteropServices.DllImport("kernel32.dll")] public static extern System.IntPtr GetConsoleWindow();'
[Mcp.ConsoleProbe]::GetConsoleWindow().ToInt64()"#;
        let output = run_lifecycle_command(
            Path::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
            &[
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                probe.into(),
            ],
            None,
            &CancellationToken::new(),
            Duration::from_secs(10),
            "probe_failed",
            "MCP 子进程窗口探测失败",
        )
        .await
        .unwrap();
        assert_eq!(String::from_utf8_lossy(&output).trim(), "0");
    }

    fn mcpb_field(
        id: &str,
        kind: McpConfigFieldKind,
        path_kind: Option<McpPluginPathKind>,
        required: bool,
        secret: bool,
    ) -> McpConfigField {
        McpConfigField {
            id: id.into(),
            label: id.into(),
            description: None,
            kind,
            path_kind,
            required,
            secret,
            advanced: !required,
            default_value: None,
            placeholder: None,
            choices: Vec::new(),
        }
    }

    #[test]
    fn npm_errors_are_actionable_without_returning_raw_output() {
        let error = npm_install_error(b"npm error code ETARGET\nnpm error secret=do-not-expose");
        assert_eq!(error.code, "mcp_plugin.npm_package_not_found");
        assert!(!error.message.contains("do-not-expose"));
        assert!(npm_install_error(b"npm ERR! code ETIMEDOUT").retryable);
        assert_eq!(
            npm_install_error(b"npm error code EBADENGINE").code,
            "mcp_plugin.npm_engine_unsupported"
        );
        assert_eq!(
            npm_install_error(b"unexpected secret=do-not-expose").code,
            "mcp_plugin.npm_install_failed"
        );
    }

    #[test]
    fn runtime_probe_requires_a_supported_numeric_version() {
        assert!(runtime_version_at_least(b"v24.20.0\r\n", 22));
        assert!(runtime_version_at_least(b"11.19.0\n", 10));
        assert!(!runtime_version_at_least(b"v18.0.0", 22));
        assert!(!runtime_version_at_least(b"24.20.0\nother output", 22));
        assert!(!runtime_version_at_least(b"24.20.0-nightly", 22));
    }

    #[cfg(windows)]
    tokio::task_local! {
        static OFFLINE_PACKAGE: PathBuf;
    }

    #[cfg(windows)]
    pub(super) fn offline_install_args(mut args: Vec<String>) -> Vec<String> {
        if let Ok(path) = OFFLINE_PACKAGE.try_with(Clone::clone) {
            assert_eq!(args.pop().as_deref(), Some("offline-mcp@1.0.0"));
            args.extend([
                "--offline".into(),
                "--install-links".into(),
                path.to_string_lossy().into_owned(),
            ]);
        }
        args
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "isolated local package requires Windows Node and its bundled package installer"]
    async fn offline_windows_manual_stdio_install() {
        use super::super::{McpPluginService, domain::*};
        use crate::{
            infrastructure::{
                database::Persistence, mcp_plugin_repository::McpPluginRepository,
                protection::TestDataProtector,
            },
            tasks::TaskRegistry,
        };
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("offline package");
        std::fs::create_dir(&package).unwrap();
        std::fs::write(package.join("package.json"), r#"{"name":"offline-mcp","version":"1.0.0","bin":"server.cjs","scripts":{"postinstall":"exit 1"}}"#).unwrap();
        let server = include_str!("../../../../test/fixtures/agent-mcp.cjs");
        std::fs::write(
            package.join("server.cjs"),
            format!("if(process.env.SAMPLE_KEY!=='offline') process.exit(1);\n{server}"),
        )
        .unwrap();
        assert!(
            detect_system_node_runtime(&CancellationToken::new())
                .await
                .unwrap()
                .is_some()
        );
        let db = Persistence::for_test(
            &dir.path().join("local.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await;
        let repo =
            McpPluginRepository::from_persistence(&db, Arc::new(tokio::sync::Semaphore::new(4)));
        let service =
            McpPluginService::new(repo.clone(), TaskRegistry::default(), dir.path()).unwrap();
        let plan = service
            .prepare_install(PrepareMcpPluginInstallRequest {
                owner_id: "local".into(),
                target: McpInstallTarget::Direct {
                    direct: ManualMcpInstallRequest {
                        display_name: "Offline MCP".into(),
                        config: ManualMcpInstallConfig::Npm {
                            package: "offline-mcp".into(),
                            version: "1.0.0".into(),
                            entry: None,
                            args: vec![],
                            environment_names: vec!["SAMPLE_KEY".into()],
                        },
                    },
                },
            })
            .await
            .unwrap();
        let mut install = InstallMcpPluginRequest {
            owner_id: "local".into(),
            plan_id: plan.plan_id,
            option_id: plan.options[0].id.clone(),
            values: BTreeMap::new(),
        };
        assert!(service.install(install.clone()).await.is_err());
        assert_eq!(repo.count().await.unwrap(), 0);
        install.values.insert("SAMPLE_KEY".into(), "offline".into());
        let detail = OFFLINE_PACKAGE
            .scope(package, service.install(install))
            .await
            .unwrap();
        assert!(detail.summary.enabled && detail.artifact_installed && !detail.oauth_supported);
        assert_eq!(detail.summary.tool_count, 1);
        let id = detail.summary.id;
        let entry = repo.get(&id).await.unwrap().artifact_path.unwrap();
        let preview = service
            .preview_uninstall(PreviewUninstallMcpPluginRequest {
                plugin_id: id.clone(),
            })
            .await
            .unwrap();
        service
            .uninstall(UninstallMcpPluginRequest {
                owner_id: "local".into(),
                plugin_id: id,
                confirmation_token: preview.confirmation_token,
            })
            .await
            .unwrap();
        assert!(!Path::new(&entry).exists());
        assert_eq!(repo.count().await.unwrap(), 0);
        service.shutdown();
        service.wait_for_shutdown().await;
        db.close().await;
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "downloads pinned npm packages into a disposable Windows directory"]
    async fn live_npm_install_matrix_uses_detected_runtime_and_cleans_up() {
        use super::super::{
            domain::{McpInstallKind, McpPluginTestStatus},
            resolver::McpInstallResolver,
            runtime::McpRuntime,
        };
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::WARN)
            .with_test_writer()
            .try_init();
        let cancellation = CancellationToken::new();
        let detected = detect_system_node_runtime(&cancellation)
            .await
            .expect("probe system Node/npm")
            .expect("usable system Node/npm");
        let directory = tempfile::tempdir().expect("isolated app data");
        let installer = McpArtifactInstaller::new(directory.path()).expect("installer");
        let resolver = McpInstallResolver::new().expect("resolver");
        for identifier in ["antvis-mcp-server-chart", "mendableai-firecrawl-mcp-server"] {
            let plan = resolver
                .resolve_lobehub(identifier, &cancellation)
                .await
                .expect("automatic install plan");
            println!("{}: resolved {:?}", identifier, plan.public.source);
            let option = plan
                .options
                .values()
                .find(|option| option.public.install_kind == McpInstallKind::Npm)
                .expect("npm install option");
            let plugin_id = uuid::Uuid::new_v4().to_string();
            let installed = installer
                .install(&plugin_id, option, &cancellation)
                .await
                .expect("automatic npm install");
            let StoredLaunchSpec::Stdio { command, .. } = &installed.spec.launch else {
                panic!("local npm launch");
            };
            assert_eq!(Path::new(command), detected.node);
            let ResolvedLaunch::Npm {
                package, version, ..
            } = &option.launch
            else {
                panic!("npm plan");
            };
            let artifact = installed.artifact_path.as_ref().expect("local artifact");
            let manifest: Value = serde_json::from_slice(
                &tokio::fs::read(
                    Path::new(artifact)
                        .join("node_modules")
                        .join(npm_package_path(package))
                        .join("package.json"),
                )
                .await
                .expect("installed manifest"),
            )
            .expect("package JSON");
            assert_eq!(manifest["version"].as_str(), Some(version.as_str()));
            if identifier == "antvis-mcp-server-chart" {
                let config = installed
                    .spec
                    .fields
                    .iter()
                    .filter_map(|field| {
                        field
                            .default_value
                            .as_ref()
                            .map(|value| (field.id.clone(), value.clone()))
                    })
                    .collect();
                let result = McpRuntime::default()
                    .test(&installed.spec, &config, &BTreeMap::new(), &cancellation)
                    .await;
                assert_eq!(
                    result.status,
                    McpPluginTestStatus::Healthy,
                    "{:?}: {:?}",
                    result.error_code,
                    result.error_message
                );
                assert!(!result.capabilities.tools.is_empty());
                println!(
                    "chart: installed {}, MCP handshake and tools/list passed ({} tools)",
                    version,
                    result.capabilities.tools.len()
                );
            } else {
                // No user API key and no Firecrawl API calls in this test.
                println!("firecrawl: installed pinned npm {}", version);
            }
            installer
                .remove_artifact(&plugin_id, artifact)
                .await
                .expect("remove installed package");
            assert!(!Path::new(artifact).exists());
        }
        directory
            .close()
            .expect("all npm files and process handles released");
    }

    #[test]
    fn package_and_archive_paths_cannot_escape_the_install_root() {
        assert_eq!(
            npm_package_path("@scope/server"),
            PathBuf::from("@scope/server")
        );
        assert!(safe_relative_path("dist/index.mjs").is_ok());
        assert!(safe_relative_path("../outside.exe").is_err());
        assert!(safe_relative_path("C:\\outside.exe").is_err());
        assert!(safe_relative_path("server/CON.txt").is_err());
        assert!(safe_relative_path("server/name. ").is_err());
        assert!(safe_relative_path("server/file:name").is_err());
    }

    #[tokio::test]
    async fn npm_entry_uses_manual_path_or_the_matching_named_binary() {
        let directory = tempfile::tempdir().expect("temporary package");
        let package = directory.path();
        std::fs::create_dir_all(package.join("dist")).expect("dist directory");
        std::fs::write(package.join("dist/manual.js"), "manual").expect("manual entry");
        std::fs::write(package.join("dist/server.js"), "server").expect("server entry");
        std::fs::write(package.join("dist/helper.js"), "helper").expect("helper entry");
        std::fs::write(
            package.join("package.json"),
            r#"{"name":"@scope/server","version":"1.0.0"}"#,
        )
        .expect("package manifest");

        assert_eq!(
            resolve_npm_entry(package, Some("dist/manual.js"))
                .await
                .expect("manual entry"),
            package.join("dist/manual.js")
        );
        let error = resolve_npm_entry(package, None)
            .await
            .expect_err("missing bin must require a manual entry");
        assert_eq!(error.code, "mcp_plugin.package_invalid");

        std::fs::write(
            package.join("package.json"),
            r#"{"name":"@scope/server","version":"1.0.0","main":"dist/server.js"}"#,
        )
        .expect("main manifest");
        assert_eq!(
            resolve_npm_entry(package, None)
                .await
                .expect("package main entry"),
            package.join("dist/server.js")
        );

        std::fs::write(
            package.join("package.json"),
            r#"{"name":"@scope/server","version":"1.0.0","bin":{"helper":"dist/helper.js","server":"dist/server.js"}}"#,
        )
        .expect("multi-bin manifest");
        assert_eq!(
            resolve_npm_entry(package, None)
                .await
                .expect("matching package binary"),
            package.join("dist/server.js")
        );
    }

    #[test]
    fn node_runtime_archives_must_have_one_consistent_root() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let archive_path = directory.path().join("runtime.zip");
        let file = std::fs::File::create(&archive_path).expect("archive file");
        let mut writer = zip::ZipWriter::new(file);
        writer
            .start_file("root-a/node.exe", zip::write::SimpleFileOptions::default())
            .expect("first file");
        writer.write_all(b"a").expect("first contents");
        writer
            .start_file(
                "root-b/npm-cli.js",
                zip::write::SimpleFileOptions::default(),
            )
            .expect("second file");
        writer.write_all(b"b").expect("second contents");
        writer.finish().expect("finish archive");

        let error =
            extract_zip_safely_strip_single_root(&archive_path, &directory.path().join("output"))
                .expect_err("multiple roots must be rejected");
        assert_eq!(error.code, "mcp_plugin.archive_path_invalid");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn artifact_cleanup_rejects_symbolic_links() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().expect("temporary directory");
        let root = directory.path().join("mcp");
        let plugins = root.join("plugins");
        let outside = directory.path().join("outside");
        std::fs::create_dir_all(&plugins).expect("plugins directory");
        std::fs::create_dir_all(&outside).expect("outside directory");
        let artifact = plugins.join("plugin-1");
        symlink(&outside, &artifact).expect("artifact symlink");

        let error = validate_artifact_directory(&root, &artifact)
            .await
            .expect_err("symlink must be rejected");
        assert_eq!(error.code, "mcp_plugin.artifact_path_invalid");
    }

    #[test]
    fn node_mcpb_uses_win32_config_and_declared_secure_fields() {
        let manifest = serde_json::json!({
            "compatibility":{"platforms":["win32"]},
            "user_config":{
                "api_key":{"type":"string", "sensitive":true, "required":true},
                "workspace":{"type":"directory", "required":true}
            },
            "server":{"mcp_config":{
                "command":"node",
                "args":["${__dirname}/server/index.js", "--workspace", "${user_config.workspace}"],
                "env":{"API_KEY":"${user_config.api_key}"},
                "platform_overrides":{"win32":{"env":{"PATH_SEPARATOR":"${pathSeparator}"}}}
            }}
        });
        let fields = [
            mcpb_field("api_key", McpConfigFieldKind::Secret, None, true, true),
            mcpb_field(
                "workspace",
                McpConfigFieldKind::Path,
                Some(McpPluginPathKind::Directory),
                true,
                false,
            ),
        ];
        let (arguments, environment) = resolve_mcpb_launch(
            &manifest,
            Path::new("server/index.js"),
            Path::new("C:\\Mcp\\plugin"),
            &fields,
        )
        .expect("supported Node MCPB config");
        assert_eq!(
            arguments[0].value,
            Path::new("C:\\Mcp\\plugin")
                .join("server/index.js")
                .to_string_lossy()
        );
        assert_eq!(arguments[1].include_if, ["workspace"]);
        assert_eq!(arguments[2].value, "{workspace}");
        assert_eq!(
            environment.get("API_KEY").map(String::as_str),
            Some("{api_key}")
        );
        assert_eq!(
            environment.get("PATH_SEPARATOR").map(String::as_str),
            Some("\\")
        );
    }

    #[test]
    fn mcpb_cannot_introduce_unprompted_required_configuration() {
        let manifest = serde_json::json!({
            "user_config":{"token":{"type":"string", "sensitive":true, "required":true}},
            "server":{"mcp_config":{
                "command":"node",
                "args":["server/index.js"],
                "env":{"TOKEN":"${user_config.token}"}
            }}
        });
        let error = resolve_mcpb_launch(
            &manifest,
            Path::new("server/index.js"),
            Path::new("C:\\Mcp\\plugin"),
            &[],
        )
        .expect_err("required config must have been shown by the install plan");
        assert_eq!(error.code, "mcp_plugin.mcpb_config_unsupported");
    }
}
