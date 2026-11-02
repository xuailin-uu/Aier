#[cfg(all(windows, any(test, feature = "desktop")))]
use super::{CollectionScriptFileAction, CollectionScriptFileResult};
#[cfg(any(test, all(windows, feature = "desktop")))]
use crate::{
    error::AppResult,
    modules::api_collections::{configuration::MAX_SCRIPT_BYTES, domain::error},
};

#[cfg(any(test, all(windows, feature = "desktop")))]
pub(crate) fn validate_code(code: &str) -> AppResult<()> {
    if code.len() > MAX_SCRIPT_BYTES || code.contains('\0') {
        return Err(error(
            "script_limit",
            "Python 脚本须为不含 NUL 的 UTF-8 文本，最多 256 KiB",
        ));
    }
    Ok(())
}

#[cfg(all(windows, any(test, feature = "desktop")))]
pub(crate) fn exchange(
    path: &std::path::Path,
    action: CollectionScriptFileAction,
    code: &str,
    control: &crate::modules::api_collections::files::CollectionFileDialog,
) -> AppResult<CollectionScriptFileResult> {
    use crate::modules::api_collections::files::{inspect_selected, open_selected};
    use std::io::{Read, Write};
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("py"))
    {
        return Err(error("script_file_type", "请选择 .py 脚本文件"));
    }
    if control.is_cancelled() {
        return Err(error("python_cancelled", "脚本文件操作已取消"));
    }
    match action {
        CollectionScriptFileAction::Import => {
            let selection = inspect_selected(path)?;
            if selection.selection.size as usize > MAX_SCRIPT_BYTES + 3 {
                return Err(error("script_limit", "导入的 Python 脚本超过 256 KiB"));
            }
            let mut bytes = Vec::new();
            open_selected(&selection)?
                .take((MAX_SCRIPT_BYTES + 4) as u64)
                .read_to_end(&mut bytes)
                .map_err(|_| error("script_read_failed", "无法读取 Python 脚本，请检查文件权限"))?;
            let code = String::from_utf8(bytes).map_err(|_| {
                error(
                    "script_encoding",
                    "脚本只支持 UTF-8 编码，请转换编码后重新导入",
                )
            })?;
            let code = code.strip_prefix('\u{feff}').unwrap_or(&code).to_owned();
            validate_code(&code)?;
            Ok(CollectionScriptFileResult {
                code: Some(code),
                exported: false,
            })
        }
        CollectionScriptFileAction::Export => {
            validate_code(code)?;
            let parent = path
                .parent()
                .ok_or_else(|| error("script_file_scope", "脚本导出目录无效"))?;
            crate::infrastructure::platform::windows::collection_files::validate_local(parent)?;
            match std::fs::symlink_metadata(path) {
                Ok(meta) => {
                    crate::infrastructure::platform::windows::collection_files::validate_local(
                        path,
                    )?;
                    if !meta.is_file() {
                        return Err(error("script_file_scope", "导出目标必须为普通本地文件"));
                    }
                }
                Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(error("script_file_scope", "无法检查脚本导出目标")),
            }
            let mut temporary = tempfile::NamedTempFile::new_in(parent)
                .map_err(|_| error("script_write_failed", "脚本导出目录不可写"))?;
            temporary
                .write_all(code.as_bytes())
                .and_then(|()| temporary.as_file().sync_all())
                .map_err(|_| error("script_write_failed", "无法写入脚本文件，原文件未替换"))?;
            if control.is_cancelled() {
                return Err(error("python_cancelled", "脚本导出已取消，原文件未替换"));
            }
            temporary.persist(path).map_err(|_| {
                error(
                    "script_write_failed",
                    "脚本文件被占用或不可写，原文件未替换",
                )
            })?;
            Ok(CollectionScriptFileResult {
                code: None,
                exported: true,
            })
        }
    }
}
