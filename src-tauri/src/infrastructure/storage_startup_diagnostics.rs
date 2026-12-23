use std::{io::Write, path::Path};

use serde::Serialize;

use crate::error::{AppErrorDto, AppResult};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartupDiagnostic {
    schema_version: u8,
    phase: &'static str,
    app_version: String,
    timestamp_utc: chrono::DateTime<chrono::Utc>,
    error_code: String,
    request_id: String,
    retryable: bool,
    recovery_directory_available: bool,
}

impl StartupDiagnostic {
    pub(crate) fn new(
        error: &AppErrorDto,
        version: String,
        recovery_directory_available: bool,
    ) -> Self {
        Self {
            schema_version: 1,
            phase: "storage_startup",
            app_version: version,
            timestamp_utc: chrono::Utc::now(),
            error_code: error.code.clone(),
            request_id: error.request_id.clone(),
            retryable: error.retryable,
            recovery_directory_available,
        }
    }

    pub(crate) fn file_name(&self) -> String {
        format!(
            "DeveloperToolbox-Storage-{}.json",
            self.timestamp_utc.format("%Y%m%d-%H%M%S")
        )
    }

    pub(crate) fn save(&self, destination: &Path) -> AppResult<()> {
        use super::cloud_document_files::ensure_safe_path;

        ensure_safe_path(destination).map_err(|_| export_error())?;
        let parent = destination.parent().ok_or_else(export_error)?;
        if destination
            .extension()
            .and_then(|extension| extension.to_str())
            .is_none_or(|extension| !extension.eq_ignore_ascii_case("json"))
        {
            return Err(AppErrorDto::new(
                "storage.diagnostic_path_invalid",
                "请选择本机文件夹中的 JSON 文件名",
            ));
        }
        let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|_| export_error())?;
        serde_json::to_writer_pretty(temporary.as_file_mut(), self).map_err(|_| export_error())?;
        temporary.write_all(b"\n").map_err(|_| export_error())?;
        temporary.as_file().sync_all().map_err(|_| export_error())?;
        ensure_safe_path(destination).map_err(|_| export_error())?;
        temporary
            .persist_noclobber(destination)
            .map_err(|failure| {
                if failure.error.kind() == std::io::ErrorKind::AlreadyExists {
                    AppErrorDto::new(
                        "storage.diagnostic_exists",
                        "已有同名文件，请选择其他文件名",
                    )
                } else {
                    export_error()
                }
            })?;
        Ok(())
    }
}

fn export_error() -> AppErrorDto {
    AppErrorDto::new("storage.diagnostic_export_failed", "无法将诊断写入选定位置").retryable()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_are_independent_of_the_database_and_do_not_embed_error_details() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("diagnostic.json");
        let error = AppErrorDto::new(
            "storage.database_missing",
            "private fixture directory and connection value",
        )
        .with_field("confidential fixture field");
        let diagnostic = StartupDiagnostic::new(&error, "0.1.0".into(), true);
        assert!(diagnostic.file_name().ends_with(".json"));
        diagnostic.save(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let exported: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(exported["errorCode"], "storage.database_missing");
        assert_eq!(exported["requestId"], error.request_id);
        assert_eq!(exported["recoveryDirectoryAvailable"], true);
        assert!(!String::from_utf8_lossy(&bytes).contains("fixture"));
        let duplicate = diagnostic.save(&path).unwrap_err();
        assert_eq!(duplicate.code, "storage.diagnostic_exists");
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}
