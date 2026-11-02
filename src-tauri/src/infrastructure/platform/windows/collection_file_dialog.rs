use crate::{
    error::AppResult,
    modules::api_collections::{domain::error, files::CollectionFileDialog},
};
use std::path::PathBuf;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            },
            Ole::IOleWindow,
            Threading::GetCurrentProcessId,
        },
        UI::{
            Shell::{
                Common::COMDLG_FILTERSPEC, FDE_OVERWRITE_RESPONSE, FDE_SHAREVIOLATION_RESPONSE,
                FDEOR_DEFAULT, FDESVR_DEFAULT, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST,
                FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS, FOS_OVERWRITEPROMPT,
                FOS_PATHMUSTEXIST, FileOpenDialog, FileSaveDialog, IFileDialog, IFileDialogEvents,
                IFileDialogEvents_Impl, IFileOpenDialog, IFileSaveDialog, IShellItem,
                SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW, WM_CLOSE},
        },
    },
    core::{Interface, Ref, implement, w},
};

pub(crate) fn request_close(hwnd: isize, expected_thread: u32) {
    if hwnd == 0 || expected_thread == 0 {
        return;
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let mut process = 0;
    // SAFETY: these APIs validate the opaque window handle; no pointer is
    // dereferenced. Only the registered window on our dedicated STA is targeted.
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, Some(&mut process));
        if thread == expected_thread && process == GetCurrentProcessId() {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

#[implement(IFileDialogEvents)]
struct DialogEvents {
    control: CollectionFileDialog,
}
impl DialogEvents {
    fn capture(&self, dialog: Ref<IFileDialog>) {
        if let Some(dialog) = dialog.as_ref() {
            if let Ok(window) = dialog.cast::<IOleWindow>() {
                // SAFETY: the callback owns a live dialog reference on this STA.
                if let Ok(hwnd) = unsafe { window.GetWindow() } {
                    let mut process = 0;
                    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
                    if process == unsafe { GetCurrentProcessId() } {
                        self.control.bind_window(hwnd.0 as isize, thread);
                    }
                }
            }
        }
    }
}
#[allow(non_snake_case)]
impl IFileDialogEvents_Impl for DialogEvents_Impl {
    fn OnFileOk(&self, dialog: Ref<IFileDialog>) -> windows::core::Result<()> {
        self.capture(dialog);
        Ok(())
    }
    fn OnFolderChanging(
        &self,
        dialog: Ref<IFileDialog>,
        _folder: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        self.capture(dialog);
        Ok(())
    }
    fn OnFolderChange(&self, dialog: Ref<IFileDialog>) -> windows::core::Result<()> {
        self.capture(dialog);
        Ok(())
    }
    fn OnSelectionChange(&self, dialog: Ref<IFileDialog>) -> windows::core::Result<()> {
        self.capture(dialog);
        Ok(())
    }
    fn OnShareViolation(
        &self,
        dialog: Ref<IFileDialog>,
        _item: Ref<IShellItem>,
    ) -> windows::core::Result<FDE_SHAREVIOLATION_RESPONSE> {
        self.capture(dialog);
        Ok(FDESVR_DEFAULT)
    }
    fn OnTypeChange(&self, dialog: Ref<IFileDialog>) -> windows::core::Result<()> {
        self.capture(dialog);
        Ok(())
    }
    fn OnOverwrite(
        &self,
        dialog: Ref<IFileDialog>,
        _item: Ref<IShellItem>,
    ) -> windows::core::Result<FDE_OVERWRITE_RESPONSE> {
        self.capture(dialog);
        Ok(FDEOR_DEFAULT)
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: paired with this thread's successful CoInitializeEx.
        unsafe { CoUninitialize() };
    }
}
struct Subscription {
    dialog: IFileDialog,
    cookie: u32,
}
impl Drop for Subscription {
    fn drop(&mut self) {
        // SAFETY: the cookie belongs to this live dialog on the same STA.
        let _ = unsafe { self.dialog.Unadvise(self.cookie) };
    }
}
struct ClearWindow(CollectionFileDialog);
impl Drop for ClearWindow {
    fn drop(&mut self) {
        self.0.clear_window();
    }
}

/// Runs on one fresh, application-owned STA, with a reserved global blocking slot.
/// The caller joins that thread before reporting cancellation or a selected file.
pub(crate) fn pick(parent: isize, control: &CollectionFileDialog) -> AppResult<Option<PathBuf>> {
    choose(parent, control, false, false, false)
}
pub(crate) fn script(
    parent: isize,
    control: &CollectionFileDialog,
    export: bool,
) -> AppResult<Option<PathBuf>> {
    choose(parent, control, true, export, false)
}
pub(crate) fn pick_message(
    parent: isize,
    control: &CollectionFileDialog,
) -> AppResult<Option<PathBuf>> {
    choose(parent, control, false, false, true)
}
fn choose(
    parent: isize,
    control: &CollectionFileDialog,
    python: bool,
    export: bool,
    message: bool,
) -> AppResult<Option<PathBuf>> {
    let _window = ClearWindow(control.clone());
    if control.is_cancelled() {
        return Ok(None);
    }
    let failed = || error("file_dialog_failed", "无法打开文件选择窗口，请重试");
    // SAFETY: a fresh STA is used exclusively for this dialog and all its COM
    // interfaces are dropped before Apartment calls CoUninitialize.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok() }
        .map_err(|_| failed())?;
    let _apartment = Apartment;
    let dialog: IFileDialog = if export {
        let save: IFileSaveDialog =
            unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) }
                .map_err(|_| failed())?;
        save.cast().map_err(|_| failed())?
    } else {
        let open: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
                .map_err(|_| failed())?;
        open.cast().map_err(|_| failed())?
    };
    let events: IFileDialogEvents = DialogEvents {
        control: control.clone(),
    }
    .into();
    let cookie = unsafe { dialog.Advise(&events) }.map_err(|_| failed())?;
    let _subscription = Subscription {
        dialog: dialog.cast().map_err(|_| failed())?,
        cookie,
    };
    unsafe {
        let options = dialog.GetOptions().map_err(|_| failed())?;
        dialog
            .SetOptions(
                options
                    | FOS_FORCEFILESYSTEM
                    | if export {
                        FOS_OVERWRITEPROMPT
                    } else {
                        FOS_FILEMUSTEXIST
                    }
                    | FOS_PATHMUSTEXIST
                    | FOS_NOCHANGEDIR
                    | FOS_DONTADDTORECENT
                    | FOS_NODEREFERENCELINKS,
            )
            .map_err(|_| failed())?;
        dialog
            .SetTitle(if export {
                w!("导出 Python 脚本")
            } else if python {
                w!("导入 Python 脚本")
            } else if message {
                w!("选择 WebSocket 二进制文件")
            } else {
                w!("选择请求体文件")
            })
            .map_err(|_| failed())?;
        dialog
            .SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: if python {
                    w!("Python 脚本")
                } else {
                    w!("所有文件")
                },
                pszSpec: if python { w!("*.py") } else { w!("*.*") },
            }])
            .map_err(|_| failed())?;
    }
    if export {
        unsafe {
            dialog
                .SetDefaultExtension(w!("py"))
                .and_then(|()| dialog.SetFileName(w!("collection-request.py")))
        }
        .map_err(|_| failed())?;
    }
    if control.is_cancelled() {
        return Ok(None);
    }
    // SAFETY: parent comes from the live Tauri main window, not WebView input.
    let shown = unsafe { dialog.Show(Some(HWND(parent as *mut core::ffi::c_void))) };
    control.clear_window();
    if control.is_cancelled() {
        return Ok(None);
    }
    if let Err(cause) = shown {
        if cause.code().0 as u32 == 0x800704c7 {
            return Ok(None);
        }
        return Err(failed());
    }
    let item = unsafe { dialog.GetResult() }.map_err(|_| failed())?;
    let raw = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
        .map_err(|_| error("file_scope", "请选择普通本地文件"))?;
    // SAFETY: Shell returns one terminated, CoTaskMem-owned string. Convert it
    // while live and free it on both conversion success and failure.
    let selected = unsafe { raw.to_string() };
    unsafe { CoTaskMemFree(Some(raw.0.cast())) };
    let selected = selected.map_err(|_| error("invalid_file", "文件名无法编码，请选择其他文件"))?;
    Ok(Some(PathBuf::from(selected)))
}
