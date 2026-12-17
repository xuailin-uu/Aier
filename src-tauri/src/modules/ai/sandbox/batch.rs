//! One immutable view per batch. Only the window of admitted paths owns buffers.
use super::*;
#[cfg(test)]
#[path = "parallel_probe.rs"]
mod probe;
use crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES;
use futures::{StreamExt, stream};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    path: String,
    literal: Option<String>,
}

const RESULT_SPACE: usize = MAX_TOOL_RESULT_BYTES - 256;
type Queries = Vec<(usize, Option<String>)>;

struct Entry {
    index: usize,
    value: Value,
    bytes: usize,
}

// Do both UTF-8 validation and literal matching on the same blocking worker that
// owns the file. An admitted path holds at most one copy of its decoded text.
fn evaluate(queries: Queries, data: AppResult<Vec<u8>>, stop: &CancellationToken) -> Vec<Entry> {
    let (mut text, error) = match data {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => (Some(text), None),
            Err(_) => (None, Some("ai.project_binary_file".to_owned())),
        },
        Err(error) => (None, Some(error.code)),
    };
    let mut seen = BTreeMap::new();
    let mut items = Vec::new();
    let mut bytes_left = RESULT_SPACE;
    let last_literal = queries.iter().rposition(|(_, literal)| literal.is_some());
    for (position, (index, literal)) in queries.into_iter().enumerate() {
        if stop.is_cancelled() {
            break;
        }
        let value = if let Some(first) = seen.get(&literal) {
            json!({"index":index,"sameAs":first})
        } else {
            seen.insert(literal.clone(), index);
            if let Some(code) = &error {
                json!({"index":index,"error":code})
            } else if let Some(needle) = literal {
                if needle.is_empty() {
                    json!({"index":index,"error":"ai.agent_tool_arguments_invalid"})
                } else {
                    let mut hits = Vec::new();
                    for (line, content) in text.as_deref().unwrap_or_default().lines().enumerate() {
                        if line % 1024 == 0 && stop.is_cancelled() {
                            return Vec::new();
                        }
                        if content.contains(&needle) {
                            hits.push(Value::from(line + 1));
                        }
                    }
                    let mut item = json!({"index":index});
                    item["matches"] = Value::Array(hits);
                    item
                }
            } else {
                let body = if last_literal.is_some_and(|i| i > position) {
                    text.clone()
                } else {
                    text.take()
                };
                let mut item = json!({"index":index});
                item["text"] = Value::String(body.unwrap_or_default());
                item
            }
        };
        let bytes = value.to_string().len() + 1;
        items.push(Entry {
            index,
            value,
            bytes,
        });
        let Some(left) = bytes_left.checked_sub(bytes) else {
            break;
        };
        bytes_left = left;
    }
    items
}

impl Sandbox {
    pub(in crate::modules::ai) async fn batch(
        self,
        scope: &Scope<'_>,
        arguments: Value,
        width: usize,
    ) -> AppResult<Value> {
        self.batch_with_workers(
            scope,
            arguments,
            width,
            file_workers::FileWorkers::new(&scope.slots),
        )
        .await
    }

    async fn batch_with_workers(
        mut self,
        scope: &Scope<'_>,
        arguments: Value,
        width: usize,
        workers: file_workers::FileWorkers<'_>,
    ) -> AppResult<Value> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Request {
            items: Vec<Query>,
        }
        let Request { items } = serde_json::from_value(arguments).map_err(|_| invalid())?;
        if items.is_empty() || width == 0 {
            return Err(invalid());
        }
        let mut groups = BTreeMap::<String, Queries>::new();
        for (index, item) in items.into_iter().enumerate() {
            groups
                .entry(item.path)
                .or_default()
                .push((index, item.literal));
        }
        let partial_view = self.partial;
        let stop = scope.cancellation.child_token();
        let jobs = stream::iter(groups)
            .take_while(|_| std::future::ready(!stop.is_cancelled()))
            .map(|(path, queries)| {
                let stop = stop.clone();
                let cached = self.files.remove(&path);
                async move {
                    #[cfg(test)]
                    let _in_flight = probe::IN_FLIGHT.enter();
                    let downloaded = if let Some(key) = path.strip_prefix("/downloads/") {
                        Some(scope.store.download_bytes(key, MAX_TASK_FILE_BYTES).await)
                    } else {
                        None
                    };
                    let project = scope.project.cloned();
                    workers
                        .run(stop.clone(), move || {
                            #[cfg(test)]
                            let _working = probe::WORKING.enter();
                            let data = downloaded.unwrap_or_else(|| {
                                let (mount, name) = path_scope(&path)?;
                                if let Some(data) = cached {
                                    decode(&data)
                                } else if partial_view && mount != "work" {
                                    project
                                        .ok_or_else(invalid)?
                                        .target_bytes(mount, name, MAX_TASK_FILE_BYTES as u64)?
                                        .ok_or_else(|| {
                                            AppErrorDto::new(
                                                "ai.project_file_not_found",
                                                "目标文件不可用",
                                            )
                                        })
                                } else {
                                    Err(AppErrorDto::new("ai.project_file_not_found", "文件未找到"))
                                }
                            });
                            Ok(evaluate(queries, data, &stop))
                        })
                        .await
                }
            })
            .buffer_unordered(width);
        tokio::pin!(jobs);
        let mut results = Vec::new();
        let mut left = RESULT_SPACE;
        let mut partial = false;
        let mut failed = None;
        // After reaching the frame budget, stop admission and drain workers
        // before releasing the read barrier to the next writer.
        while let Some(group) = jobs.next().await {
            if stop.is_cancelled() {
                continue;
            }
            let entries = match group {
                Ok(items) => items,
                Err(error) => {
                    failed = Some(error);
                    stop.cancel();
                    continue;
                }
            };
            for Entry {
                index,
                value,
                bytes,
            } in entries
            {
                if bytes > left {
                    partial = true;
                    if results.is_empty() {
                        results.push(json!({"index":index,"error":"ai.agent_tool_result_too_large","use":"read_file"}));
                    }
                    stop.cancel();
                    break;
                }
                left -= bytes;
                results.push(value);
            }
        }
        if scope.cancellation.is_cancelled() {
            return Err(AppErrorDto::new("ai.cancelled", "任务已取消"));
        }
        if let Some(error) = failed {
            return Err(error);
        }
        results.sort_unstable_by_key(|v| v["index"].as_u64());
        let mut reply = json!({"partial":partial,"resume":if partial {Some("Resubmit unreturned indices only")}else{None}});
        reply["items"] = Value::Array(results);
        Ok(reply)
    }
}

#[cfg(test)]
impl Sandbox {
    pub(in crate::modules::ai) async fn check_batch(scope: &Scope<'_>) {
        let mut view = Self::default();
        let mut items = Vec::new();
        for n in 0..96 {
            let path = format!("/work/file{n}.txt");
            view.files
                .insert(path.clone(), STANDARD.encode(format!("文本{n}\nneedle")));
            items.push(json!({"path":path,"literal":if n%2==0 {"needle"}else{"absent"}}));
        }
        items.extend([
            json!({"path":"/work/file0.txt","literal":"needle"}),
            json!({"path":"/work/../secret"}),
            json!({"path":"/work/missing"}),
            json!({"path":"/work/file0.txt"}),
        ]);
        let before = scope.slots.available_permits();
        let result = view.batch(scope, json!({"items":items}), 2).await.unwrap();
        assert_eq!(result["partial"], false);
        assert_eq!(result["items"].as_array().unwrap().len(), 100);
        for (n, item) in result["items"].as_array().unwrap().iter().enumerate() {
            assert_eq!(item["index"], n);
            match n {
                96 => assert_eq!(item["sameAs"], 0),
                97 | 98 => assert!(item["error"].is_string()),
                99 => assert_eq!(item["text"], "文本0\nneedle"),
                _ => assert_eq!(
                    item["matches"],
                    if n % 2 == 0 { json!([2]) } else { json!([]) }
                ),
            }
        }
        assert_eq!(before, scope.slots.available_permits());
    }
}
