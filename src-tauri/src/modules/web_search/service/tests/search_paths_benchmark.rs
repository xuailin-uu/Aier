use super::*;
use futures::{StreamExt, TryStreamExt, stream};
use rmcp::{ServiceExt, model::CallToolRequestParams, transport::StreamableHttpClientTransport};
use std::collections::BTreeSet;

const QUERIES: [&str; 4] = ["one", "two", "three", "four"];
const UPSTREAM: Duration = Duration::from_millis(25);

fn sources(query: &str) -> Vec<Value> {
    ["a", "b"]
        .into_iter()
        .map(|source| {
            json!({
                "url": format!("https://example.com/{query}/{source}"),
                "title": format!("{query} {source}"),
                "content": "Fixture excerpt",
            })
        })
        .collect()
}

fn article(url: &str) -> String {
    format!("Full article for {url}")
}

async fn serve(listener: TcpListener) {
    let mut clients = JoinSet::new();
    loop {
        tokio::select! {
            Ok((mut socket, _)) = listener.accept() => {
                clients.spawn(async move {
                    let request = read_http_request(&mut socket).await;
                    let Some((head, body)) = request.split_once("\r\n\r\n") else { return };
                    let payload = serde_json::from_str::<Value>(body).unwrap_or_default();
                    let path = head.split_whitespace().nth(1).unwrap_or_default();
                    let (status, response) = match path {
                        "/search" => {
                            tokio::time::sleep(UPSTREAM).await;
                            ("200 OK", json!({"results":sources(payload["query"].as_str().unwrap())}))
                        }
                        "/scrape" => {
                            tokio::time::sleep(UPSTREAM).await;
                            ("200 OK", json!({"success":true,"data":{
                                "markdown":article(payload["url"].as_str().unwrap()),
                            }}))
                        }
                        "/mcp" if payload["method"] == "initialize" => ("200 OK", json!({
                            "jsonrpc":"2.0", "id":payload["id"], "result":{
                                "protocolVersion":payload["params"]["protocolVersion"],
                                "serverInfo":{"name":"search-fixture","version":"1.0.0"},
                                "capabilities":{"tools":{}},
                            },
                        })),
                        "/mcp" if payload["method"] == "tools/call" => {
                            tokio::time::sleep(UPSTREAM * 2).await;
                            let query = payload["params"]["arguments"]["query"].as_str().unwrap();
                            let rows: Vec<_> = sources(query).into_iter().map(|row| {
                                let url = row["url"].as_str().unwrap();
                                json!({"url":url,"content":article(url)})
                            }).collect();
                            ("200 OK", json!({"jsonrpc":"2.0","id":payload["id"],"result":{
                                "content":[], "structuredContent":{"sources":rows},
                            }}))
                        }
                        "/mcp" => ("202 Accepted", Value::Null),
                        _ => ("404 Not Found", Value::Null),
                    };
                    let bytes = if response.is_null() { Vec::new() } else { response.to_string().into_bytes() };
                    let headers = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bytes.len(),
                    );
                    if socket.write_all(headers.as_bytes()).await.is_ok() {
                        let _ = socket.write_all(&bytes).await;
                    }
                });
            }
            Some(result) = clients.join_next(), if !clients.is_empty() => result.unwrap(),
        }
    }
}

async fn configured_search(base: &str) -> (tempfile::TempDir, WebSearchService) {
    use crate::modules::web_search::domain::WebSearchApiKeyChange;
    let (directory, mut service) = service_with_endpoint(&format!("{base}/search")).await;
    service.endpoints.firecrawl = format!("{base}/scrape");
    let provider = WebSearchProviderKind::Tavily;
    service
        .update_provider(UpdateWebSearchProviderRequest {
            provider,
            enabled: false,
            api_key_change: WebSearchApiKeyChange::Replace {
                value: "fixture-key".into(),
            },
        })
        .await
        .unwrap();
    service
        .test_provider(TestWebSearchProviderRequest {
            provider,
            api_key: None,
        })
        .await
        .unwrap();
    service
        .update_provider(UpdateWebSearchProviderRequest {
            provider,
            enabled: true,
            api_key_change: WebSearchApiKeyChange::Unchanged,
        })
        .await
        .unwrap();
    service
        .update_preferences(UpdateWebSearchPreferencesRequest {
            default_provider: Some(provider),
            result_limit: 20,
            search_timeout_ms: 10_000,
        })
        .await
        .unwrap();
    for enabled in [false, true] {
        service
            .update_firecrawl(UpdateFirecrawlConfigRequest {
                enabled,
                concurrency: 5,
                scrape_timeout_ms: 10_000,
                max_sources_for_llm: 6,
                api_key_change: if enabled {
                    WebSearchApiKeyChange::Unchanged
                } else {
                    WebSearchApiKeyChange::Replace {
                        value: "fixture-key".into(),
                    }
                },
            })
            .await
            .unwrap();
        if !enabled {
            service.test_firecrawl(None).await.unwrap();
        }
    }
    (directory, service)
}

const PARALLEL_SCRIPT: &str = r#"
import json
import sys
from concurrent.futures import ThreadPoolExecutor
from urllib.request import Request, urlopen

def post(path, payload):
    req = Request(sys.argv[1] + path, json.dumps(payload).encode(),
                  {"content-type": "application/json"})
    with urlopen(req, timeout=5) as response:
        return json.load(response)

with ThreadPoolExecutor(max_workers=2) as pool:
    found = list(pool.map(lambda q: post("/search", {"query": q})["results"], sys.argv[2:]))
    urls = [row["url"] for result in found for row in result]
with ThreadPoolExecutor(max_workers=5) as pool:
    articles = list(pool.map(lambda u: post("/scrape", {"url": u})["data"]["markdown"], urls))
print(json.dumps(list(zip(urls, articles))))
"#;

#[tokio::test]
#[ignore = "loopback comparison requires Python 3 and prints timing samples"]
async fn compare_agent_search_paths() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(serve(listener));
    let (_directory, service) = configured_search(&base).await;
    let uri: Arc<str> = format!("{base}/mcp").into();
    let mcp = ().serve(StreamableHttpClientTransport::from_uri(uri)).await.unwrap();
    let expected: BTreeSet<_> = QUERIES
        .into_iter()
        .flat_map(sources)
        .map(|row| row["url"].as_str().unwrap().to_owned())
        .collect();

    for round in 0..3 {
        for index in 0..3 {
            let lane = (index + round) % 3;
            let started = Instant::now();
            let rows: Vec<(String, String)> = match lane {
                0 => {
                    let result = tokio::process::Command::new("python3")
                        .args(["-c", PARALLEL_SCRIPT, &base])
                        .args(QUERIES)
                        .kill_on_drop(true)
                        .output()
                        .await
                        .unwrap();
                    assert!(
                        result.status.success(),
                        "{}",
                        String::from_utf8_lossy(&result.stderr)
                    );
                    serde_json::from_slice(&result.stdout).unwrap()
                }
                1 => {
                    let mut rows = Vec::new();
                    // One selected MCP service owns one serialized tools/call channel.
                    for query in QUERIES {
                        let args = serde_json::from_value(json!({"query":query})).unwrap();
                        let response = mcp
                            .peer()
                            .call_tool(CallToolRequestParams::new("search").with_arguments(args))
                            .await
                            .unwrap();
                        let data = response.structured_content.unwrap();
                        rows.extend(data["sources"].as_array().unwrap().iter().map(|row| {
                            (
                                row["url"].as_str().unwrap().to_owned(),
                                row["content"].as_str().unwrap().to_owned(),
                            )
                        }));
                    }
                    rows
                }
                _ => {
                    let outputs: Vec<WebSearchOutput> = stream::iter(QUERIES)
                        .map(|q| service.search_with_sources(q))
                        .buffer_unordered(MAX_ACTIVE_SEARCHES)
                        .try_collect()
                        .await
                        .unwrap();
                    outputs
                        .into_iter()
                        .flat_map(|output| output.sources.into_iter())
                        .filter(|source| source.parse_status == WebSourceParseStatus::Success)
                        .map(|source| (source.result.url, source.content))
                        .collect()
                }
            };
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(rows.len(), expected.len());
            assert_eq!(
                rows.iter()
                    .map(|(url, _)| url.clone())
                    .collect::<BTreeSet<_>>(),
                expected
            );
            assert!(rows.iter().all(|(url, body)| body == &article(url)));
            println!(
                "SEARCH_BENCH lane={} round={} ms={elapsed:.3} queries={} full={}",
                ["script", "mcp", "configured"][lane],
                round + 1,
                QUERIES.len(),
                rows.len()
            );
        }
    }

    mcp.cancel().await.unwrap();
    assert_eq!(
        service.search_slots.available_permits(),
        MAX_ACTIVE_SEARCHES
    );
    assert_eq!(service.scrape_slots.available_permits(), MAX_ACTIVE_SCRAPES);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
}
