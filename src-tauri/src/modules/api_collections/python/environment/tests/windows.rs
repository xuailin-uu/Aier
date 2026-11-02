use super::*;
use crate::modules::api_collections::python::discovery::Paths;

fn installed() -> Paths {
    let paths = crate::modules::api_collections::python::discovery::paths();
    assert!(
        paths.uv.is_some(),
        "this Windows integration fixture requires the detected uv installation"
    );
    paths
}
async fn fixture() -> (
    tempfile::TempDir,
    PythonEnvironmentService,
    Arc<tokio::sync::RwLock<()>>,
    String,
    String,
) {
    let dir = tempfile::tempdir().unwrap();
    let service = service(&dir);
    let structure = Arc::new(tokio::sync::RwLock::new(()));
    (
        dir,
        service,
        structure,
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
    )
}
#[tokio::test]
async fn windows_python_discovery_offline_uv_create_reuse_rebuild_and_timeout_rollback() {
    let (_dir, service, structure, owner_id, collection) = fixture().await;
    let discovery = service
        .discover(
            owner(&owner_id, &collection, &collection, &structure).await,
            true,
        )
        .await
        .unwrap();
    let candidate = discovery
        .candidates
        .iter()
        .find(|candidate| candidate.usable)
        .expect("fixture requires an installed CPython passing the real probe");
    assert!(discovery.uv.usable, "{:?}", discovery.uv.problem);
    let id = candidate.id.clone();
    let env = service
        .prepare(
            owner(&owner_id, &collection, &collection, &structure).await,
            id.clone(),
            false,
        )
        .await
        .unwrap();
    assert!(env.ready && env.bytes > 0);
    assert_eq!(env.revision, 1);
    let reused = service
        .prepare(
            owner(&owner_id, &collection, &collection, &structure).await,
            id.clone(),
            false,
        )
        .await
        .unwrap();
    assert_eq!(reused.revision, 1);
    let rebuilt = service
        .prepare(
            owner(&owner_id, &collection, &collection, &structure).await,
            id.clone(),
            true,
        )
        .await
        .unwrap();
    assert_eq!(rebuilt.revision, 2);
    *service.inner.test_venv_timeout.lock() = Some(Duration::ZERO);
    let failed = service
        .prepare(
            owner(&owner_id, &collection, &collection, &structure).await,
            id,
            true,
        )
        .await
        .unwrap_err();
    assert_eq!(failed.code, "collection.python_timeout");
    let restored = service
        .status(owner(&owner_id, &collection, &collection, &structure).await)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restored.revision, 2);
    assert!(
        !std::fs::read_dir(&service.inner.root)
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".creating-"))
    );
    service
        .clear(owner(&owner_id, &collection, &collection, &structure).await)
        .await
        .unwrap();
    assert!(
        service
            .status(owner(&owner_id, &collection, &collection, &structure).await)
            .await
            .unwrap()
            .is_none()
    );
    service.shutdown();
    service.wait_for_shutdown().await;
    assert_eq!(service.inner.blocking.available_permits(), 4);
}
#[tokio::test]
async fn windows_missing_python_uv_bad_entry_and_unwritable_directory_are_recoverable() {
    let (dir, service, structure, owner_id, collection) = fixture().await;
    *service.inner.test_paths.lock() = Some(Paths {
        python: vec![],
        uv: None,
        launcher: None,
    });
    let empty = service
        .discover(
            owner(&owner_id, &collection, &collection, &structure).await,
            true,
        )
        .await
        .unwrap();
    assert!(empty.candidates.is_empty());
    assert_eq!(empty.uv.problem.unwrap().code, "collection.uv_missing");
    let bad = dir.path().join("broken.exe");
    std::fs::write(&bad, b"not an executable").unwrap();
    *service.inner.test_paths.lock() = Some(Paths {
        python: vec![bad],
        uv: None,
        launcher: None,
    });
    let broken = service
        .discover(
            owner(&owner_id, &collection, &collection, &structure).await,
            true,
        )
        .await
        .unwrap();
    assert_eq!(broken.candidates.len(), 1);
    assert!(!broken.candidates[0].usable);
    assert_eq!(
        broken.candidates[0].problem.as_ref().unwrap().code,
        "collection.python_start_failed"
    );
    std::fs::remove_file(service.inner.root.join(".runtime.lock")).unwrap();
    std::fs::remove_dir(&service.inner.root).unwrap();
    std::fs::write(&service.inner.root, b"blocked").unwrap();
    assert!(
        service
            .discover(
                owner(&owner_id, &collection, &collection, &structure).await,
                true
            )
            .await
            .is_err()
    );
    std::fs::remove_file(&service.inner.root).unwrap();
    *service.inner.test_paths.lock() = Some(installed());
    let repaired = service
        .discover(
            owner(&owner_id, &collection, &collection, &structure).await,
            true,
        )
        .await
        .unwrap();
    assert!(repaired.candidates.iter().any(|candidate| candidate.usable));
    service.shutdown();
    service.wait_for_shutdown().await;
}

fn python(paths: &Paths) -> PathBuf {
    paths
        .python
        .iter()
        .find(|path| path.to_string_lossy().contains("Python312"))
        .or_else(|| paths.python.first())
        .expect("Windows CPython fixture")
        .clone()
}
fn alive(pid: u32) -> bool {
    use ::windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    // SAFETY: query-only access to a fixture PID; the owned handle closes once.
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return false;
    };
    let mut code = 0;
    let result = unsafe { GetExitCodeProcess(process, &mut code) };
    let _ = unsafe { CloseHandle(process) };
    result.is_ok() && code == 259
}
#[tokio::test]
async fn windows_suspended_job_cancellation_and_timeout_release_real_process_trees() {
    let dir = tempfile::tempdir().unwrap();
    let program = python(&installed());
    for cancel in [true, false] {
        let context = Context {
            cancel: CancellationToken::new(),
            jobs: TaskTracker::new(),
            blocking: Arc::new(Semaphore::new(4)),
        };
        let pids = dir.path().join(if cancel {
            "cancel.json"
        } else {
            "timeout.json"
        });
        let code = "import subprocess,sys,os,json,time,pathlib; child=subprocess.Popen([sys.executable,'-I','-c','import time;time.sleep(60)'],stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL);pathlib.Path(sys.argv[1]).write_text(json.dumps([os.getpid(),child.pid]));time.sleep(60)";
        let worker_context = context.clone();
        let executable = program.clone();
        let cwd = dir.path().to_owned();
        let output = pids.clone();
        let task = tokio::spawn(async move {
            process::run(
                executable,
                vec![
                    "-I".into(),
                    "-c".into(),
                    code.into(),
                    output.to_string_lossy().into(),
                ],
                cwd,
                vec![],
                Duration::from_secs(2),
                16384,
                &worker_context,
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(3), async {
            while !pids.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        if cancel {
            context.cancel.cancel();
        }
        let result = task.await.unwrap().err().unwrap();
        assert_eq!(
            result.code,
            if cancel {
                "collection.python_cancelled"
            } else {
                "collection.python_timeout"
            }
        );
        let ids: Vec<u32> = serde_json::from_slice(&std::fs::read(pids).unwrap()).unwrap();
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().all(|id| !alive(*id)));
        context.jobs.close();
        context.jobs.wait().await;
        assert_eq!(context.blocking.available_permits(), 4);
    }
}
#[tokio::test]
async fn windows_process_output_and_memory_budgets_fail_without_leaving_children() {
    let dir = tempfile::tempdir().unwrap();
    let program = python(&installed());
    let context = Context {
        cancel: CancellationToken::new(),
        jobs: TaskTracker::new(),
        blocking: Arc::new(Semaphore::new(4)),
    };
    let output = process::run(
        program.clone(),
        vec!["-I".into(), "-c".into(), "print('x'*100000)".into()],
        dir.path().to_owned(),
        vec![],
        Duration::from_secs(3),
        1024,
        &context,
    )
    .await;
    assert_eq!(output.err().unwrap().code, "collection.python_output_limit");
    let memory = process::run(
        program,
        vec![
            "-I".into(),
            "-c".into(),
            "x=bytearray(512*1024*1024)".into(),
        ],
        dir.path().to_owned(),
        vec![],
        Duration::from_secs(3),
        16384,
        &context,
    )
    .await
    .unwrap();
    assert!(!memory.success);
    context.jobs.close();
    context.jobs.wait().await;
    assert_eq!(context.blocking.available_permits(), 4);
}
