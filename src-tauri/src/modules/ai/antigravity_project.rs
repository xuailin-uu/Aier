use super::native::Grant;
use super::*;

// Query the catalog/generation host before optional environments: a Daily
// rejection says nothing about access to production. Never retry a denial.
const ENDPOINTS: [&str; 3] = [
    "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist",
    "https://daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist",
    "https://daily-cloudcode-pa.sandbox.googleapis.com/v1internal:loadCodeAssist",
];

fn denied(url: &str, data: &Value, missing: bool) -> AppErrorDto {
    let endpoint = if url == ENDPOINTS[0] {
        "正式端点"
    } else if url == ENDPOINTS[1] {
        "Daily"
    } else {
        "Sandbox"
    };
    // Never echo upstream messages, metadata, identifiers or links to the WebView.
    let hint = data["error"]["details"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|detail| match detail["reason"].as_str()? {
            "ACCESS_TOKEN_SCOPE_INSUFFICIENT" => Some("授权范围不足，请核对 OAuth 权限后重新授权"),
            "SERVICE_DISABLED" => Some("服务未启用，请联系客户端项目管理员"),
            "CONSUMER_INVALID" => Some("调用方项目无效，请核对 OAuth 客户端配置"),
            _ => None,
        })
        .unwrap_or("服务未提供可识别的拒绝原因");
    let prior = if missing { "此前查询未返回项目；" } else { "" };
    failure(&format!("Antigravity：{prior}{endpoint}拒绝项目查询（HTTP 403）。{hint}"))
}

impl Grant {
    pub(crate) fn needs_project(&self) -> bool {
        self.service == OAuthService::Antigravity
            && self.project.as_deref().is_none_or(|id| id.trim().is_empty())
    }

    pub(crate) async fn resolve_project(&mut self, client: &Client) -> AppResult<()> {
        if self.needs_project() {
            let token = self.token();
            self.project = Some(discover(client, token.as_str(), &ENDPOINTS).await?);
        }
        Ok(())
    }
}

fn parse_project(data: &Value) -> AppResult<Option<&str>> {
    if !data.is_object() || !data["error"].is_null() {
        return Err(failure("Antigravity 项目查询响应异常，请核对授权服务"));
    }
    let field = &data["cloudaicompanionProject"];
    if field.is_null() {
        return Ok(None);
    }
    let id = field
        .as_str()
        .or_else(|| field["id"].as_str())
        .ok_or_else(|| failure("无法解析 Antigravity 项目标识"))?
        .trim();
    Ok((!id.is_empty()).then_some(id))
}

async fn discover(client: &Client, access: &str, endpoints: &[&str]) -> AppResult<String> {
    let mut missing = false;
    for &url in endpoints {
        let Ok(response) = client
            .post(url)
            .timeout(MODEL_LIST_TIMEOUT)
            .bearer_auth(access)
            .json(&json!({"metadata":{"ideType":"ANTIGRAVITY"}}))
            .send()
            .await
        else {
            continue;
        };
        match response.status().as_u16() {
            200..=299 => {
                let data = bounded_json(response).await?;
                if let Some(id) = parse_project(&data)? {
                    return Ok(id.to_owned());
                }
                missing = true;
            }
            401 => return Err(failure("Antigravity 授权已失效，请重新登录")),
            403 => {
                let data = bounded_json(response).await.unwrap_or(Value::Null);
                return Err(denied(url, &data, missing));
            }
            429 => return Err(failure("Antigravity 项目查询限流，请稍后重试")),
            404 | 408 | 500..=599 => continue,
            _ => return Err(failure("Antigravity 项目请求被拒绝，请核对客户端配置")),
        }
    }
    Err(failure(if missing {
        "已授权，但 Google 未返回 Antigravity 项目。请检查服务开通状态和客户端权限，然后重新获取模型"
    } else {
        "已授权，但暂时无法连接 Antigravity 项目服务，请稍后重试"
    }))
}

#[cfg(test)]
mod tests {
    use super::super::tests::respond;
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn discovery_starts_on_model_host() {
        let base = OAuthService::Antigravity.api().0;
        assert_eq!(ENDPOINTS[0], format!("{base}:loadCodeAssist"));
    }

    #[test]
    fn denial_identifies_endpoint_without_echoing_upstream_data() {
        let data = json!({"error":{"message":"private", "details":[
            {"reason":"private"}, {"reason":"ACCESS_TOKEN_SCOPE_INSUFFICIENT"}
        ]}});
        let error = denied(ENDPOINTS[0], &data, false);
        assert!(error.message.contains("正式端点"));
        assert!(error.message.contains("授权范围不足"));
        assert!(!error.message.contains("private"));
        let error = denied(ENDPOINTS[1], &Value::Null, true);
        assert!(error.message.contains("此前查询未返回项目"));
        assert!(error.message.contains("Daily"));
        assert!(error.message.contains("HTTP 403"));
    }

    #[test]
    fn project_shapes() {
        for field in [Value::Null, json!("  "), json!({"id":""})] {
            let data = json!({"cloudaicompanionProject":field});
            assert_eq!(parse_project(&data).unwrap(), None);
        }
        let data = json!({"cloudaicompanionProject":"p"});
        assert_eq!(parse_project(&data).unwrap(), Some("p"));
        assert!(parse_project(&json!({"cloudaicompanionProject":{}})).is_err());
        assert!(parse_project(&json!({"error":{"code":403}})).is_err());
    }

    #[tokio::test]
    async fn missing_then_recovered_project_feeds_generation() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let urls = [format!("{base}/one"), format!("{base}/two")];
        let endpoints = [urls[0].as_str(), urls[1].as_str()];
        let client = oauth_client().unwrap();
        let server = async {
            let first = respond(&listener, "POST /one", "{}").await;
            assert!(first.contains("ANTIGRAVITY"));
            let reply = r#"{"cloudaicompanionProject":{"id":" p "}}"#;
            respond(&listener, "POST /two", reply).await;
        };
        let (result, ()) = tokio::join!(discover(&client, "fixture", &endpoints), server);
        let input = json!({"model":"m","messages":[{"role":"user","content":"hello"}]});
        let body = google_request(&input, &result.unwrap()).unwrap();
        assert_eq!(body["project"], "p");
        assert_eq!(body["userAgent"], "antigravity");
        assert_eq!(body["model"], "m");
    }
}
