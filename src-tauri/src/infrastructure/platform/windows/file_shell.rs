use std::io::Read;
use std::path::{Path, PathBuf};

use base64::{Engine, engine::general_purpose::STANDARD};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, ReleaseDC,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Shell::{
    Folder2, FolderItem, FolderItem2, IShellDispatch, IShellItemImageFactory,
    SHCreateItemFromParsingName, SHFILEINFOW, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES,
    SHGetFileInfoW, SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY, Shell,
};
use windows::core::{BSTR, HSTRING, Interface};

use crate::contracts::FileItemDetails;
use crate::error::{AppErrorDto, AppResult};

struct Apartment;

impl Apartment {
    fn open() -> AppResult<Self> {
        // SAFETY: on the bounded file worker, never across an await. Both S_OK and
        // S_FALSE require the same matching CoUninitialize on this thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(shell_error)?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: all local Shell interfaces have already dropped.
        unsafe { CoUninitialize() }
    }
}

fn shell_error(_: windows::core::Error) -> AppErrorDto {
    AppErrorDto::new("file.shell_unavailable", "无法访问 Windows 文件资源管理器")
}

pub(crate) fn open_reply_file(path: &Path, reveal: bool) -> AppResult<()> {
    use windows::Win32::UI::Shell::{
        ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{PCWSTR, w};
    let _apartment = Apartment::open()?;
    let path = HSTRING::from(path.as_os_str());
    let failed = || {
        AppErrorDto::new(
            "ai.reply_file_open_failed",
            "无法打开文件，请检查默认应用或文件资源管理器",
        )
    };
    // SAFETY: caller pins the verified ancestry and file. The UTF-16 path lives through
    // these synchronous calls. The single absolute PIDL is released even on failure.
    unsafe {
        if reveal {
            let item = ILCreateFromPathW(&path);
            if item.is_null() {
                return Err(failed());
            }
            let result = SHOpenFolderAndSelectItems(item, None, 0);
            ILFree(Some(item));
            result.map_err(|_| failed())
        } else {
            let result = ShellExecuteW(
                None,
                w!("open"),
                &path,
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
            (result.0 as isize > 32).then_some(()).ok_or_else(failed)
        }
    }
}

fn pinned(shell: &IShellDispatch) -> windows::core::Result<Vec<(PathBuf, FolderItem)>> {
    // SAFETY: all objects and VARIANT inputs are owned in this apartment.
    unsafe {
        let items = shell
            .NameSpace(&"shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}".into())?
            .Items()?;
        let property = BSTR::from("System.Home.IsPinned");
        let mut result = Vec::new();
        for index in 0..items.Count()?.min(512) {
            let Ok(item) = items.Item(&index.into()) else {
                continue;
            };
            if !item.IsFolder().is_ok_and(|value| value.as_bool()) {
                continue;
            }
            let pinned = item.cast::<FolderItem2>()?.ExtendedProperty(&property)?;
            if bool::try_from(&pinned).unwrap_or(false)
                && let Ok(value) = item.Path()
                && let Ok(path) = String::try_from(&value)
                && Path::new(&path).is_absolute()
            {
                result.push((PathBuf::from(path), item));
            }
        }
        Ok(result)
    }
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let path_key = |path: &Path| {
        path.to_string_lossy()
            .trim_end_matches('\\')
            .replacen(r"\\wsl$\", r"\\wsl.localhost\", 1)
    };
    let (a, b) = (path_key(a), path_key(b));
    if a.starts_with(r"\\") {
        a == b
    } else {
        a.eq_ignore_ascii_case(&b)
    }
}

pub(crate) fn favorites(change: Option<(PathBuf, bool)>) -> AppResult<Vec<String>> {
    // 'pintohome' can toggle a pin. Serialize the read/modify/read sequence.
    static LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
    let _guard = LOCK.lock();
    let _apartment = Apartment::open()?;
    // SAFETY: the CLSID is the local Explorer automation server, used only on this STA.
    let shell: IShellDispatch =
        unsafe { CoCreateInstance(&Shell, None, CLSCTX_INPROC_SERVER) }.map_err(shell_error)?;
    let mut entries = pinned(&shell).map_err(shell_error)?;
    if let Some((path, pin)) = change {
        let found = entries.iter().find(|(p, _)| same_folder(p, &path));
        if pin != found.is_some() {
            // SAFETY: pin only a host-resolved directory. Unpin only the exact live
            // Quick Access item. No user input is interpreted as a command or verb.
            unsafe {
                if let Some((_, item)) = found {
                    item.InvokeVerb(&"unpinfromhome".into())
                } else {
                    let target: Folder2 = shell
                        .NameSpace(&path.to_string_lossy().as_ref().into())
                        .and_then(|folder| folder.cast())
                        .map_err(shell_error)?;
                    target
                        .Self_()
                        .and_then(|item| item.InvokeVerb(&"pintohome".into()))
                }
            }
            .map_err(shell_error)?;
            for attempt in 0..8 {
                if attempt != 0 {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                }
                entries = pinned(&shell).map_err(shell_error)?;
                if entries.iter().any(|(p, _)| same_folder(p, &path)) == pin {
                    break;
                }
            }
            if entries.iter().any(|(p, _)| same_folder(p, &path)) != pin {
                return Err(AppErrorDto::new(
                    "file.favorite_sync_failed",
                    "Windows 快速访问尚未确认更改，请刷新收藏夹",
                ));
            }
        }
    }
    Ok(entries
        .into_iter()
        .map(|(p, _)| p.to_string_lossy().into_owned())
        .collect())
}

pub(crate) fn details(path: &Path, len: u64) -> AppResult<FileItemDetails> {
    let _apartment = Apartment::open()?;
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let file_name = HSTRING::from(path.file_name().unwrap_or_default());
    let mut info = SHFILEINFOW::default();
    // SAFETY: USEFILEATTRIBUTES asks for the registered localized type, without
    // resolving shortcut targets. The output buffer lives for the entire call.
    let result = unsafe {
        SHGetFileInfoW(
            &file_name,
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
        )
    };
    let name = info.szTypeName;
    let type_name = (result != 0 && name[0] != 0).then(|| {
        String::from_utf16_lossy(&name[..name.iter().position(|v| *v == 0).unwrap_or(name.len())])
    });
    let thumbnail_url = match extension.as_str() {
        "svg" if len <= 128 * 1024 => svg_image(path),
        "lnk" | "ink" => shell_image(path, true),
        "png" | "jpg" | "jpeg" | "jfif" | "bmp" | "gif" | "webp" | "avif" | "heic" | "heif"
        | "tiff" | "tif" | "svg" | "mp4" | "mov" | "mkv" | "m4v" | "avi" | "wmv" | "mpg"
        | "mpeg" | "webm" | "flv" | "3gp" | "ico" => shell_image(path, false),
        _ => None,
    };
    Ok(FileItemDetails {
        type_name,
        thumbnail_url,
    })
}

fn svg_image(path: &Path) -> Option<String> {
    // Render only as an isolated <img> source; never inject markup into the DOM.
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(128 * 1024 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= 128 * 1024)
        .then(|| format!("data:image/svg+xml;base64,{}", STANDARD.encode(bytes)))
}

fn shell_image(path: &Path, icon: bool) -> Option<String> {
    let path = HSTRING::from(path.as_os_str());
    let flags = if icon {
        SIIGBF_ICONONLY
    } else {
        SIIGBF_THUMBNAILONLY
    };
    // SAFETY: Shell returns an owned bitmap. Copy its pixels synchronously before
    // deleting the handle, including when decoding fails.
    let (width, height, mut pixels) = unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None).ok()?;
        let bitmap = factory.GetImage(SIZE { cx: 80, cy: 80 }, flags).ok()?;
        let data = bitmap_pixels(bitmap);
        let _ = DeleteObject(bitmap.into());
        data?
    };
    let opaque = pixels.chunks_exact(4).all(|p| p[3] == 0);
    for p in pixels.chunks_exact_mut(4) {
        p.swap(0, 2);
        if opaque {
            p[3] = 255;
        }
    }
    let mut png_data = Vec::new();
    let mut encoder = png::Encoder::new(&mut png_data, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder
        .write_header()
        .ok()?
        .write_image_data(&pixels)
        .ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        STANDARD.encode(png_data)
    ))
}

fn bitmap_pixels(bitmap: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    let mut bm = BITMAP::default();
    // SAFETY: the handle is live and the buffer is one complete BITMAP.
    if unsafe {
        GetObjectW(
            bitmap.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut bm).cast()),
        )
    } == 0
        || !(1..=128).contains(&bm.bmWidth)
        || !(1..=128).contains(&bm.bmHeight)
    {
        return None;
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bm.bmWidth,
            biHeight: -bm.bmHeight,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; (bm.bmWidth * bm.bmHeight * 4) as usize];
    // SAFETY: 32-bit rows are DWORD aligned; buffer dimensions were checked
    // above. Always release the borrowed screen DC on this same thread.
    let lines = unsafe {
        let dc = GetDC(None);
        if dc.is_invalid() {
            return None;
        }
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            bm.bmHeight as u32,
            Some(pixels.as_mut_ptr().cast()),
            &raw mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        lines
    };
    (lines == bm.bmHeight).then_some((bm.bmWidth as u32, bm.bmHeight as u32, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::ChangeFileFavoriteRequest;
    use crate::modules::{file_browser::FileBrowserService, terminal::TerminalService};
    use crate::tasks::TaskRegistry;

    #[test]
    #[ignore = "reads only a dedicated Windows fixture and system Quick Access"]
    fn file_views_native_metadata() {
        let dir = PathBuf::from(std::env::var("TOOLBOX_VIEWS_FIXTURE").unwrap());
        let pins = favorites(None).unwrap();
        eprintln!("Windows pinned directories: {}", pins.len());
        let service =
            FileBrowserService::new(TerminalService::new(TaskRegistry::default()).unwrap());
        assert!(service.file_item_details("unknown").is_err());
        assert!(
            service
                .file_favorites(Some(ChangeFileFavoriteRequest::Pin {
                    entry_ref: "unknown".into()
                }))
                .is_err()
        );
        let drive = service.open_computer_scope("D").unwrap();
        let location = service
            .resolve_directory_path(&drive.initial_ref, dir.to_str().unwrap())
            .unwrap();
        assert!(service.file_item_details(&location.directory_ref).is_err());
        let entries = service
            .list_entries(&location.directory_ref)
            .unwrap()
            .entries;
        assert!(entries.len() >= 4);
        for entry in entries {
            let info = service.file_item_details(&entry.entry_ref).unwrap();
            eprintln!(
                "{} {:?} thumbnail={}",
                entry.name,
                info.type_name,
                info.thumbnail_url.is_some()
            );
            assert!(info.type_name.is_some());
            if entry.name.ends_with(".txt") {
                assert!(info.thumbnail_url.is_none());
            } else {
                assert!(
                    info.thumbnail_url
                        .as_deref()
                        .is_some_and(|url| url.starts_with("data:image/"))
                );
            }
        }
    }

    #[test]
    #[ignore = "temporarily pins only a new private test folder in Windows Quick Access"]
    fn file_views_native_pin_roundtrip() {
        let dir = tempfile::Builder::new()
            .prefix("views-pin-")
            .tempdir_in(std::env::var("TOOLBOX_VIEWS_ROOT").unwrap())
            .unwrap();
        let path = dir.path().to_str().unwrap().to_owned();
        let service =
            FileBrowserService::new(TerminalService::new(TaskRegistry::default()).unwrap());
        let drive = service.open_computer_scope("D").unwrap();
        let location = service
            .resolve_directory_path(&drive.initial_ref, &path)
            .unwrap();
        let before = service.file_favorites(None).unwrap();
        assert!(!before.contains(&path));
        let pin = ChangeFileFavoriteRequest::Pin {
            entry_ref: location.directory_ref,
        };
        let result = service
            .file_favorites(Some(pin.clone()))
            .and_then(|_| service.file_favorites(Some(pin)));
        let after = service
            .file_favorites(Some(ChangeFileFavoriteRequest::Unpin {
                path: path.clone(),
            }))
            .unwrap();
        assert_eq!(after, before);
        assert!(result.unwrap().contains(&path));
    }
}
