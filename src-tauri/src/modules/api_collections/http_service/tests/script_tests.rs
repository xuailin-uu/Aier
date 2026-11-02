use super::*;
use crate::modules::api_collections::body::*;

fn script(configuration: &mut CollectionConfiguration, code: &str) {
    configuration.script = CollectionScript {
        enabled: true,
        code: code.into(),
    };
}

#[tokio::test]
async fn script_delta_preserves_large_unchanged_body_and_rejects_oversized_context_or_result() {
    let fixture = Fixture::with_python().await;
    let mut server = body_tests::BodyServer::new(b"ok".to_vec(), None).await;
    let mut request = fixture.request(&server.url).await;
    request.method = CollectionHttpMethod::Post;
    let mut http = CollectionHttpConfiguration::default();
    http.body.kind = CollectionBodyKind::Text;
    http.body.text.text = "x".repeat(300 * 1024);
    request.http = Some(http);
    script(
        &mut request.configuration,
        "def before_request(request):\n    print('输出中文')\n    return request",
    );
    let response = fixture.send(request.clone()).await;
    let wire = server.next().await;
    assert_eq!(wire.total, 300 * 1024);
    use sha2::Digest;
    assert_eq!(
        wire.hash,
        <[u8; 32]>::from(sha2::Sha256::digest(vec![b'x'; 300 * 1024]))
    );
    assert_eq!(response.script_output.unwrap().trim(), "输出中文");
    request.execution_id = uuid::Uuid::new_v4().to_string();
    script(
        &mut request.configuration,
        "def before_request(request):\n    request['body']['text']='y'*300000\n    return request",
    );
    fixture.service.start(request.clone()).await.unwrap();
    assert_eq!(
        fixture
            .finish(&request.execution_id)
            .await
            .error
            .unwrap()
            .code,
        "collection.python_output_limit"
    );
    request.execution_id = uuid::Uuid::new_v4().to_string();
    request.http.as_mut().unwrap().body.text.text = "x".repeat(MAX_BODY_BYTES);
    fixture.service.start(request.clone()).await.unwrap();
    assert_eq!(
        fixture
            .finish(&request.execution_id)
            .await
            .error
            .unwrap()
            .code,
        "collection.script_context_limit"
    );
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn scripts_apply_inherited_chain_once_before_derived_headers_and_redact_output() {
    let fixture = Fixture::with_python().await;
    let mut server = body_tests::BodyServer::new(b"ok".to_vec(), None).await;
    let mut config = CollectionConfiguration::defaults(CollectionNodeKind::Collection);
    script(
        &mut config,
        "def before_request(request):\n    request['parameters'].append({'key':'chain','value':'root'})\n    return request",
    );
    save(&fixture.repo, &fixture.root, config).await;
    let folder = create(
        &fixture.repo,
        Some(&fixture.root),
        CollectionNodeKind::Folder,
        "scripts",
    )
    .await;
    let mut config = CollectionConfiguration::defaults(CollectionNodeKind::Folder);
    script(
        &mut config,
        "def before_request(request):\n    request['parameters'][0]['value'] += '-folder'\n    return request",
    );
    save(&fixture.repo, &folder, config).await;
    let node = create(
        &fixture.repo,
        Some(&folder),
        CollectionNodeKind::Http,
        "leaf",
    )
    .await;
    let mut request = fixture.request(&server.url).await;
    request.node_id = node.id;
    request.expected_revision = node.revision;
    request.method = CollectionHttpMethod::Post;
    auth(
        &fixture.repo,
        &request.node_id,
        &mut request.configuration,
        CollectionAuthType::Bearer,
        "runner-private-token",
    )
    .await;
    script(
        &mut request.configuration,
        "import os\ndef before_request(request):\n    print(request['headers'][0]['value'])\n    os.write(1,b'fd-output\\n')\n    request['parameters'][0]['value'] += '-leaf'\n    request['url'] += '/script?extra=中文'\n    request['headers'].append({'name':'X-Script','value':'yes'})\n    request['body']={'kind':'json','text':'{\"script\":\"中文\"}','formData':[],'file':None}\n    return request",
    );
    let response = fixture.send(request).await;
    let wire = server.next().await;
    let head = &wire.head;
    assert!(
        head.contains("chain=root-folder-leaf") && head.contains("extra=%E4%B8%AD%E6%96%87"),
        "{head}"
    );
    assert!(head.to_lowercase().contains("x-script: yes"));
    assert!(head.contains("Bearer runner-private-token"));
    assert_eq!(wire.body, "{\"script\":\"中文\"}".as_bytes());
    assert!(
        head.to_lowercase()
            .contains(&format!("content-length: {}", wire.body.len()))
    );
    let output = response.script_output.unwrap();
    assert!(output.contains("<redacted>") && output.contains("fd-output"));
    assert!(!output.contains("runner-private-token"));
    let python = fixture
        .service
        .python_environment(fixture.owner.clone(), fixture.root.id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(python.revision, 1);
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn script_errors_and_untrusted_results_never_start_network_or_history() {
    let fixture = Fixture::with_python().await;
    let mut server = Server::new().await;
    for (code, error_code) in [
        ("def before_request(:", "script_syntax"),
        (
            "def before_request(request):\n    raise RuntimeError('must-not-be-in-message')",
            "script_exception",
        ),
        ("pass", "script_hook_missing"),
        (
            "def before_request(request):\n    return None",
            "script_result_invalid",
        ),
        (
            "def before_request(request):\n    request['method']='DELETE'\n    return request",
            "script_readonly_field",
        ),
        (
            "def before_request(request):\n    request['url']='file:///C:/Windows/win.ini'\n    return request",
            "invalid_url",
        ),
        (
            "def before_request(request):\n    request['unknown']='bad'\n    return request",
            "script_protocol_invalid",
        ),
        (
            "def before_request(request):\n    request['headers'].append({'name':'Host','value':'evil'})\n    return request",
            "managed_header",
        ),
        (
            "def before_request(request):\n    request['headers'].append({'name':'X-Bad','value':'x\\r\\ny: z'})\n    return request",
            "script_result_invalid",
        ),
        (
            "def before_request(request):\n    request['body']['file']={'id':'fake','name':'private','size':1}\n    return request",
            "script_file_scope",
        ),
        (
            "def before_request(request):\n    request['body']={'kind':'json','text':'bad','formData':[],'file':None}\n    return request",
            "invalid_json",
        ),
        ("import os\nos._exit(0)", "script_protocol_invalid"),
        (
            "def before_request(request):\n    request['parameters'].append({'key':'x','value':object()})\n    return request",
            "script_exception",
        ),
    ] {
        let mut request = fixture.request(&server.url).await;
        script(&mut request.configuration, code);
        fixture.service.start(request.clone()).await.unwrap();
        let meta = fixture.finish(&request.execution_id).await;
        let failure = meta.error.unwrap();
        assert_eq!(failure.code, format!("collection.{error_code}"), "{code}");
        assert!(!failure.message.contains("must-not-be-in-message"));
        assert_eq!(meta.state, CollectionHttpState::Failed);
        assert!(server.requests.try_recv().is_err());
    }
    let mut failed = fixture.request(&server.url).await;
    auth(
        &fixture.repo,
        &failed.node_id,
        &mut failed.configuration,
        CollectionAuthType::Bearer,
        "failed-script-private",
    )
    .await;
    script(
        &mut failed.configuration,
        "def before_request(request):\n    print(request['headers'][0]['value'])\n    raise RuntimeError('failed-script-private')",
    );
    fixture.service.start(failed.clone()).await.unwrap();
    let failed_meta = fixture.finish(&failed.execution_id).await;
    assert!(failed_meta.response_available);
    assert!(
        !failed_meta
            .error
            .unwrap()
            .message
            .contains("failed-script-private")
    );
    let output = fixture
        .service
        .response(&fixture.owner, &failed.execution_id)
        .unwrap();
    assert!(
        output
            .script_output
            .as_ref()
            .unwrap()
            .contains("<redacted>")
    );
    assert!(
        !serde_json::to_string(&output)
            .unwrap()
            .contains("failed-script-private")
    );
    let history = fixture
        .repo
        .history_page(super::super::super::history::ListCollectionHistoryRequest {
            collection_id: fixture.root.id.clone(),
            offset: 0,
            limit: 25,
        })
        .await
        .unwrap();
    assert_eq!(history.total, 0);
    fixture.close().await;
    server.close().await;
}

fn alive(pid: u32) -> bool {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    // SAFETY: query-only access to an owned fixture process, closed exactly once.
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    let mut code = 0;
    let result = unsafe { GetExitCodeProcess(handle, &mut code) };
    let _ = unsafe { CloseHandle(handle) };
    result.is_ok() && code == 259
}
async fn pids(path: &std::path::Path) -> Vec<u32> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Ok(bytes) = tokio::fs::read(path).await
            && let Ok(pids) = serde_json::from_slice(&bytes)
        {
            return pids;
        }
        assert!(
            Instant::now() < deadline,
            "script entered its controlled loop"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
fn loop_code(path: &std::path::Path, cooperative: bool) -> String {
    format!(
        "import os,sys,json,time,pathlib,subprocess\ndef before_request(request):\n    child=subprocess.Popen([sys.executable,'-I','-c','import time;time.sleep(60)'],stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)\n    pathlib.Path({}).write_text(json.dumps([os.getpid(),child.pid]))\n    try:\n        while True: time.sleep(0.02)\n    finally:\n        {}\n",
        serde_json::to_string(&path.to_string_lossy()).unwrap(),
        if cooperative {
            format!(
                "pathlib.Path({}).write_text('released')",
                serde_json::to_string(&path.with_extension("done").to_string_lossy()).unwrap()
            )
        } else {
            "while True: pass".into()
        }
    )
}

#[tokio::test]
async fn cooperative_cancel_and_forced_timeout_reap_real_script_process_trees() {
    let fixture = Fixture::with_python().await;
    for cooperative in [true, false] {
        let path = fixture._dir.path().join(format!("pids-{cooperative}.json"));
        let mut request = fixture.request("http://127.0.0.1:65534/").await;
        script(&mut request.configuration, &loop_code(&path, cooperative));
        fixture.service.start(request.clone()).await.unwrap();
        let ids = pids(&path).await;
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().all(|pid| alive(*pid)));
        if cooperative {
            fixture
                .service
                .stop_node(&fixture.owner, &request.node_id)
                .await
                .unwrap();
        }
        let meta = fixture.finish(&request.execution_id).await;
        if cooperative {
            assert_eq!(meta.state, CollectionHttpState::Cancelled);
            assert_eq!(
                std::fs::read_to_string(path.with_extension("done")).unwrap(),
                "released"
            );
        } else {
            assert_eq!(meta.error.unwrap().code, "collection.python_timeout");
        }
        assert!(
            ids.iter().all(|pid| !alive(*pid)),
            "actual root and descendant processes are gone"
        );
    }
    fixture.close().await;
}

#[tokio::test]
async fn output_budget_and_root_exit_reap_inherited_pipes() {
    let fixture = Fixture::with_python().await;
    let mut request = fixture.request("http://127.0.0.1:65534/").await;
    script(
        &mut request.configuration,
        "def before_request(request):\n    while True: print('x'*4096)\n    return request",
    );
    fixture.service.start(request.clone()).await.unwrap();
    assert_eq!(
        fixture
            .finish(&request.execution_id)
            .await
            .error
            .unwrap()
            .code,
        "collection.python_output_limit"
    );
    let path = fixture._dir.path().join("inherited-pipes.json");
    let server = Server::new().await;
    let mut request = fixture.request(&server.url).await;
    script(
        &mut request.configuration,
        &format!(
            "import os,sys,json,pathlib,subprocess\ndef before_request(request):\n    child=subprocess.Popen([sys.executable,'-I','-c','import time;time.sleep(60)'])\n    pathlib.Path({}).write_text(json.dumps([os.getpid(),child.pid]))\n    return request",
            serde_json::to_string(&path.to_string_lossy()).unwrap()
        ),
    );
    let before = Instant::now();
    fixture.service.start(request.clone()).await.unwrap();
    let meta = fixture.finish(&request.execution_id).await;
    assert_eq!(
        meta.state,
        CollectionHttpState::Completed,
        "{:?}",
        meta.error
    );
    assert!(before.elapsed() < Duration::from_secs(5));
    let ids = pids(&path).await;
    assert!(ids.iter().all(|pid| !alive(*pid)));
    fixture.close().await;
    server.close().await;
}

#[tokio::test]
async fn two_script_limit_environment_exclusion_and_node_disconnect_shutdown_join() {
    let fixture = Fixture::with_python().await;
    let mut active = Vec::new();
    let mut all_ids = Vec::new();
    for index in 0..2 {
        let path = fixture._dir.path().join(format!("parallel-{index}.json"));
        let mut request = fixture.request("http://127.0.0.1:65534/").await;
        script(&mut request.configuration, &loop_code(&path, true));
        fixture.service.start(request.clone()).await.unwrap();
        all_ids.extend(pids(&path).await);
        active.push(request);
    }
    let mut extra = fixture.request("http://127.0.0.1:65534/").await;
    script(
        &mut extra.configuration,
        "def before_request(request):\n    return request",
    );
    fixture.service.start(extra.clone()).await.unwrap();
    assert_eq!(
        fixture
            .finish(&extra.execution_id)
            .await
            .error
            .unwrap()
            .code,
        "collection.python_execution_limit"
    );
    assert_eq!(
        fixture
            .service
            .clear_python(fixture.owner.clone(), fixture.root.id.clone())
            .await
            .unwrap_err()
            .code,
        "collection.python_busy"
    );
    fixture
        .service
        .close_node(&fixture.owner, &active[0].node_id)
        .await
        .unwrap();
    assert!(
        !fixture
            .service
            .inner
            .state
            .lock()
            .active
            .values()
            .any(|run| run.meta.node_id == active[0].node_id)
    );
    assert!(all_ids[..2].iter().all(|pid| !alive(*pid)));
    assert!(
        fixture
            .service
            .response(&fixture.owner, &active[0].execution_id)
            .is_err()
    );
    fixture.service.disconnect(&fixture.owner).await.unwrap();
    assert!(all_ids.into_iter().all(|pid| !alive(pid)));
    fixture.close().await;
}

#[tokio::test]
async fn subtree_delete_and_service_shutdown_wait_for_script_trees() {
    for deleting in [true, false] {
        let fixture = Fixture::with_python().await;
        let path = fixture._dir.path().join("owned-tree.json");
        let mut request = fixture.request("http://127.0.0.1:65534/").await;
        script(&mut request.configuration, &loop_code(&path, true));
        fixture.service.start(request.clone()).await.unwrap();
        let ids = pids(&path).await;
        if deleting {
            fixture
                .service
                .mutate_navigation(MutateCollectionNavigationRequest {
                    mutation_id: uuid::Uuid::new_v4().to_string(),
                    node_id: fixture.root.id.clone(),
                    expected_revision: fixture.root.revision,
                    action: CollectionNavigationAction::Delete { expected_count: 2 },
                    watched_ids: vec![],
                })
                .await
                .unwrap();
            assert!(fixture.repo.get(&fixture.root.id).await.is_err());
            assert_eq!(
                std::fs::read_dir(fixture._dir.path().join("collection-python"))
                    .unwrap()
                    .count(),
                1
            );
        } else {
            fixture.service.shutdown();
            fixture.service.wait_for_shutdown().await;
        }
        assert!(ids.into_iter().all(|pid| !alive(pid)));
        fixture.close().await;
    }
}
