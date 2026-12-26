use std::collections::HashMap;

use serde_json::Value;

use super::AiUsageToolRankItem;

#[derive(Default)]
pub(super) struct Rankings {
    core: HashMap<String, AiUsageToolRankItem>,
    mcp: HashMap<String, AiUsageToolRankItem>,
    skills: HashMap<String, AiUsageToolRankItem>,
}

fn core_name(name: &str) -> Option<&'static str> {
    // Same public families as agent-runtime/src/core-tools.ts. Never rank journal keys.
    Some(match name {
        "read" | "read_file" | "read_project_file" | "extract_archive" => "read",
        "search" | "ls" | "glob" | "grep" | "list_project_files" | "search_files" => "search",
        "write" | "write_file" | "create_file" => "write",
        "edit" | "edit_file" | "apply_patch" => "edit",
        "bash" | "execute" | "run_script" | "exec_command" | "run_command" => "bash",
        "task" | "background_task" => "task",
        "plan" | "write_todos" => "plan",
        "ask_user" | "ask_user_question" => "ask_user",
        "project" | "project_git" | "project_edit" | "web_preview" => "project",
        "capability" | "create_scheduled_task" => "capability",
        "search_web" | "web_search" | "web_search_call" => "web_search",
        "image_generation" => "image_generation",
        _ => return None,
    })
}

fn arguments(call: &Value) -> Value {
    match &call["arguments"] {
        Value::String(s) => serde_json::from_str(s).unwrap_or_default(),
        value => value.clone(),
    }
}

fn mcp_name(call: &Value, name: &str) -> Option<String> {
    let tool = &call["mcpTool"];
    if let (Some(service), Some(tool)) = (tool["serviceName"].as_str(), tool["toolName"].as_str()) {
        return Some(format!("{service} / {tool}"));
    }
    let args;
    let target = match name {
        "selected_mcp" | "mcp" => {
            args = arguments(call);
            if name == "mcp" && args["op"] != "call" {
                return None;
            }
            args["request"]["target"]
                .as_str()
                .or_else(|| args["id"].as_str())?
        }
        n if n.starts_with("mcp__") || n.starts_with("mcp:") => n,
        _ => return None,
    };
    Some(
        target
            .trim_start_matches("mcp__")
            .trim_start_matches("mcp:")
            .replace("__", " / ")
            .replace(':', " / "),
    )
}

fn increment(map: &mut HashMap<String, AiUsageToolRankItem>, name: &str, failed: Option<bool>) {
    let entry = map
        .entry(name.to_owned())
        .or_insert_with(|| AiUsageToolRankItem {
            tool_name: name.to_owned(),
            calls: 0,
            completed: 0,
            failed: 0,
        });
    entry.calls += 1;
    match failed {
        Some(true) => entry.failed += 1,
        Some(false) => entry.completed += 1,
        None => {}
    }
}

impl Rankings {
    pub(super) fn activation(&mut self, id: &str, failed: Option<bool>) {
        if !id.is_empty() {
            increment(&mut self.skills, id, failed);
        }
    }

    pub(super) fn record(&mut self, call: &Value, failed: Option<bool>, has_activation: bool) {
        let Some(name) = call["name"].as_str().or_else(|| call["toolName"].as_str()) else {
            return;
        };
        if let Some(tool) = mcp_name(call, name) {
            increment(&mut self.mcp, &tool, failed);
        } else if matches!(name, "skills" | "skill" | "skills.activate") && !has_activation {
            let args = arguments(call);
            let req = args.get("request").unwrap_or(&args);
            if (req["action"] == "activate" || req["op"] == "activate" || name == "skills.activate")
                && let Some(id) = req["id"].as_str().or_else(|| req["skillId"].as_str())
            {
                self.activation(id, failed);
            }
        } else if let Some(core) = core_name(name) {
            increment(&mut self.core, core, failed);
        }
    }

    pub(super) fn finish(self) -> [Vec<AiUsageToolRankItem>; 3] {
        [self.core, self.mcp, self.skills].map(|items| {
            let mut rows: Vec<_> = items.into_values().collect();
            rows.sort_by(|a, b| {
                b.calls
                    .cmp(&a.calls)
                    .then_with(|| a.tool_name.cmp(&b.tool_name))
            });
            rows
        })
    }
}
