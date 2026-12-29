use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager, Runtime};
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{
        NotificationSetting, ToastFailedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier,
    },
    Win32::{
        Foundation::{ERROR_NOT_FOUND, PROPERTYKEY},
        System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, StructuredStorage::PROPVARIANT,
        },
        UI::Shell::{
            FOLDERID_Programs, IShellLinkW, PropertiesSystem::IPropertyStore, SHCNE_CREATE,
            SHCNF_FLUSH, SHCNF_PATHW, SHChangeNotify, ShellLink,
        },
    },
    core::{GUID, HSTRING, IInspectable, Interface, PCWSTR},
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

use super::file_manager::known_folder;
use crate::tasks::{TaskCompletion, TaskCompletionNavigation, TaskCompletionTarget, TaskRegistry};

const ACTIVATED_EVENT: &str = "task-completion-activated";

pub(crate) fn install<R: Runtime>(
    registry: &TaskRegistry,
    app: AppHandle<R>,
    settings: Arc<crate::infrastructure::task_notification_settings::NotificationSettingsFile>,
) {
    let app = Arc::new(app);
    registry.set_completion_sink(move |completion| {
        if !settings.enabled(&completion.target) {
            return;
        }
        let host = Arc::downgrade(&app);
        if let Err(error) = app.run_on_main_thread(move || {
            let Some(host) = host.upgrade() else { return };
            if let Err(error) = show(&host, completion) {
                tracing::warn!(%error, "unable to send task completion notification");
            }
        }) {
            tracing::warn!(%error, "unable to queue task completion notification");
        }
    });
}

fn show<R: Runtime>(
    app: &Arc<AppHandle<R>>,
    completion: TaskCompletion,
) -> Result<(), Box<dyn std::error::Error>> {
    let notifier = registered_notifier(app)?;
    let setting = notifier.Setting()?;
    if setting != NotificationSetting::Enabled {
        tracing::info!(setting = setting.0, "Windows notifications are disabled");
        return Ok(());
    }
    let (title, body) = match &completion.target {
        TaskCompletionTarget::Agent { .. } => ("Agent 任务已完成", "点击打开对应会话"),
        TaskCompletionTarget::Team { task_id: Some(_), .. } => ("群组任务有新进展", "点击查看对应的执行记录"),
        TaskCompletionTarget::Team { .. } => ("群组有新消息", "点击查看原消息"),
        TaskCompletionTarget::CloudDocuments => ("云文档同步已完成", "点击打开云文档"),
        TaskCompletionTarget::KnowledgeDocument { .. } => {
            ("知识库文档处理完成", "点击查看处理记录")
        }
    };
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(format!(
        r#"<toast duration="short"><visual><binding template="ToastGeneric"><text>{title}</text><text>{body}</text></binding></visual><audio src="ms-winsoundevent:Notification.Default"/></toast>"#,
    )))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    let host = Arc::downgrade(app);
    // The callback carries the original typed target. No URL from the OS or
    // WebView is used as a navigation destination.
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
        move |_, _| {
            let Some(app) = host.upgrade() else {
                return Ok(());
            };
            let host = host.clone();
            let completion = completion.clone();
            let _ = app.run_on_main_thread(move || {
                let Some(app) = host.upgrade() else { return };
                let Some(navigation) = app.try_state::<TaskCompletionNavigation>() else {
                    return;
                };
                if navigation.activate(completion).is_err() {
                    // The same wake delivers a retry warning through the main
                    // window. Never replace a prior unacknowledged request.
                    tracing::warn!("task navigation busy, user retry requested");
                }
                crate::app_lifecycle::restore(&app);
                // On tray resume the new WebView may not have subscribed yet.
                // The consumer also pulls the pending activation when mounting.
                let _ = app.emit_to("main", ACTIVATED_EVENT, ());
            });
            Ok(())
        },
    ))?;
    toast.Failed(&TypedEventHandler::<ToastNotification, ToastFailedEventArgs>::new(|_, args| {
        if let Some(args) = args.as_ref() {
            tracing::warn!(status = ?args.ErrorCode(), "Windows rejected task completion notification");
        }
        Ok(())
    }))?;
    notifier.Show(&toast)?;
    Ok(())
}

fn registered_notifier<R: Runtime>(
    app: &AppHandle<R>,
) -> Result<ToastNotifier, Box<dyn std::error::Error>> {
    let app_id = HSTRING::from(app.config().identifier.as_str());
    let resolve = || {
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&app_id)?;
        notifier.Setting()?;
        Ok::<_, windows::core::Error>(notifier)
    };
    match resolve() {
        Ok(notifier) => Ok(notifier),
        Err(error) if error.code() == ERROR_NOT_FOUND.to_hresult() => {
            // The installer registers its own identity. A portable executable
            // needs that association before Windows can deliver its toast.
            register_shortcut(app)?;
            Ok(ToastNotificationManager::CreateToastNotifierWithId(
                &app_id,
            )?)
        }
        Err(error) => Err(error.into()),
    }
}

fn register_shortcut<R: Runtime>(app: &AppHandle<R>) -> Result<(), Box<dyn std::error::Error>> {
    let id = app.config().identifier.as_str();
    if !id
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "AppUserModelID is invalid",
        )
        .into());
    }
    let programs = known_folder(&FOLDERID_Programs).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Windows Programs folder is unavailable",
        )
    })?;
    let shortcut = programs.join(format!("Aier Notifications ({id}).lnk"));
    let executable = HSTRING::from(std::env::current_exe()?.as_os_str());
    let shortcut = HSTRING::from(shortcut.as_os_str());
    let current_user = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = current_user.create_subkey(format!(r"Software\Classes\AppUserModelId\{id}"))?;
    if key.get_value::<String, _>("DisplayName").is_err() {
        key.set_value(
            "DisplayName",
            &app.config().product_name.as_deref().unwrap_or("Aier"),
        )?;
    }

    // SAFETY: Tauri's UI thread owns the COM apartment. The shell link and
    // property store are locally owned. Both PCWSTRs are terminated HSTRINGs.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(PCWSTR(executable.as_ptr()))?;
        let store: IPropertyStore = link.cast()?;
        // System.AppUserModel.ID
        let key = PROPERTYKEY {
            fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
            pid: 5,
        };
        store.SetValue(&key, &PROPVARIANT::from(id))?;
        store.Commit()?;
        let file: IPersistFile = link.cast()?;
        file.Save(PCWSTR(shortcut.as_ptr()), true)?;
        SHChangeNotify(
            SHCNE_CREATE,
            SHCNF_PATHW | SHCNF_FLUSH,
            Some(shortcut.as_ptr().cast()),
            None,
        );
    }
    Ok(())
}
