use super::*;

impl PythonEnvironmentService {
    #[cfg(not(windows))]
    pub(super) async fn create_environment(
        &self,
        _collection: &str,
        _candidate: Candidate,
        _uv: Uv,
        _rebuild: bool,
        _context: Context,
    ) -> AppResult<CollectionPythonEnvironment> {
        Err(error(
            "python_windows_required",
            "请在 Windows 桌面应用中创建 Python 环境",
        ))
    }
    #[cfg(windows)]
    pub(super) async fn create_environment(
        &self,
        collection: &str,
        candidate: Candidate,
        uv: Uv,
        rebuild: bool,
        context: Context,
    ) -> AppResult<CollectionPythonEnvironment> {
        let root = self.inner.root.clone();
        let collection = collection.to_owned();
        let check_root = root.clone();
        let check_collection = collection.clone();
        let previous = context
            .blocking(move || {
                prepare_root(&check_root)?;
                if rebuild {
                    Ok(read_environment(&check_root, &check_collection)
                        .ok()
                        .flatten())
                } else {
                    read_environment(&check_root, &check_collection)
                }
            })
            .await?;
        if !rebuild && let Some((manifest, _)) = &previous {
            if manifest.python_identity != candidate.identity {
                return Err(error(
                    "python_environment_mismatch",
                    "现有环境使用不同解释器，请点击重建环境",
                ));
            }
            let output = process::run(
                process::executable(&root.join(environment_name(&collection))),
                vec!["-I".into(), "-c".into(), PROBE.into()],
                root.clone(),
                vec![],
                Duration::from_secs(3),
                16 * 1024,
                &context,
            )
            .await?;
            process::validate_probe(&output, true)?;
            return Ok(self.describe(
                manifest.clone(),
                previous.as_ref().map_or(0, |(_, bytes)| *bytes),
            ));
        }
        let reserve_root = root.clone();
        context
            .blocking(move || {
                let (count, bytes) = runtime_usage(&reserve_root)?;
                if count >= MAX_ENVIRONMENTS
                    || bytes > MAX_RUNTIME_BYTES.saturating_sub(MAX_ENVIRONMENT_BYTES)
                {
                    return Err(error(
                        "python_environment_limit",
                        "Python 环境已达 64 个或 512 MiB 预算，请先清理不使用的集合环境",
                    ));
                }
                Ok(())
            })
            .await?;
        let python = candidate.path.clone();
        let python_identity = candidate.identity.clone();
        let uv_path = uv
            .path
            .clone()
            .ok_or_else(|| error("uv_missing", "未找到可用 uv"))?;
        let uv_identity = uv
            .identity
            .clone()
            .ok_or_else(|| error("uv_missing", "uv 入口身份无效，请重新检测"))?;
        let pinned_uv = uv_path.clone();
        context
            .blocking(move || {
                if super::discovery::pin(&python)?.1 != python_identity
                    || super::discovery::pin(&pinned_uv)?.1 != uv_identity
                {
                    return Err(error(
                        "python_executable_changed",
                        "Python/uv 已改变，请重新检测后创建环境",
                    ));
                }
                Ok(())
            })
            .await?;
        let stage = root.join(format!(".creating-{collection}-{}", uuid::Uuid::new_v4()));
        let create_stage = stage.clone();
        context
            .blocking(move || {
                std::fs::create_dir(&create_stage)
                    .map_err(|_| error("python_directory_unwritable", "无法创建 Python 临时目录"))
            })
            .await?;
        let environment = stage.join("venv");
        let timeout = Duration::from_secs(60);
        #[cfg(test)]
        let timeout = self.inner.test_venv_timeout.lock().unwrap_or(timeout);
        let deadline = Instant::now() + timeout;
        let result = async {
            let args = vec![
                "--no-config".into(),
                "--offline".into(),
                "--no-python-downloads".into(),
                "--no-cache".into(),
                "venv".into(),
                "--no-project".into(),
                "--no-managed-python".into(),
                "--relocatable".into(),
                "--python".into(),
                candidate.path.to_string_lossy().into(),
                environment.to_string_lossy().into(),
            ];
            let output = process::run(
                uv_path,
                args,
                root.clone(),
                vec![],
                deadline.saturating_duration_since(Instant::now()),
                64 * 1024,
                &context,
            )
            .await?;
            if !output.success {
                return Err(error(
                    "python_venv_failed",
                    "uv 创建环境失败，请检查解释器与应用目录权限后重试",
                ));
            }
            let probe = process::run(
                process::executable(&environment),
                vec!["-I".into(), "-c".into(), PROBE.into()],
                root.clone(),
                vec![],
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(3)),
                16 * 1024,
                &context,
            )
            .await?;
            process::validate_probe(&probe, true)?;
            let manifest = Manifest {
                version: 1,
                collection_id: collection.clone(),
                python_path: candidate.path,
                python_identity: candidate.identity,
                python_version: candidate
                    .dto
                    .version
                    .ok_or_else(|| error("python_probe_failed", "Python 版本信息不可用"))?,
                uv_version: uv
                    .dto
                    .version
                    .ok_or_else(|| error("uv_probe_failed", "uv 版本信息不可用"))?,
                revision: previous.as_ref().map_or(Ok(1), |(manifest, _)| {
                    manifest
                        .revision
                        .checked_add(1)
                        .ok_or_else(|| error("python_revision_limit", "环境修订已达上限，请先清理"))
                })?,
                runtime: 1,
            };
            let final_root = root.clone();
            let stage_environment = environment.clone();
            let manifest_out = manifest.clone();
            let (bytes, retired) = context
                .blocking(move || {
                    directory_bytes(&stage_environment, MAX_ENVIRONMENT_BYTES - 8192)?;
                    write_manifest(&stage_environment, &manifest_out)?;
                    let size = directory_bytes(&stage_environment, MAX_ENVIRONMENT_BYTES)?;
                    let final_path = final_root.join(environment_name(&manifest_out.collection_id));
                    let retired = final_root.join(format!(
                        ".retired-{}-{}",
                        manifest_out.collection_id,
                        uuid::Uuid::new_v4()
                    ));
                    let previous = entry_exists(&final_path)
                        .map_err(|_| error("python_directory_unavailable", "无法检查旧环境目录"))?;
                    if previous {
                        std::fs::rename(&final_path, &retired).map_err(|_| {
                            error(
                                "python_environment_busy",
                                "旧环境被占用，请结束脚本或关闭占用程序后重试",
                            )
                        })?;
                    }
                    if std::fs::rename(&stage_environment, &final_path).is_err() {
                        if previous {
                            let _ = std::fs::rename(&retired, &final_path);
                        }
                        return Err(error(
                            "python_commit_failed",
                            "无法保存新环境，已尝试恢复原环境；请重新检测",
                        ));
                    }
                    Ok((size, previous.then_some(retired)))
                })
                .await?;
            // Keep the old directory until a self-test in the final location
            // passes. Cancellation or a broken relocation restores the old one.
            let tested = async {
                let probe = process::run(
                    process::executable(&root.join(environment_name(&collection))),
                    vec!["-I".into(), "-c".into(), PROBE.into()],
                    root.clone(),
                    vec![],
                    deadline
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_secs(3)),
                    16 * 1024,
                    &context,
                )
                .await?;
                process::validate_probe(&probe, true)?;
                let final_path = root.join(environment_name(&collection));
                context
                    .blocking(move || directory_bytes(&final_path, MAX_ENVIRONMENT_BYTES))
                    .await
            }
            .await;
            let final_path = root.join(environment_name(&collection));
            let failed = stage.join("failed");
            let bytes = match tested {
                Ok(actual) => actual.max(bytes),
                Err(cause) => {
                    context
                        .cleanup_blocking(move || {
                            std::fs::rename(&final_path, &failed).map_err(|_| {
                                error(
                                    "python_recovery_pending",
                                    "新环境自检失败且被占用，请重试清理环境",
                                )
                            })?;
                            if let Some(retired) = retired {
                                std::fs::rename(retired, final_path).map_err(|_| {
                                    error("python_recovery_pending", "旧环境待恢复，请重新检测")
                                })?;
                            }
                            Ok(())
                        })
                        .await?;
                    return Err(cause);
                }
            };
            if let Some(retired) = retired {
                context
                    .cleanup_blocking(move || remove_owned_tree(&retired))
                    .await?;
            }
            Ok(self.describe(manifest, bytes))
        }
        .await;
        let cleanup = stage.clone();
        context
            .cleanup_blocking(move || {
                if entry_exists(&cleanup)
                    .map_err(|_| error("python_cleanup_failed", "无法检查临时环境目录"))?
                {
                    remove_owned_tree(&cleanup)
                } else {
                    Ok(())
                }
            })
            .await?;
        result
    }
}
