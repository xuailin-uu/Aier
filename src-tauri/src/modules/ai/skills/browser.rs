use super::{cli::Cli, failure, registry::Record};
use crate::error::AppResult;
use crate::modules::ai::{
    agent::AgentEvent,
    agent_questions::{QuestionSession, approve_operation},
    chat::AgentCommandPermission,
    sandbox::Scope,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
};
use tokio::process::Command;

const MAX_SCREENSHOT: u64 = 2 * 1024 * 1024;

pub(super) fn read_png(path: &Path) -> AppResult<String> {
    let invalid = || failure("ai.skill_browser_failed", "网页截图缺失或格式无效");
    let meta = path.symlink_metadata().map_err(|_| invalid())?;
    if !meta.is_file() || super::registry::reparse(&meta) {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| invalid())?
        .take(MAX_SCREENSHOT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() as u64 > MAX_SCREENSHOT {
        return Err(failure(
            "ai.task_file_content_limit",
            "网页截图超过 2 MiB，请缩小截图范围或使用页面文本",
        ));
    }
    let size = imagesize::blob_size(&bytes).map_err(|_| invalid())?;
    if imagesize::image_type(&bytes).ok() != Some(imagesize::ImageType::Png)
        || !bytes.ends_with(b"\0\0\0\0IEND\xaeB`\x82")
        || !(1..=8192).contains(&size.width)
        || !(1..=8192).contains(&size.height)
        || size.width * size.height > 16_777_216
    {
        return Err(invalid());
    }
    Ok(STANDARD.encode(bytes))
}

// Keep pixels out of the public tool receipt. Replays must project the same public receipt.
fn public_receipt(mut value: Value) -> AppResult<Value> {
    value
        .as_object_mut()
        .ok_or_else(super::invalid)?
        .remove("png");
    Ok(value)
}

// Resolve the installed binary from the vendor installation, never from a skill,
// the current project, or PATH. Verify the physical version directory on each use.
#[cfg(windows)]
pub(super) fn vendor_directory(package: &Path) -> Option<PathBuf> {
    let base =
        PathBuf::from(std::env::var_os("ProgramFiles")?).join("Citro Labs/ego lite/Application");
    let base = base.canonicalize().ok()?;
    let version = package.parent()?.parent()?;
    if version.parent()? != base
        || package != version.join("ego-skills").join("ego-browser")
        || !super::registry::safe_under(&base, package)
    {
        return None;
    }
    Some(version.to_owned())
}

fn executable(home: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let package = home
            .join(".local/share/ego/ego-skills")
            .canonicalize()
            .ok()?;
        let version = vendor_directory(&package)?;
        let exe = version.join("ego-browser.exe");
        if super::registry::safe_under(&version, &exe) && exe.is_file() {
            return Some(exe);
        }
    }
    let _ = home;
    None
}

fn edge_executable() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    ["ProgramFiles(x86)", "ProgramW6432", "ProgramFiles"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .find_map(|root| {
            let root = root.canonicalize().ok()?;
            let path = root.join("Microsoft/Edge/Application/msedge.exe");
            (super::registry::safe_under(&root, &path) && path.is_file()).then_some(path)
        })
}

async fn capture_isolated_viewport(cli: &Cli, url: &reqwest::Url, dir: &Path) -> AppResult<()> {
    let edge = crate::modules::ai::projects::blocking(cli.slots.clone(), || {
        edge_executable().ok_or_else(|| {
            failure(
                "ai.skill_browser_capture_timeout",
                "Ego Lite 未能截取网页画面，且未找到可用于隔离截图的 Microsoft Edge",
            )
        })
    })
    .await?;
    let mut profile = OsString::from("--user-data-dir=");
    profile.push(dir.join("edge-profile"));
    let mut screenshot = OsString::from("--screenshot=");
    screenshot.push(dir.join("edge-viewport.png"));
    let mut command = Command::new(edge);
    command
        .args([
            "--headless=new",
            "--disable-gpu",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-background-networking",
            "--disable-extensions",
            "--renderer-process-limit=2",
            "--js-flags=--max-old-space-size=128",
            "--disable-breakpad",
            "--noerrdialogs",
            "--window-size=1200,920",
            "--timeout=14000",
        ])
        .arg(profile)
        .arg(screenshot)
        .arg(url.as_str());
    let output = cli
        .run_program_in(command, dir, &[])
        .await
        .map_err(|error| {
            if error.code == "ai.skill_cli_failed" {
                failure(
                    "ai.skill_browser_capture_failed",
                    "Ego Lite 截图超时，且隔离浏览器无法启动或回收",
                )
            } else {
                error
            }
        })?;
    if output.exit_code != Some(0) {
        return Err(failure(
            "ai.skill_browser_capture_failed",
            "Ego Lite 截图超时，隔离浏览器也未能生成网页截图",
        ));
    }
    Ok(())
}

pub(super) async fn visit(
    cli: &Cli,
    url: &reqwest::Url,
    record: &Record,
    scope: &Scope<'_>,
    call: &str,
    (screenshot, permission): (bool, AgentCommandPermission),
    on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
) -> AppResult<Value> {
    let digest = if screenshot {
        super::hash(format!("{}\0{call}", scope.store.task).as_bytes())
    } else {
        super::hash(call.as_bytes())
    };
    let key = format!("skill-browse-{digest}");
    let mut intent = json!({"skillId":record.id, "revision":record.revision, "url":url.as_str()});
    // Preserve the original text-only operation identity across upgrades.
    if screenshot {
        // A regenerated attempt captures its own page under the new task's permission.
        intent["screenshot"] = json!(true);
        intent["task"] = json!(scope.store.task);
    }
    if let Some((receipt, failed)) = scope
        .store
        .begin_operation(&key, "skills.browse", &intent)
        .await?
    {
        if failed {
            return Err(failure("ai.skill_browser_failed", receipt));
        }
        return public_receipt(serde_json::from_str(&receipt).map_err(|_| super::invalid())?);
    }
    let result = async {
        let home = cli.home.clone();
        let exe = crate::modules::ai::projects::blocking(cli.slots.clone(), move || {
            executable(&home).ok_or_else(|| {
                failure(
                    "ai.skill_browser_missing",
                    "找不到受支持的 Windows Ego Lite 安装；请检查当前用户的浏览器安装",
                )
            })
        })
        .await?;
        if !approve_operation(permission, scope.cancellation, on_event, || {
            let host = url.host_str().unwrap_or_default();
            QuestionSession::skill(
                if screenshot {
                    format!("允许截取 {host} 的网页画面供当前模型分析吗？")
                } else {
                    format!("允许使用 ego-browser 浏览 {host} 吗？")
                },
                if screenshot {
                    format!("打开 {url}，读取标题和可见文本并截取当前网页可视区域。截图在本次回复中可见，可发送给当前模型分析，可能包含登录后的页面内容。Ego Lite 截图不可用时用未登录的隔离 Edge 重新打开同一地址。完成后关闭本次标签页。")
                } else {
                    format!("打开 {url}，读取页面标题和可见文本摘要，然后关闭本次标签页。")
                },
            )
        }).await? {
            return Err(failure("ai.skill_declined", "本次浏览未获授权"));
        }
        let mut guide = Command::new(&exe);
        guide.arg("skill");
        let guide = cli.run_program(guide).await?;
        if guide.exit_code != Some(0) || !guide.stdout.contains("[ego-browser:skill] end of guide")
        {
            return Err(failure(
                "ai.skill_browser_incompatible",
                "Ego Lite 未返回完整的本机调用指南",
            ));
        }
        let capture = if screenshot { Some(cli.scratch_dir().await?) } else { None };
        let path = capture.as_ref().map(|dir| dir.path().join("viewport.png"));
        let script = include_str!("browser_visit.js")
            .replace("__SCREENSHOT__", &json!(path).to_string())
            .replace(
                "__SPACE__",
                &json!(format!("Developer Toolbox {}", uuid::Uuid::new_v4())).to_string(),
            )
            .replace("__URL__", &json!(url.as_str()).to_string());
        let mut command = Command::new(&exe);
        command.args(["nodejs", "-e", &script]);
        let output = cli.run_program(command).await?;
        let page = output
            .stdout
            .lines()
            .chain(output.stderr.lines())
            .filter_map(|line| line.strip_prefix("TOOLBOX_PAGE "))
            .find_map(|data| serde_json::from_str::<Value>(data).ok());
        match page {
            Some(mut page) if output.exit_code == Some(0) && page["url"].is_string() => {
                let capture_unavailable = page.as_object_mut().and_then(|page| page.remove("captureUnavailable")) == Some(Value::Bool(true));
                let mut receipt = json!({"skillId":record.id,"revision":record.revision,"page":page});
                if let Some(dir) = capture {
                    let (name, source) = if capture_unavailable {
                        capture_isolated_viewport(cli, url, dir.path()).await?;
                        ("edge-viewport.png", "edgeIsolated")
                    } else {
                        ("viewport.png", "egoBrowser")
                    };
                    let png = crate::modules::ai::projects::blocking(cli.slots.clone(), move || {
                        let result = read_png(&dir.path().join(name));
                        dir.close().map_err(|_| failure("ai.skill_io_failed", "无法清理本次浏览的临时文件"))?;
                        result
                    }).await?;
                    receipt["png"] = json!(png);
                    receipt["screenshot"] = json!(format!("/screenshots/{digest}.png"));
                    receipt["screenshotSource"] = json!(source);
                    receipt["next"] = json!(if capture_unavailable {
                        "Use read_file to inspect the screenshot. The isolated Edge viewport was captured from a fresh visit without the Ego Lite login state, so it may differ from the page text."
                    } else {
                        "Use read_file with the screenshot path to inspect the viewport in this task."
                    });
                }
                Ok(receipt)
            }
            _ => Err(failure(
                "ai.skill_browser_failed",
                format!("Ego Lite 未完成页面读取（退出码 {:?}）", output.exit_code),
            )),
        }
    }
    .await;
    let (receipt, failed) = match &result {
        Ok(value) => (value.to_string(), false),
        Err(error) => (error.message.clone(), true),
    };
    scope.store.finish_operation(&key, &receipt, failed).await?;
    result.and_then(public_receipt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_is_bounded_and_private_on_replay() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("viewport.png");
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4AWJiaGD4DwAAAP//y74BWwAAAAZJREFUAwACjgGC7W1GIgAAAABJRU5ErkJggg==";
        std::fs::write(&file, STANDARD.decode(png).unwrap()).unwrap();
        assert_eq!(read_png(&file).unwrap(), png);
        let public = json!({"page":{"text":""},"screenshot":"/screenshots/example.png"});
        let mut stored = public.clone();
        stored["png"] = json!(png);
        assert_eq!(public_receipt(stored).unwrap(), public);
        std::fs::write(&file, b"invalid").unwrap();
        assert!(read_png(&file).is_err());
        std::fs::write(&file, vec![0; MAX_SCREENSHOT as usize + 1]).unwrap();
        assert_eq!(
            read_png(&file).unwrap_err().code,
            "ai.task_file_content_limit"
        );
    }
}
