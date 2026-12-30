use super::*;

#[test]
fn only_local_steps_and_authorized_services_get_a_private_project_copy() {
    let page =
        json!({"operation":"check","port":8176,"steps":[{"action":"click","selector":"button"}]});
    let mut sandbox = Sandbox::default();
    sandbox
        .shell
        .environment
        .insert("DONT_FORWARD".into(), "secret".into());
    for p in ["/project/index.html", "/external/private", "/work/private"] {
        sandbox.files.insert(p.into(), STANDARD.encode("X"));
    }
    let frame = Page::parse(&page, false)
        .unwrap()
        .request(&sandbox)
        .unwrap();
    assert_eq!(frame["files"], json!({"/project/index.html":"WA=="}));
    assert_eq!(frame["browserCheck"]["path"], "/");
    for f in [
        "network",
        "hostDrives",
        "writableDrives",
        "external",
        "capture",
    ] {
        assert_eq!(frame[f], false);
    }
    assert!(frame["environment"].is_null());
    let mut service = page.clone();
    service["command"] = json!("python3 serve.py");
    assert!(Page::parse(&service, false).is_err());
    assert!(Page::parse(&service, true).is_ok());
    service["steps"] = json!([{"action":"restart"}]);
    assert!(Page::parse(&service, true).is_ok());
    assert!(Page::parse(&service, false).is_err());
    service["steps"] = json!([{"action":"restart","command":"other"}]);
    assert!(Page::parse(&service, true).is_err());
    for (key, v) in [
        ("steps", json!([{"action":"restart"}])),
        ("port", json!(0)),
        ("port", json!(65536)),
        ("port", json!("x")),
        ("path", json!("http://host")),
        ("path", json!("//host")),
        ("path", json!("/\\server")),
        ("command", json!("")),
        ("hostDrives", json!(true)),
        ("operation", json!("open")),
        ("steps", json!([{"action":"eval","script":"x"}])),
        (
            "steps",
            json!([{"action":"click","selector":"x","script":"x"}]),
        ),
        (
            "steps",
            json!([{"action":"expectText","selector":"x","value":""}]),
        ),
    ] {
        let mut bad = page.clone();
        bad[key] = v;
        assert!(Page::parse(&bad, true).is_err(), "{bad}");
    }
    for deadline in [0, MAX_COMMAND_TIMEOUT_MS + 1] {
        let mut bad = page.clone();
        bad["timeoutMs"] = json!(deadline);
        assert!(Page::parse(&bad, true).unwrap().request(&sandbox).is_err());
    }
}

#[test]
fn malformed_screenshots_or_incomplete_checks_never_become_browser_proof() {
    use image::{DynamicImage, ImageFormat};
    let mut bytes = std::io::Cursor::new(Vec::new());
    DynamicImage::new_rgb8(1280, 720)
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    let good = json!({"status":"passed","message":"ok","stepsCompleted":1,"browserVersion":"151","title":"标题",
        "screenshot":STANDARD.encode(bytes.get_ref()),"metrics":{"portClosed":true,"remainingTasks":0,"oomKills":0}});
    assert_eq!(evidence(good.clone(), 1).delta.len(), 1);
    for (key, v) in [
        ("screenshot", Value::Null),
        ("screenshot", json!("data")),
        ("stepsCompleted", json!(0)),
        ("browserVersion", json!("")),
        ("title", Value::Null),
        (
            "metrics",
            json!({"portClosed":false,"remainingTasks":0,"oomKills":0}),
        ),
        (
            "metrics",
            json!({"portClosed":true,"remainingTasks":1,"oomKills":0}),
        ),
        ("status", json!("unexpected")),
    ] {
        let mut bad = good.clone();
        bad[key] = v;
        let result = evidence(bad, 1);
        assert!(result.delta.is_empty());
        assert_eq!(result.result["status"], "result_failed");
    }
}

#[test]
fn only_startup_diagnostics_survive_replay_and_a_fresh_result_replaces_them() {
    let mut sandbox = Sandbox::default();
    let probe = |status: &str, phase: &str| Record {
        result: json!({"scope":"isolated_project_copy","verified":false,"status":status,"phase":phase}),
        ..Default::default()
    };
    let failed = probe("browser_failed", "launch");
    sandbox
        .replay_receipt("sandbox.change", &serde_json::to_string(&failed).unwrap())
        .unwrap();
    assert_eq!(sandbox.browser_diagnostic.as_ref(), Some(&failed.result));
    sandbox.apply(&Record::default());
    assert_eq!(sandbox.browser_diagnostic.as_ref(), Some(&failed.result));
    sandbox.apply(&probe("browser_failed", "page"));
    assert!(sandbox.browser_diagnostic.is_none());
    sandbox.apply(&probe("environment_unavailable", "launch"));
    assert!(sandbox.browser_diagnostic.is_some());
    sandbox.apply(&probe("page_failed", "page"));
    assert!(sandbox.browser_diagnostic.is_none());
}
