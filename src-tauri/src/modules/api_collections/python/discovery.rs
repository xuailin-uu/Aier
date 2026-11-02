//! Bounded Windows PATH, PEP 514 registry and launcher discovery.
use crate::{error::AppResult, modules::api_collections::domain::error};
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY,
            KEY_WOW64_64KEY, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
            RegOpenKeyExW,
        },
    },
    core::PCWSTR,
};

#[derive(Clone)]
pub(super) struct Paths {
    pub python: Vec<PathBuf>,
    pub uv: Option<PathBuf>,
    pub launcher: Option<PathBuf>,
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn keys(
    root: HKEY,
    path: &str,
    flags: windows::Win32::System::Registry::REG_SAM_FLAGS,
    limit: usize,
) -> Vec<String> {
    let mut key = HKEY::default();
    let path = wide(path);
    // SAFETY: bounded terminated strings; the registry handle is always closed.
    if unsafe {
        RegOpenKeyExW(
            root,
            PCWSTR(path.as_ptr()),
            None,
            KEY_READ | flags,
            &mut key,
        )
    } != ERROR_SUCCESS
    {
        return vec![];
    }
    let mut result = Vec::new();
    for index in 0..limit.min(32) {
        let mut text = [0u16; 256];
        let mut size = text.len() as u32;
        if unsafe {
            RegEnumKeyExW(
                key,
                index as u32,
                Some(windows::core::PWSTR(text.as_mut_ptr())),
                &mut size,
                None,
                None,
                None,
                None,
            )
        } != ERROR_SUCCESS
        {
            break;
        }
        if let Ok(value) = String::from_utf16(&text[..size as usize]) {
            result.push(value);
        }
    }
    let _ = unsafe { RegCloseKey(key) };
    result
}
fn registry_executable(
    root: HKEY,
    path: &str,
    flags: windows::Win32::System::Registry::REG_SAM_FLAGS,
) -> Option<PathBuf> {
    let mut key = HKEY::default();
    let path = wide(path);
    if unsafe {
        RegOpenKeyExW(
            root,
            PCWSTR(path.as_ptr()),
            None,
            KEY_READ | flags,
            &mut key,
        )
    } != ERROR_SUCCESS
    {
        return None;
    }
    let mut text = [0u16; 32768];
    let mut size = (text.len() * 2) as u32;
    let name = wide("ExecutablePath");
    let mut result = unsafe {
        RegGetValueW(
            key,
            PCWSTR::null(),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let executable = result == ERROR_SUCCESS;
    if !executable {
        size = (text.len() * 2) as u32;
        result = unsafe {
            RegGetValueW(
                key,
                PCWSTR::null(),
                PCWSTR::null(),
                RRF_RT_REG_SZ,
                None,
                Some(text.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
    }
    let _ = unsafe { RegCloseKey(key) };
    if result != ERROR_SUCCESS || size < 2 || size as usize > text.len() * 2 {
        return None;
    }
    let value = String::from_utf16(&text[..size as usize / 2])
        .ok()?
        .trim_end_matches('\0')
        .to_owned();
    let path = PathBuf::from(value);
    Some(if executable {
        path
    } else {
        path.join("python.exe")
    })
}
pub(super) fn pin(path: &Path) -> AppResult<(PathBuf, String)> {
    use std::os::windows::fs::MetadataExt;
    let mut path = path.to_owned();
    // Installed uv may be a leaf symlink from pip or a tool manager. Resolve at
    // most eight local leaf links; aliases under WindowsApps and all ancestor
    // junctions/UNC/device paths stay excluded before any file is opened.
    for _ in 0..8 {
        if path.components().any(|part| {
            part.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case("WindowsApps")
        }) || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err(error(
                "python_executable_invalid",
                "已排除商店启动别名或非 exe 入口",
            ));
        }
        let parent = path
            .parent()
            .ok_or_else(|| error("python_executable_invalid", "解释器入口必须为普通本地路径"))?;
        crate::infrastructure::platform::windows::collection_files::validate_local(parent)?;
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|_| error("python_executable_invalid", "解释器入口不可用"))?;
        if meta.file_attributes() & 0x400 != 0 {
            if !meta.file_type().is_symlink() {
                return Err(error(
                    "python_executable_invalid",
                    "已排除不支持的重解析入口",
                ));
            }
            let target = std::fs::read_link(&path)
                .map_err(|_| error("python_executable_invalid", "无法读取解释器的本地链接"))?;
            path = if target.is_absolute() {
                target
            } else {
                parent.join(target)
            };
            continue;
        }
        if !meta.is_file() || meta.len() == 0 {
            return Err(error(
                "python_executable_invalid",
                "已排除空的解释器启动别名",
            ));
        }
        let (_handle, path, identity) =
            crate::infrastructure::platform::windows::collection_files::open_program(&path)?;
        return Ok((path, identity));
    }
    Err(error("python_executable_invalid", "解释器链接层级超过上限"))
}

pub(super) fn paths() -> Paths {
    let mut result = Paths {
        python: vec![],
        uv: None,
        launcher: None,
    };
    if let Some(path) = std::env::var_os("PATH").filter(|path| path.len() <= 131072) {
        for directory in std::env::split_paths(&path)
            .take(128)
            .filter(|path| path.is_absolute())
        {
            if result.python.len() < 16 && pin(&directory.join("python.exe")).is_ok() {
                result.python.push(directory.join("python.exe"));
            }
            if result.uv.is_none() && pin(&directory.join("uv.exe")).is_ok() {
                result.uv = Some(directory.join("uv.exe"));
            }
            if result.launcher.is_none() && pin(&directory.join("py.exe")).is_ok() {
                result.launcher = Some(directory.join("py.exe"));
            }
        }
    }
    // pip --user and standalone installers need not publish their Scripts/bin
    // directory in this process's PATH (notably launches through WSL).
    for (key, suffix) in [
        ("APPDATA", "Python\\Scripts"),
        ("USERPROFILE", ".local\\bin"),
        ("USERPROFILE", ".cargo\\bin"),
        ("LOCALAPPDATA", "Programs\\uv"),
        ("LOCALAPPDATA", "Python\\bin"),
    ] {
        if result.uv.is_none()
            && let Some(base) = std::env::var_os(key)
        {
            let path = PathBuf::from(base).join(suffix).join("uv.exe");
            if pin(&path).is_ok() {
                result.uv = Some(path);
            }
        }
    }
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for flags in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            for vendor in keys(root, "SOFTWARE\\Python", flags, 8) {
                for tag in keys(root, &format!("SOFTWARE\\Python\\{vendor}"), flags, 16) {
                    if result.python.len() >= 16 {
                        break;
                    }
                    if let Some(path) = registry_executable(
                        root,
                        &format!("SOFTWARE\\Python\\{vendor}\\{tag}\\InstallPath"),
                        flags,
                    ) {
                        result.python.push(path);
                    }
                }
            }
        }
    }
    result
}
