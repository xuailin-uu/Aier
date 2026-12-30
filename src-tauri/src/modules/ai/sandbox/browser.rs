use super::*;

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Step {
    Click { selector: String },
    Visible { selector: String },
    Check { selector: String },
    Uncheck { selector: String },
    Fill { selector: String, value: String },
    Press { selector: String, value: String },
    Select { selector: String, value: String },
    ExpectText { selector: String, value: String },
    Reload {},
    Restart {},
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Page {
    operation: String,
    port: std::num::NonZeroU16,
    path: Option<String>,
    command: Option<String>,
    timeout_ms: Option<u64>,
    #[serde(default)]
    steps: Vec<Step>,
    #[serde(default)]
    recheck_environment: bool,
}

fn argument() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_tool_arguments_invalid",
        "请提供本地服务的端口、站内路径和有效的页面操作",
    )
}

impl Page {
    fn parse(args: &Value, allow_command: bool) -> AppResult<Self> {
        let page: Self = serde_json::from_value(args.clone()).map_err(|_| argument())?;
        if page.command.is_some() && !allow_command {
            return Err(AppErrorDto::new(
                "ai.agent_tool_not_allowed",
                "只读检查只能使用内置的静态服务，不能启动自定义命令。",
            ));
        }
        let bad = |s: &str| s.trim().is_empty() || s.contains('\0');
        if page.operation != "check"
            || page
                .command
                .as_deref()
                .is_some_and(|s| bad(s) || s.len() > MAX_COMMAND_BYTES)
            || page.path.as_deref().is_some_and(|p| {
                !p.starts_with('/')
                    || p.starts_with("//")
                    || p.contains('\\')
                    || p.chars().any(char::is_control)
            })
            || page.steps.iter().any(|step| match step {
                Step::Reload {} => false,
                Step::Restart {} => page.command.is_none(),
                Step::Visible { selector }
                | Step::Click { selector }
                | Step::Check { selector }
                | Step::Uncheck { selector } => bad(selector),
                Step::ExpectText { selector, value } | Step::Press { selector, value } => {
                    bad(selector) || bad(value)
                }
                Step::Fill { selector, value } | Step::Select { selector, value } => {
                    bad(selector) || value.contains('\0')
                }
            })
        {
            return Err(argument());
        }
        Ok(page)
    }
    fn request(&self, sandbox: &Sandbox) -> AppResult<Value> {
        let timeout = command_timeout(
            self.timeout_ms,
            sandbox.command_timeouts.map_or(360_000, |p| p.0),
        )?;
        let files = sandbox
            .files
            .iter()
            .filter(|(k, _)| k.starts_with("/project/"))
            .collect::<BTreeMap<_, _>>();
        let layout = sandbox
            .layout
            .iter()
            .filter(|(k, _)| k.starts_with("/project/"))
            .collect::<BTreeMap<_, _>>();
        let port = self.port.get();
        let command = self.command.clone().unwrap_or_else(|| {
            format!("exec /usr/bin/python3 -I -m http.server {port} --bind 127.0.0.1")
        });
        Ok(
            json!({"browserCheck":{"port":port,"path":self.path.as_deref().unwrap_or("/"),"steps":self.steps},
            "command":command,"files":files,"layout":layout,"timeoutMs":timeout,
            "project":true,"projectWritable":true,"capture":false,"verify":false,"external":false,
            "hostDrives":false,"writableDrives":false,"network":false}),
        )
    }
}

fn failed(status: &str, message: &str) -> Record {
    Record {
        result: json!({"status":status,"message":message,"verified":false}),
        ..Default::default()
    }
}

fn invalid_result() -> Record {
    failed(
        "result_failed",
        "浏览器结果或截图未完整返回，无法确认实测通过。",
    )
}

fn evidence(mut value: Value, steps: usize) -> Record {
    let shot = value.get_mut("screenshot").map(Value::take);
    if !value["message"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return invalid_result();
    }
    match value["status"].as_str() {
        Some(
            "environment_unavailable"
            | "browser_failed"
            | "service_failed"
            | "page_failed"
            | "timed_out"
            | "cancelled"
            | "result_failed"
            | "isolation_failed",
        ) => {
            value["verified"] = json!(false);
            return Record {
                result: value,
                ..Default::default()
            };
        }
        Some("passed")
            if value["stepsCompleted"] == steps
                && value["title"].is_string()
                && value["browserVersion"]
                    .as_str()
                    .is_some_and(|v| !v.trim().is_empty())
                && value["metrics"]["remainingTasks"] == 0
                && value["metrics"]["portClosed"] == true
                && value["metrics"]["oomKills"] == 0 => {}
        _ => return invalid_result(),
    }
    let Some(Value::String(encoded)) = shot else {
        return invalid_result();
    };
    let Ok(png) = decode(&encoded) else {
        return invalid_result();
    };
    if !png.starts_with(b"\x89PNG\r\n\x1a\n")
        || !png.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
        || !imagesize::blob_size(&png).is_ok_and(|size| (size.width, size.height) == (1280, 720))
        || image::load_from_memory_with_format(&png, image::ImageFormat::Png).is_err()
    {
        return invalid_result();
    }
    let hash = digest(&png);
    let path = format!("/work/browser-{hash}.png");
    value["screenshot"] = json!(path);
    value["screenshotSha256"] = json!(hash);
    value["verified"] = json!(true);
    Record {
        result: value,
        delta: BTreeMap::from([(path, Some(encoded))]),
        ..Default::default()
    }
}

pub(in crate::modules::ai) fn environment_failure(result: &Value) -> bool {
    result["verified"] == false
        && (matches!(
            result["status"].as_str(),
            Some("environment_unavailable" | "isolation_failed")
        ) || result["status"] == "browser_failed" && result["phase"] == "launch")
}

impl Sandbox {
    pub(super) fn remember_browser_environment(&mut self, result: &Value) {
        if result["scope"] == "isolated_project_copy" && result["reused"] != true {
            self.browser_diagnostic = environment_failure(result).then(|| result.clone());
        }
    }

    pub(in crate::modules::ai) async fn check_page(
        &mut self,
        scope: &Scope<'_>,
        id: &str,
        args: Value,
        review: Option<&crate::modules::ai::team::PageReview>,
    ) -> AppResult<Value> {
        if id.trim().is_empty() {
            return Err(argument());
        }
        let project = scope.project.ok_or_else(argument)?;
        let page = Page::parse(&args, project.writable_mount("project"))?;
        if let Some(review) = review {
            review.check_request(&args)?;
        }
        scope.store.verify_owner(true).await?;
        self.initialize(scope).await?;
        if let Some(review) = review
            && (review.files.is_empty() || review.files.iter().any(|(path, hash)| {
                !matches!(self.baseline.get(path), Some(Entry::File(found)) if found == hash)
            }))
        {
            return Err(AppErrorDto::new("ai.team_review_changed", "交接文件已变化或不在当前快照中，无法确认原版本的浏览器结果。"));
        }
        let frame = page.request(self)?;
        let key = mutation_key(id);
        if let Some((data, failed)) = scope
            .store
            .begin_operation(
                &key,
                "sandbox.change",
                &mutation_intent("web_preview", &args),
            )
            .await?
        {
            if failed {
                return Err(AppErrorDto::new("ai.browser_check_failed", data));
            }
            return Ok(serde_json::from_str::<Record>(&data)
                .map_err(|_| invalid())?
                .result);
        }
        if !page.recheck_environment
            && let Some(diagnostic) = &self.browser_diagnostic
        {
            let mut result = diagnostic.clone();
            result["reused"] = json!(true);
            result["executed"] = json!(false);
            return Ok(work_blocks::finish(
                scope,
                &key,
                Record {
                    result,
                    ..Default::default()
                },
            )
            .await?
            .result);
        }
        let project_basis = project_basis(&self.files)?;
        let command_hash = page.command.as_deref().map(|s| digest(s.as_bytes()));
        let mut shell = TaskShell::default();
        let response = tokio::select! {
            biased;
            _=scope.cancellation.cancelled()=>{
                shell.close().await?;
                return Err(AppErrorDto::new("ai.cancelled","浏览器检查已取消"));
            }
            out=shell.read_only::<Value>(frame,scope.cancellation)=>out,
        };
        let mut record = match response {
            Ok(result) => {
                projects::blocking(scope.slots.clone(), move || {
                    Ok(evidence(result, page.steps.len()))
                })
                .await?
            }
            Err(e)
                if matches!(
                    e.code.as_str(),
                    "ai.agent_cleanup_failed" | "ai.agent_cleanup_timeout" | "ai.cancelled"
                ) =>
            {
                return Err(e);
            }
            Err(e) if e.code == "ai.browser_relay_failed" => failed("isolation_failed", &e.message),
            Err(e) if e.code == "ai.browser_result_failed" => invalid_result(),
            Err(e) if e.code == "ai.task_shell_timeout" => failed("timed_out", &e.message),
            Err(e) if e.code == "ai.task_shell_unavailable" => failed(
                "environment_unavailable",
                "WSL 浏览器检查服务不可用，尚未核验页面。",
            ),
            Err(e) => return Err(e),
        };
        if let Some(review) = review {
            record.result["reviewBasis"] = json!(review.basis);
        }
        record.result["projectBasis"] = json!(project_basis);
        if let Some(hash) = command_hash {
            record.result["commandSha256"] = json!(hash);
        }
        record.result["partial"] = json!(self.partial);
        record.result["staging"] = json!(self.is_staging());
        record.result["scope"] = json!("isolated_project_copy");
        if record.delta.keys().any(|p| {
            self.files
                .get(p)
                .is_some_and(|stored| record.delta[p].as_ref() != Some(stored))
        }) {
            record = failed(
                "result_failed",
                "临时截图路径已被其他文件占用，没有覆盖原文件。",
            );
        }
        let record = work_blocks::finish(scope, &key, record).await?;
        self.apply(&record);
        Ok(record.result)
    }
}

#[cfg(test)]
mod tests;
