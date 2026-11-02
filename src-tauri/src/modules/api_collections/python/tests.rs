use super::*;

#[test]
fn probe_rejects_wrong_version_and_missing_isolation_or_venv() {
    fn output(version: &str, isolated: bool, environment: bool) -> process::Output {
        process::Output { stderr: Vec::new(), stdout: serde_json::to_vec(&serde_json::json!({"schemaVersion":1,"executable":"C:\\Python\\python.exe","version":version,"architecture":"64","isolated":isolated,"environment":environment})).unwrap(), success:true }
    }
    assert!(process::validate_probe(&output("3.12.3", true, false), false).is_ok());
    assert!(process::validate_probe(&output("3.12.3", true, false), true).is_err());
    assert!(process::validate_probe(&output("3.12.3", false, true), true).is_err());
    assert_eq!(
        process::validate_probe(&output("3.9.9", true, true), true)
            .unwrap_err()
            .code,
        "collection.python_version_unsupported"
    );
    assert!(process::validate_probe(&output("4.0.0", true, true), true).is_err());
    assert!(
        process::validate_probe(
            &process::Output {
                stderr: Vec::new(),
                stdout: b"not json".to_vec(),
                success: true
            },
            false
        )
        .is_err()
    );
}

#[test]
fn script_utf8_budget_is_validated_before_execution() {
    assert!(
        script_files::validate_code("def before_request(request):\n    return request\n").is_ok()
    );
    assert!(script_files::validate_code(&"中".repeat(256 * 1024 / 3 + 1)).is_err());
    assert!(script_files::validate_code("bad\0code").is_err());
}

#[cfg(windows)]
#[test]
fn script_file_import_export_validate_encoding_scope_and_atomic_failure() {
    use crate::modules::api_collections::files::CollectionFileDialog;
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.py");
    let source = "# 中文\r\ndef before_request(request):\r\n    return request\r\n";
    std::fs::write(&path, format!("\u{feff}{source}")).unwrap();
    let control = CollectionFileDialog::default();
    let imported =
        script_files::exchange(&path, CollectionScriptFileAction::Import, "", &control).unwrap();
    assert_eq!(imported.code.as_deref(), Some(source));
    let destination = dir.path().join("export.py");
    assert!(
        script_files::exchange(
            &destination,
            CollectionScriptFileAction::Export,
            source,
            &control
        )
        .unwrap()
        .exported
    );
    assert_eq!(std::fs::read_to_string(&destination).unwrap(), source);
    let locked = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&destination)
        .unwrap();
    assert!(
        script_files::exchange(
            &destination,
            CollectionScriptFileAction::Export,
            "replacement",
            &control
        )
        .is_err()
    );
    assert_eq!(std::fs::read_to_string(&destination).unwrap(), source);
    drop(locked);
    std::fs::write(&path, [0xff, 0xfe]).unwrap();
    assert_eq!(
        script_files::exchange(&path, CollectionScriptFileAction::Import, "", &control)
            .unwrap_err()
            .code,
        "collection.script_encoding"
    );
    std::fs::write(&path, b"bad\0code").unwrap();
    assert!(
        script_files::exchange(&path, CollectionScriptFileAction::Import, "", &control).is_err()
    );
    control.cancel();
    assert_eq!(
        script_files::exchange(&path, CollectionScriptFileAction::Import, "", &control)
            .unwrap_err()
            .code,
        "collection.python_cancelled"
    );
    assert!(
        script_files::exchange(
            std::path::Path::new("\\\\localhost\\share\\fixture.py"),
            CollectionScriptFileAction::Export,
            source,
            &CollectionFileDialog::default()
        )
        .is_err()
    );
}
