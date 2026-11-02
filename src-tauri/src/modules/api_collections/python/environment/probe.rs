use super::*;

impl PythonEnvironmentService {
    #[cfg(not(windows))]
    pub(super) async fn probe(&self, _context: Context) -> AppResult<CollectionPythonDiscovery> {
        Err(error(
            "python_windows_required",
            "请在 Windows 桌面应用中检测 Python",
        ))
    }
    #[cfg(windows)]
    pub(super) async fn probe(&self, context: Context) -> AppResult<CollectionPythonDiscovery> {
        let root = self.inner.root.clone();
        context.blocking(move || prepare_root(&root)).await?;
        let mut paths = context.blocking(|| Ok(super::discovery::paths())).await?;
        #[cfg(test)]
        if let Some(fixture) = self.inner.test_paths.lock().clone() {
            paths = fixture;
        }
        let started = Instant::now();
        if let Some(launcher) = paths.launcher
            && let Ok(output) = process::run(
                launcher,
                vec!["-0p".into()],
                self.inner.root.clone(),
                vec![],
                Duration::from_secs(3),
                16 * 1024,
                &context,
            )
            .await
        {
            for line in String::from_utf8_lossy(&output.stdout).lines().take(32) {
                if paths.python.len() >= 16 {
                    break;
                }
                if let Some(start) = line.find(":\\").and_then(|colon| colon.checked_sub(1)) {
                    paths.python.push(PathBuf::from(line[start..].trim()));
                }
            }
        }
        let mut candidates = Vec::new();
        let mut seen = HashSet::new();
        for path in paths.python.into_iter().take(16) {
            if context.cancel.is_cancelled() {
                return Err(error("python_cancelled", "Python 检测已取消"));
            }
            if !seen.insert(path.to_string_lossy().to_lowercase()) {
                continue;
            }
            let id = uuid::Uuid::new_v4().to_string();
            let mut candidate = Candidate {
                dto: CollectionPythonCandidate {
                    id,
                    path: path.to_string_lossy().into(),
                    version: None,
                    architecture: None,
                    usable: false,
                    problem: None,
                },
                path: path.clone(),
                identity: String::new(),
            };
            let pin_path = path.clone();
            let result = async {
                let (path, identity) = context
                    .blocking(move || super::discovery::pin(&pin_path))
                    .await?;
                let timeout = Duration::from_secs(15)
                    .saturating_sub(started.elapsed())
                    .min(Duration::from_secs(3));
                if timeout.is_zero() {
                    return Err(error(
                        "python_probe_timeout",
                        "本轮检测已到 15 秒上限，请重新检测",
                    ));
                }
                let output = process::run(
                    path.clone(),
                    vec!["-I".into(), "-c".into(), PROBE.into()],
                    self.inner.root.clone(),
                    vec![],
                    timeout,
                    16 * 1024,
                    &context,
                )
                .await?;
                let probe = process::validate_probe(&output, false)?;
                let actual = PathBuf::from(
                    probe["executable"]
                        .as_str()
                        .ok_or_else(|| error("python_probe_failed", "解释器路径无效"))?,
                );
                let actual_pin = context
                    .blocking(move || super::discovery::pin(&actual))
                    .await?;
                if actual_pin.1 != identity {
                    return Err(error(
                        "python_redirected",
                        "Python 入口重定向到不同文件，请选择其真实解释器",
                    ));
                }
                Ok::<_, crate::error::AppErrorDto>((actual_pin.0, identity, probe))
            }
            .await;
            match result {
                Ok((path, identity, probe)) => {
                    candidate.path = path;
                    candidate.identity = identity;
                    candidate.dto.version = probe["version"].as_str().map(str::to_owned);
                    candidate.dto.architecture = probe["architecture"].as_str().map(str::to_owned);
                    candidate.dto.usable = true;
                }
                Err(cause) => candidate.dto.problem = Some(cause),
            }
            candidates.push(candidate);
        }
        candidates.sort_by_key(|candidate| {
            (
                !candidate.dto.usable,
                !candidate
                    .dto
                    .version
                    .as_ref()
                    .is_some_and(|version| version.starts_with("3.12.")),
                candidate.dto.path.clone(),
            )
        });
        let mut uv = Uv {
            dto: CollectionUvStatus {
                path: None,
                version: None,
                usable: false,
                problem: None,
            },
            path: None,
            identity: None,
        };
        if let Some(path) = paths.uv {
            let pin = path.clone();
            let result = async {
                let (path, identity) = context
                    .blocking(move || super::discovery::pin(&pin))
                    .await?;
                let remaining = Duration::from_secs(15)
                    .saturating_sub(started.elapsed())
                    .min(Duration::from_secs(3));
                let output = process::run(
                    path.clone(),
                    vec!["--version".into()],
                    self.inner.root.clone(),
                    vec![],
                    remaining,
                    4096,
                    &context,
                )
                .await?;
                let text = std::str::from_utf8(&output.stdout)
                    .map_err(|_| error("uv_probe_failed", "uv 版本输出无效"))?
                    .trim()
                    .to_owned();
                if !output.success
                    || !text.starts_with("uv ")
                    || text.len() > 256
                    || text.contains(['\n', '\r', '\0'])
                {
                    return Err(error("uv_probe_failed", "uv 未通过可用性测试"));
                }
                validate_uv_version(&text)?;
                Ok::<_, crate::error::AppErrorDto>((path, identity, text))
            }
            .await;
            match result {
                Ok((path, identity, version)) => {
                    uv.dto = CollectionUvStatus {
                        path: Some(path.to_string_lossy().into()),
                        version: Some(version),
                        usable: true,
                        problem: None,
                    };
                    uv.path = Some(path);
                    uv.identity = Some(identity);
                }
                Err(cause) => uv.dto.problem = Some(cause),
            }
        } else {
            uv.dto.problem = Some(error(
                "uv_missing",
                "未找到可用 uv；在本机安装后点击重新检测，不会自动联网安装",
            ));
        }
        let cache = Cache {
            at: Instant::now(),
            candidates,
            uv,
        };
        let dto = cache.dto(false);
        *self.inner.cache.lock() = Some(cache);
        Ok(dto)
    }
}

#[cfg(any(windows, test))]
pub(super) fn validate_uv_version(text: &str) -> AppResult<()> {
    let parts = text
        .strip_prefix("uv ")
        .and_then(|text| text.split_whitespace().next())
        .and_then(|text| {
            let mut parts = text.split('.');
            Some((
                parts.next()?.parse::<u16>().ok()?,
                parts.next()?.parse::<u16>().ok()?,
                parts.next()?.parse::<u16>().ok()?,
            ))
        });
    if parts.is_none_or(|version| version < (0, 9, 24)) {
        return Err(error(
            "uv_version_unsupported",
            "需要 uv 0.9.24 或更新版本，请更新本机 uv 后重新检测",
        ));
    }
    Ok(())
}
