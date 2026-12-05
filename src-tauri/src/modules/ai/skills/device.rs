use super::{cli::Cli, failure};
use crate::{
    error::AppResult,
    modules::ai::{agent::AgentEvent, chat::AgentCommandPermission, sandbox::Scope},
};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Provider {
    DouyinOpenCli,
}

pub(super) async fn login(
    cli: &Cli,
    provider: Provider,
    scope: &Scope<'_>,
    permission: AgentCommandPermission,
    on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
) -> AppResult<Value> {
    #[cfg(windows)]
    {
        match provider {
            Provider::DouyinOpenCli => douyin::login(cli, scope, permission, on_event).await,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (cli, provider, scope, permission, on_event);
        Err(failure(
            "ai.skill_device_unsupported",
            "当前系统不支持此设备授权工具",
        ))
    }
}

#[cfg(windows)]
mod douyin {
    use super::super::{browser::read_png, registry::safe_under};
    use super::*;
    use crate::modules::ai::{
        agent_questions::{QuestionSession, approve_operation, wait_for_user},
        projects::blocking,
    };
    use serde_json::json;
    use std::{
        path::{Path, PathBuf},
        time::Duration,
    };
    use tokio::{process::Command, sync::Semaphore, time::Instant};

    static LOGIN: Semaphore = Semaphore::const_new(1);
    const MAX_WAIT: Duration = Duration::from_secs(5 * 60);
    const MAX_QR_BASE64: usize = 96 * 1024;

    #[derive(Deserialize)]
    struct Receipt {
        data: LoginResult,
    }

    #[derive(Deserialize)]
    #[serde(tag = "status", rename_all = "lowercase")]
    enum LoginResult {
        Success,
        Pending {
            #[serde(default)]
            qr_image_path: Option<PathBuf>,
            #[serde(default)]
            expires_at: Option<chrono::DateTime<chrono::Utc>>,
            #[serde(default)]
            retry_after_seconds: Option<u64>,
        },
    }

    pub(super) async fn login(
        cli: &Cli,
        scope: &Scope<'_>,
        permission: AgentCommandPermission,
        on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
    ) -> AppResult<Value> {
        let _lease = LOGIN.try_acquire().map_err(|_| {
            failure(
                "ai.skill_device_busy",
                "抖音 CLI 已有一个正在进行的登录请求",
            )
        })?;
        let home = cli.home.clone();
        let executable = blocking(cli.slots.clone(), move || {
            let path = home.join("AppData/Local/douyin-open-cli/bin/douyin-open-cli.exe");
            if safe_under(&home, &path) && path.is_file() {
                Ok(path)
            } else {
                Err(failure(
                    "ai.skill_device_missing",
                    "找不到当前用户安装的抖音 CLI",
                ))
            }
        })
        .await?;
        if !approve_operation(permission, scope.cancellation, on_event, || {
            QuestionSession::device_start(
                "允许发起抖音 CLI 登录吗？".into(),
                "使用当前 Windows 用户的抖音 CLI 请求默认的全部授权范围。需要扫码时，二维码会在本次回复中限时显示。".into(),
            )
        }).await? {
            return Err(failure("ai.skill_declined", "本次登录未获授权"));
        }
        let temp = cli.scratch_dir().await?;
        let result = authorize(cli, &executable, temp.path(), scope, on_event).await;
        blocking(cli.slots.clone(), move || {
            temp.close()
                .map_err(|_| failure("ai.skill_io_failed", "无法清理本次登录的临时图片"))
        })
        .await?;
        result
    }

    async fn authorize(
        cli: &Cli,
        executable: &Path,
        temp: &Path,
        scope: &Scope<'_>,
        on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
    ) -> AppResult<Value> {
        let result = request(cli, executable, temp, "--begin").await?;
        let LoginResult::Pending {
            qr_image_path,
            expires_at,
            retry_after_seconds,
        } = result
        else {
            return Ok(json!({"status":"success"}));
        };
        let invalid = || {
            failure(
                "ai.skill_device_qr_invalid",
                "抖音 CLI 未返回本次可展示的登录二维码",
            )
        };
        let path = qr_image_path.ok_or_else(invalid)?;
        let expires = expires_at.ok_or_else(invalid)?;
        let duration = (expires - chrono::Utc::now())
            .to_std()
            .map_err(|_| expired())?
            .min(MAX_WAIT);
        let deadline = Instant::now() + duration;
        let temp_root = temp.to_path_buf();
        let image = blocking(cli.slots.clone(), move || {
            if !safe_under(&temp_root, &path) {
                return Err(invalid());
            }
            let image = read_png(&path).map_err(|_| invalid())?;
            if image.len() > MAX_QR_BASE64 {
                return Err(invalid());
            }
            Ok(image)
        })
        .await?;
        let question = QuestionSession::device_authorization(
            "抖音",
            image,
            deadline.saturating_duration_since(Instant::now()),
        )?;
        if !wait_for_user(question, scope.cancellation, on_event).await? {
            return Err(if Instant::now() >= deadline {
                expired()
            } else {
                failure("ai.skill_declined", "本次抖音登录已取消")
            });
        }

        let mut retry_after = retry_after_seconds;
        loop {
            let wait = Duration::from_secs(retry_after.unwrap_or(3).max(1));
            if wait >= deadline.saturating_duration_since(Instant::now()) {
                return Err(expired());
            }
            tokio::select! {
                _ = scope.cancellation.cancelled() => return Err(failure("ai.cancelled", "本次抖音登录已取消")),
                _ = tokio::time::sleep(wait) => {}
            }
            // Let the CLI owner finish child cleanup even when the provider is slow.
            match request(cli, executable, temp, "--complete").await? {
                LoginResult::Success => return Ok(json!({"status":"success"})),
                LoginResult::Pending {
                    retry_after_seconds,
                    ..
                } => retry_after = retry_after_seconds,
            }
        }
    }

    async fn request(
        cli: &Cli,
        executable: &Path,
        temp: &Path,
        action: &str,
    ) -> AppResult<LoginResult> {
        let mut command = Command::new(executable);
        command.args(["auth", "login", action, "--output", "json"]);
        #[cfg(test)]
        let isolated = std::env::var_os("TOOLBOX_QA_DOUYIN_AUTH_DIR").map(PathBuf::from);
        #[cfg(test)]
        let extra: Vec<_> = isolated
            .as_deref()
            .map(|path| ("DOUYIN_OPEN_CLI_AUTH_DIR", path))
            .into_iter()
            .collect();
        #[cfg(not(test))]
        let extra = [];
        let output = cli.run_program_in(command, temp, &extra).await?;
        // The CLI can print a terminal QR code or credentials. Only project the
        // validated status and use the original PNG through the private answer panel.
        let failed = || {
            failure(
                "ai.skill_device_failed",
                "抖音 CLI 未能完成此次设备授权请求",
            )
        };
        if output.exit_code != Some(0) || output.truncated {
            return Err(failed());
        }
        serde_json::from_str::<Receipt>(&output.stdout)
            .map(|receipt| receipt.data)
            .map_err(|_| failed())
    }

    fn expired() -> crate::error::AppErrorDto {
        failure("ai.skill_device_expired", "本次抖音登录二维码已过期")
    }
}
