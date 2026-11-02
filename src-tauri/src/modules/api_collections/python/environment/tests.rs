use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

async fn owner(
    id: &str,
    node: &str,
    collection: &str,
    structure: &Arc<tokio::sync::RwLock<()>>,
) -> Owner {
    Owner {
        id: id.into(),
        node: node.into(),
        collection: collection.into(),
        cancel: CancellationToken::new(),
        reservation: structure.clone().read_owned().await,
    }
}
fn service(dir: &tempfile::TempDir) -> PythonEnvironmentService {
    PythonEnvironmentService::new(
        dir.path(),
        TaskRegistry::default(),
        Arc::new(Semaphore::new(4)),
    )
}

#[tokio::test]
async fn duplicate_creation_joins_one_owner_and_releases_structure_reservation() {
    let dir = tempfile::tempdir().unwrap();
    let service = service(&dir);
    let structure = Arc::new(tokio::sync::RwLock::new(()));
    let id = uuid::Uuid::new_v4().to_string();
    let node = uuid::Uuid::new_v4().to_string();
    let entered = Arc::new(tokio::sync::Notify::new());
    let finish = Arc::new(tokio::sync::Notify::new());
    let count = Arc::new(AtomicUsize::new(0));
    let a = service.clone();
    let first_owner = owner(&id, &node, &node, &structure).await;
    let entered_a = entered.clone();
    let finish_a = finish.clone();
    let count_a = count.clone();
    let first = tokio::spawn(async move {
        a.operation(
            "same".into(),
            "snapshot".into(),
            first_owner,
            move |_context| async move {
                count_a.fetch_add(1, Ordering::AcqRel);
                entered_a.notify_one();
                finish_a.notified().await;
                Ok(Outcome::Cleared)
            },
        )
        .await
    });
    entered.notified().await;
    assert!(
        structure.clone().try_write_owned().is_ok(),
        "a running operation must not block deletion admission"
    );
    let b = service.clone();
    let second_owner = owner(&id, &node, &node, &structure).await;
    let count_b = count.clone();
    let second = async move {
        b.operation(
            "same".into(),
            "snapshot".into(),
            second_owner,
            move |_context| async move {
                count_b.fetch_add(1, Ordering::AcqRel);
                Ok(Outcome::Cleared)
            },
        )
        .await
    };
    tokio::pin!(second);
    assert!(futures::poll!(&mut second).is_pending());
    // The second task only waits on the same result; a different operation is
    // rejected rather than silently entering an unbounded semaphore queue.
    let other = service
        .operation(
            "other".into(),
            "snapshot".into(),
            owner(&id, &node, &node, &structure).await,
            |_| async { Ok(Outcome::Cleared) },
        )
        .await;
    assert_eq!(other.err().unwrap().code, "collection.python_busy");
    finish.notify_one();
    assert!(first.await.unwrap().is_ok());
    assert!(second.await.is_ok());
    assert_eq!(count.load(Ordering::Acquire), 1);
    assert!(service.inner.active.lock().is_empty());
    assert_eq!(service.inner.serial.available_permits(), 1);
    service.shutdown();
    service.wait_for_shutdown().await;
}

#[tokio::test]
async fn node_close_cancels_and_joins_environment_operation_and_allows_retry() {
    let dir = tempfile::tempdir().unwrap();
    let service = service(&dir);
    let structure = Arc::new(tokio::sync::RwLock::new(()));
    let id = uuid::Uuid::new_v4().to_string();
    let node = uuid::Uuid::new_v4().to_string();
    let entered = Arc::new(tokio::sync::Notify::new());
    let entered_a = entered.clone();
    let a = service.clone();
    let first_owner = owner(&id, &node, &node, &structure).await;
    let task = tokio::spawn(async move {
        a.operation(
            "cancel".into(),
            "one".into(),
            first_owner,
            move |context| async move {
                entered_a.notify_one();
                context.cancel.cancelled().await;
                Err(error("python_cancelled", "已取消"))
            },
        )
        .await
    });
    entered.notified().await;
    service.stop_nodes(&HashSet::from([node.clone()])).await;
    assert_eq!(
        task.await.unwrap().err().unwrap().code,
        "collection.python_cancelled"
    );
    assert!(service.inner.active.lock().is_empty());
    assert!(
        service
            .operation(
                "cancel".into(),
                "two".into(),
                owner(&id, &node, &node, &structure).await,
                |_| async { Ok(Outcome::Cleared) }
            )
            .await
            .is_ok()
    );
    service.shutdown();
    service.wait_for_shutdown().await;
}

#[test]
fn bounded_manifest_and_case_sensitive_ids_do_not_alias_on_windows() {
    let dir = tempfile::tempdir().unwrap();
    let id = "abcdabcd-abcd-abcd-abcd-abcdabcdabcd";
    assert_ne!(environment_name(id), environment_name(&id.to_uppercase()));
    let value = Manifest {
        version: 1,
        runtime: 1,
        collection_id: id.into(),
        python_path: std::env::current_exe().unwrap(),
        python_identity: "fixture".into(),
        python_version: "3.12.3".into(),
        uv_version: "uv 0.9.24".into(),
        revision: 1,
    };
    write_manifest(dir.path(), &value).unwrap();
    assert_eq!(manifest(dir.path(), id).unwrap().revision, 1);
    let mut json = serde_json::to_value(&value).unwrap();
    json["unexpected"] = serde_json::Value::Bool(true);
    std::fs::write(
        dir.path().join(".toolbox-environment.json"),
        serde_json::to_vec(&json).unwrap(),
    )
    .unwrap();
    assert_eq!(
        manifest(dir.path(), id).unwrap_err().code,
        "collection.python_environment_corrupt"
    );
    std::fs::write(
        dir.path().join(".toolbox-environment.json"),
        vec![b' '; 8193],
    )
    .unwrap();
    assert!(manifest(dir.path(), id).is_err());
}

#[test]
fn interrupted_build_and_replacement_recover_before_next_operation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("runtime");
    prepare_root(&root).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let creating = root.join(format!(".creating-{id}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&creating).unwrap();
    std::fs::write(creating.join("partial"), b"partial").unwrap();
    let retired = root.join(format!(".retired-{id}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&retired).unwrap();
    std::fs::write(retired.join("original"), b"original").unwrap();
    let lease = runtime_lease(&root).unwrap();
    assert!(!creating.exists());
    assert!(!retired.exists());
    assert_eq!(
        std::fs::read(root.join(environment_name(&id)).join("original")).unwrap(),
        b"original"
    );
    assert_eq!(
        runtime_lease(&root).unwrap_err().code,
        "collection.python_runtime_owned"
    );
    drop(lease);
    assert!(runtime_lease(&root).is_ok());
}

#[test]
fn storage_budget_checks_sparse_size_and_recovers_after_clear() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("runtime");
    prepare_root(&root).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let path = root.join(environment_name(&id));
    std::fs::create_dir(&path).unwrap();
    let file = std::fs::File::create(path.join("oversize")).unwrap();
    file.set_len(MAX_ENVIRONMENT_BYTES + 1).unwrap();
    drop(file);
    assert_eq!(
        directory_bytes(&path, MAX_ENVIRONMENT_BYTES)
            .unwrap_err()
            .code,
        "collection.python_environment_size"
    );
    remove_environment(&root, &id).unwrap();
    assert_eq!(runtime_usage(&root).unwrap(), (0, 0));
}

#[cfg(unix)]
#[test]
fn owned_cleanup_unlinks_symlinks_without_deleting_external_targets() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("keep"), b"keep").unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
    assert!(directory_bytes(dir.path(), MAX_ENVIRONMENT_BYTES).is_err());
    remove_owned_tree(dir.path()).unwrap();
    assert_eq!(std::fs::read(outside.path().join("keep")).unwrap(), b"keep");
}

#[cfg(windows)]
mod windows;

#[test]
fn uv_minimum_is_validated_before_environment_creation() {
    assert!(probe::validate_uv_version("uv 0.9.24 (fixture)").is_ok());
    assert!(probe::validate_uv_version("uv 0.9.23").is_err());
    assert!(probe::validate_uv_version("python 3.12.3").is_err());
}
