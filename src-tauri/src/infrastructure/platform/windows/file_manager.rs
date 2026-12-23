use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeInformationW};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Profile,
    FOLDERID_Videos, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath,
};
use windows::core::{GUID, HSTRING};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

use crate::contracts::{FileDrive, FileLocationKind};

pub(crate) fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the Shell allocates a terminated string on success. Copy it before
    // releasing the matching task allocator buffer, including for redirected paths.
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0.cast()));
        Some(path)
    }
}

fn wsl_names() -> Vec<String> {
    let Ok(key) = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Lxss")
    else {
        return Vec::new();
    };
    let mut names = key
        .enum_keys()
        .take(128)
        .flatten()
        .filter_map(|id| {
            key.open_subkey(id)
                .ok()?
                .get_value::<String, _>("DistributionName")
                .ok()
        })
        .filter(|name| {
            !name.is_empty()
                && name.len() <= 256
                && !name.ends_with(['.', ' '])
                && !name
                    .chars()
                    .any(|ch| ch.is_control() || r#"/\:?*"<>|"#.contains(ch))
        })
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    names
}

pub(crate) fn special_locations() -> Vec<FileDrive> {
    let mut items = Vec::new();
    for (folder, id, title) in [
        (FOLDERID_Profile, "profile", ""),
        (FOLDERID_Desktop, "desktop", "桌面"),
        (FOLDERID_Downloads, "downloads", "下载"),
        (FOLDERID_Documents, "documents", "文档"),
        (FOLDERID_Pictures, "pictures", "图片"),
        (FOLDERID_Videos, "videos", "视频"),
    ] {
        let Some(path) = known_folder(&folder) else {
            continue;
        };
        if !matches!(path.components().next(), Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(_)))
        {
            continue;
        }
        let profile = id == "profile";
        items.push(FileDrive {
            id: id.into(),
            label: if profile {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("用户")
                    .into()
            } else {
                title.into()
            },
            display_path: path.to_string_lossy().into_owned(),
            kind: if profile {
                FileLocationKind::Profile
            } else {
                FileLocationKind::Favorite
            },
            free_bytes: None,
            total_bytes: None,
        });
    }
    for name in wsl_names() {
        items.push(FileDrive {
            id: format!("wsl:{name}"),
            display_path: format!(r"\\wsl.localhost\{name}"),
            label: name,
            kind: FileLocationKind::Wsl,
            free_bytes: None,
            total_bytes: None,
        });
    }
    items
}

pub(crate) fn locations(mut drives: Vec<FileDrive>) -> Vec<FileDrive> {
    for drive in &mut drives {
        let root = HSTRING::from(&drive.display_path);
        let mut label = [0_u16; 261];
        // SAFETY: the root and output slice are live for this synchronous call.
        let volume =
            unsafe { GetVolumeInformationW(&root, Some(&mut label), None, None, None, None) };
        let length = label.iter().position(|c| *c == 0).unwrap_or(label.len());
        let name = if volume.is_ok() && length > 0 {
            String::from_utf16_lossy(&label[..length])
        } else {
            "本地磁盘".into()
        };
        drive.label = format!("{name} ({}:)", drive.id);
        read_capacity(drive);
    }
    drives.extend(special_locations());
    drives
}

pub(crate) fn read_capacity(drive: &mut FileDrive) {
    let path = Path::new(&drive.display_path).join("");
    let root = HSTRING::from(path.as_os_str());
    let (mut free, mut total) = (0_u64, 0_u64);
    // SAFETY: root includes the trailing separator required for UNC shares.
    // Both out parameters remain writable until this call returns.
    if unsafe { GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None) }.is_ok()
        && total > 0
    {
        drive.free_bytes = i64::try_from(free).ok();
        drive.total_bytes = i64::try_from(total).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::{file_browser::FileBrowserService, terminal::TerminalService};
    use crate::tasks::TaskRegistry;

    #[test]
    #[ignore = "reads local Windows known folders, volumes and an explicitly selected running WSL distribution"]
    fn file_manager_native_locations() {
        let service =
            FileBrowserService::new(TerminalService::new(TaskRegistry::default()).unwrap());
        let locations = service.list_file_drives();
        assert!(
            locations
                .iter()
                .any(|d| d.kind == FileLocationKind::Disk && d.total_bytes > Some(0))
        );
        assert!(service.open_computer_scope(r"\\server\share").is_err());
        assert!(service.open_computer_scope("wsl:../unregistered").is_err());
        for id in [
            "profile",
            "desktop",
            "downloads",
            "documents",
            "pictures",
            "videos",
            "D",
        ] {
            let item = locations.iter().find(|d| d.id == id).unwrap();
            let scope = service.open_computer_scope(&item.id).unwrap();
            let entries = service.list_entries(&scope.initial_ref).unwrap();
            println!(
                "{}: {} entries, free {:?} of {:?}",
                id,
                entries.entries.len(),
                item.free_bytes,
                item.total_bytes
            );
        }
        if let Ok(name) = std::env::var("TOOLBOX_TEST_RUNNING_DISTRO") {
            let mut drive = locations
                .into_iter()
                .find(|d| d.kind == FileLocationKind::Wsl && d.label == name)
                .unwrap();
            read_capacity(&mut drive);
            let scope = service.open_computer_scope(&drive.id).unwrap();
            let entries = service.list_entries(&scope.initial_ref).unwrap();
            assert!(entries.entries.iter().any(|item| item.name == "home"));
            assert!(entries.parent.is_none());
            println!(
                "WSL: {} entries, free {:?} of {:?}",
                entries.entries.len(),
                drive.free_bytes,
                drive.total_bytes
            );
            assert!(drive.total_bytes > Some(0));
        }
    }

    #[tokio::test]
    #[ignore = "requires an explicitly selected running WSL distribution and isolated temporary storage"]
    async fn file_manager_native_wsl_recovery() {
        use crate::contracts::{ChangeRecycleBinRequest, RecycleBinAction};
        use crate::infrastructure::{
            database::Persistence, port_marker_repository::PortMarkerRepository,
        };
        use crate::modules::{port_processes::PortProcessService, recycle_bin};
        use std::sync::Arc;
        use tokio::sync::Semaphore;

        let name = std::env::var("TOOLBOX_TEST_RUNNING_DISTRO").unwrap();
        let fixture = tempfile::tempdir_in(r"D:\DeveloperToolbox").unwrap();
        let tasks = TaskRegistry::default();
        let terminal = TerminalService::new(tasks.clone()).unwrap();
        let slots = Arc::new(Semaphore::new(4));
        let ports = PortProcessService::new(
            terminal.clone(),
            slots.clone(),
            PortMarkerRepository::open(fixture.path()),
        )
        .unwrap();
        assert!(
            ports
                .running_wsl_distributions()
                .await
                .unwrap()
                .contains(&name)
        );
        ports.shutdown();
        ports.wait_for_shutdown().await;
        let db = Persistence::initialize(&fixture.path().join("isolated.sqlite"), true)
            .await
            .expect("create isolated application database");
        assert!(db.is_available());
        let files = FileBrowserService::new(terminal.clone());
        let scope = files.open_computer_scope(&format!("wsl:{name}")).unwrap();
        let scratch = tempfile::tempdir_in(Path::new(&scope.display_path).join("tmp")).unwrap();
        let directory = files
            .resolve_directory_path(&scope.initial_ref, scratch.path().to_str().unwrap())
            .unwrap();
        let path = scratch.path().join("示例.txt");
        std::fs::write(&path, b"file").unwrap();
        for action in [RecycleBinAction::Restore, RecycleBinAction::Purge] {
            let file = files
                .list_entries(&directory.directory_ref)
                .unwrap()
                .entries
                .remove(0);
            assert_eq!(file.name, "示例.txt");
            let result = files.trash(&[file.entry_ref]).unwrap();
            assert!(!path.exists());
            let record = files.recovery_record(&result.recovery_ids[0]).unwrap();
            assert!(record.stored.starts_with(scratch.path()));
            db.save_file_recovery(&record).await.unwrap();
            let mut records = db.load_file_recoveries(None).await.unwrap();
            files.include_session_recoveries(&mut records);
            assert_eq!(records.len(), 1);
            let items = recycle_bin::list(records).unwrap();
            let item = items.iter().find(|item| item.id == record.id).unwrap();
            assert_eq!(item.size_bytes, Some(4));
            assert_eq!(item.name, "示例.txt");
            // A new service exercises persisted metadata, as after a restart.
            let fresh = if action == RecycleBinAction::Restore {
                files.clone()
            } else {
                FileBrowserService::new(terminal.clone())
            };
            recycle_bin::change(
                ChangeRecycleBinRequest {
                    ids: result.recovery_ids,
                    action,
                    confirmed: true,
                },
                fresh,
                db.clone(),
                slots.clone(),
                tasks.clone(),
            )
            .await
            .unwrap();
            assert!(db.list_file_recoveries().await.unwrap().is_empty());
            assert_eq!(path.exists(), action == RecycleBinAction::Restore);
        }
        db.pool_handle().unwrap().close().await;
    }
}
