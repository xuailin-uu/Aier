use super::*;
use crate::{
    error::AppResult,
    modules::api_collections::{
        body::*, configuration::*, domain::error, http_service::RunContext,
        protocol::CollectionHttpMethod,
    },
};
use reqwest::{
    Url,
    header::{HeaderMap, HeaderName, HeaderValue},
};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Parameter {
    key: String,
    value: String,
    #[serde(default)]
    secret: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Header {
    name: String,
    value: String,
    #[serde(default)]
    secret: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Body {
    kind: CollectionBodyKind,
    text: String,
    form_data: Vec<Parameter>,
    file: Option<CollectionBodyFile>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    schema_version: u8,
    method: CollectionHttpMethod,
    url: String,
    parameters: Vec<Parameter>,
    headers: Vec<Header>,
    body: Body,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Payload {
    schema_version: u8,
    request: Request,
    scripts: Vec<String>,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Changes {
    schema_version: Option<u8>,
    method: Option<CollectionHttpMethod>,
    url: Option<String>,
    parameters: Option<Vec<Parameter>>,
    headers: Option<Vec<Header>>,
    body: Option<Body>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Failure {
    kind: String,
    scope_index: Option<usize>,
    line: Option<u32>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Result {
    schema_version: u8,
    changes: Option<Changes>,
    error: Option<Failure>,
}

fn invalid() -> crate::error::AppErrorDto {
    error(
        "script_result_invalid",
        "Python 返回的请求字段无效，请检查脚本模板与数据上限",
    )
}
fn row(key: &str, value: &str) -> AppResult<()> {
    if key.is_empty()
        || key.len() > 256
        || key.contains(['\0', '\r', '\n'])
        || value.len() > MAX_VALUE_BYTES
        || value.contains('\0')
    {
        return Err(invalid());
    }
    Ok(())
}

/// Runs only the resolved enabled chain. This DTO never includes a file path,
/// executable path, settings mutation, database access or a new file capability.
#[allow(clippy::too_many_arguments)]
pub(in crate::modules::api_collections) async fn apply(
    request: &super::super::http_domain::StartCollectionHttpRequest,
    scripts: &[(CollectionConfigSource, String)],
    context: &Arc<RunContext>,
    url: &mut Url,
    parameters: &mut Vec<(String, String, bool)>,
    headers: &mut HeaderMap,
    http: &mut StoredHttpConfiguration,
    sensitive: &mut HashSet<String>,
) -> AppResult<()> {
    let scripts: Vec<_> = scripts
        .iter()
        .filter(|(_, code)| !code.trim().is_empty())
        .map(|(_, code)| code.clone())
        .collect();
    if scripts.is_empty() {
        return Ok(());
    }
    let mut base = url.clone();
    base.set_query(None);
    let initial = Request {
        schema_version: 1,
        method: request.method,
        url: base.to_string(),
        parameters: parameters
            .iter()
            .map(|(key, value, secret)| Parameter {
                key: key.clone(),
                value: value.clone(),
                secret: *secret,
            })
            .collect(),
        headers: headers
            .iter()
            .map(|(name, value)| Header {
                name: name.to_string(),
                value: value.to_str().unwrap_or_default().into(),
                secret: value.is_sensitive(),
            })
            .collect(),
        body: Body {
            kind: http.body.kind,
            text: http
                .body
                .text
                .selected(http.body.kind)
                .unwrap_or_default()
                .into(),
            form_data: http
                .body
                .form_data
                .iter()
                .filter(|row| row.enabled)
                .map(|row| Parameter {
                    key: row.key.clone(),
                    value: row.value.clone(),
                    secret: row.secret,
                })
                .collect(),
            file: http.body.file.as_ref().map(|file| file.selection.clone()),
        },
    };
    for pair in initial
        .parameters
        .iter()
        .chain(initial.body.form_data.iter())
    {
        if (pair.secret || sensitive_key(&pair.key)) && !pair.value.is_empty() {
            sensitive.insert(pair.value.clone());
        }
    }
    let payload = Payload {
        schema_version: 1,
        request: initial.clone(),
        scripts,
    };
    let input = context
        .blocking(move || {
            let encoded =
                super::super::body::encode_bounded(&payload, 2 * 1024 * 1024).map_err(|_| {
                    error(
                        "script_context_limit",
                        "Python 请求上下文和脚本合计超过 2 MiB",
                    )
                })?;
            let mut input = encoded.to_vec();
            input.push(b'\n');
            Ok(input)
        })
        .await?;
    let output = context
        .service
        .run_script_code(request, context, input)
        .await?;
    let parsed = if output.success {
        serde_json::from_slice::<Result>(&output.stdout)
            .map_err(|_| error("script_protocol_invalid", "Python 结果管道缺少有效响应"))
    } else {
        Err(error("script_process_failed", "Python 进程异常退出"))
    };
    let applied = (|| {
        let result = parsed?;
        if result.schema_version != 1 || result.changes.is_some() == result.error.is_some() {
            return Err(invalid());
        }
        if let Some(failure) = result.error {
            let (code, message) = match failure.kind.as_str() {
                "syntax" => ("script_syntax", "Python 脚本语法错误"),
                "hook_missing" => (
                    "script_hook_missing",
                    "Python 脚本缺少 before_request(request) 函数",
                ),
                "result_invalid" => ("script_result_invalid", "Python 脚本必须返回完整请求对象"),
                "cancelled" => ("python_cancelled", "Python 执行已取消"),
                "output_limit" => ("python_output_limit", "Python 输出超过 256 KiB 上限"),
                _ => ("script_exception", "Python 脚本运行异常"),
            };
            let scope = failure
                .scope_index
                .filter(|index| *index < 32)
                .map(|index| {
                    format!(
                        "（第 {} 层{}）",
                        index + 1,
                        failure
                            .line
                            .filter(|line| *line <= 262144)
                            .map(|line| format!("，第 {line} 行"))
                            .unwrap_or_default()
                    )
                })
                .unwrap_or_default();
            return Err(error(code, &format!("{message}{scope}")));
        }
        let changes = result.changes.ok_or_else(invalid)?;
        if changes.schema_version.is_some_and(|version| version != 1)
            || changes
                .method
                .is_some_and(|method| method != request.method)
        {
            return Err(error(
                "script_readonly_field",
                "脚本不能更改请求方法或上下文版本",
            ));
        }
        let mut changed = initial.clone();
        if let Some(value) = changes.url {
            changed.url = value;
        }
        if let Some(value) = changes.parameters {
            changed.parameters = value;
        }
        if let Some(value) = changes.headers {
            changed.headers = value;
        }
        if let Some(value) = changes.body {
            changed.body = value;
        }
        let mut target = super::super::protocol::validate_target(&changed.url, false)?;
        if changed.parameters.len() > MAX_EFFECTIVE_ROWS
            || changed.headers.len() > super::super::http_domain::MAX_HTTP_HEADERS
            || changed.body.form_data.len() > MAX_CONFIG_ROWS
        {
            return Err(invalid());
        }
        let mut pairs = Vec::new();
        for pair in changed.parameters {
            row(&pair.key, &pair.value)?;
            let secret = pair.secret || sensitive_key(&pair.key);
            if secret && !pair.value.is_empty() {
                sensitive.insert(pair.value.clone());
            }
            pairs.push((pair.key, pair.value, secret));
        }
        let query: Vec<_> = target
            .query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        for (key, value) in &query {
            row(key, value)?;
        }
        pairs.retain(|(key, _, _)| !query.iter().any(|(name, _)| name == key));
        pairs.extend(query.into_iter().map(|(key, value)| {
            let secret = sensitive_key(&key);
            if secret && !value.is_empty() {
                sensitive.insert(value.clone());
            }
            (key, value, secret)
        }));
        target.set_query(None);
        let mut mapped = HeaderMap::new();
        for header in changed.headers {
            row(&header.name, &header.value)?;
            if super::super::http_body::managed_header(&header.name) {
                return Err(error(
                    "managed_header",
                    "脚本不能设置 Host、长度、代理或升级字段",
                ));
            }
            let name = HeaderName::from_bytes(header.name.as_bytes()).map_err(|_| invalid())?;
            let mut value = HeaderValue::from_str(&header.value).map_err(|_| invalid())?;
            value.set_sensitive(header.secret || sensitive_key(&header.name));
            if value.is_sensitive() && !header.value.is_empty() {
                sensitive.insert(header.value);
            }
            mapped.append(name, value);
        }
        if changed.body.file != initial.body.file {
            return Err(error(
                "script_file_scope",
                "脚本只能读取已选择文件的名称和大小，不能改变文件引用",
            ));
        }
        let mut body = http.body.clone();
        body.kind = changed.body.kind;
        match body.kind {
            CollectionBodyKind::Json => body.text.json = changed.body.text,
            CollectionBodyKind::Text => body.text.text = changed.body.text,
            CollectionBodyKind::Raw => body.text.raw = changed.body.text,
            CollectionBodyKind::Xml => body.text.xml = changed.body.text,
            _ => {
                if !changed.body.text.is_empty() {
                    return Err(invalid());
                }
            }
        }
        body.form_data = changed
            .body
            .form_data
            .into_iter()
            .map(|pair| {
                row(&pair.key, &pair.value)?;
                let secret = pair.secret || sensitive_key(&pair.key);
                if secret && !pair.value.is_empty() {
                    sensitive.insert(pair.value.clone());
                }
                Ok(StoredKeyValue {
                    id: uuid::Uuid::new_v4().to_string(),
                    enabled: true,
                    key: pair.key,
                    value: pair.value,
                    secret,
                })
            })
            .collect::<AppResult<_>>()?;
        let mut candidate = http.clone();
        candidate.body = body;
        candidate.validate()?;
        *http = candidate;
        *headers = mapped;
        *parameters = pairs;
        *url = target;
        Ok(())
    })();
    // Diagnostics never enter application logs or the metadata Channel. Preserve
    // the pre-script credentials too, even when a script removes their fields.
    let patterns = sensitive.clone();
    let matcher = context
        .blocking(move || super::super::http_transport::build_redactor(patterns))
        .await?;
    let (bytes, _, more) =
        super::super::http_transport::redact(&output.stderr, matcher.as_ref(), 64 * 1024);
    let mut diagnostic = String::from_utf8_lossy(&bytes).into_owned();
    if more {
        diagnostic.push_str("\n[脚本输出已截断]");
    }
    if !diagnostic.is_empty() {
        *context.script_output.lock() = Some(diagnostic);
    }
    applied
}
