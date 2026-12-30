use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager, Runtime};
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{
        NotificationSetting, ToastFailedEventArgs, ToastNotification, ToastNotificationManager,
        ToastNotifier,
    },
    Win32::Foundation::ERROR_NOT_FOUND,
    core::{HSTRING, IInspectable},
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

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
    let config = app.config();
    let Some(notifier) = registered_notifier(
        &config.identifier,
        config.product_name.as_deref().unwrap_or("Aier"),
    )?
    else {
        return Ok(());
    };
    let (title, body) = match &completion.target {
        TaskCompletionTarget::Agent { .. } => ("Agent 任务已完成", "点击打开对应会话"),
        TaskCompletionTarget::Team {
            task_id: Some(_), ..
        } => ("群组任务有新进展", "点击查看对应的执行记录"),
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

fn registered_notifier(
    id: &str,
    display_name: &str,
) -> Result<Option<ToastNotifier>, Box<dyn std::error::Error>> {
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(id))?;
    match notifier.Setting() {
        Ok(NotificationSetting::Enabled) => {}
        Ok(setting) => {
            tracing::info!(setting = setting.0, "Windows notifications are disabled");
            return Ok(None);
        }
        Err(error) if error.code() == ERROR_NOT_FOUND.to_hresult() => {
            // Windows can create the settings entry only after the first Show.
            // Register the main app's name without creating a second Start menu entry.
            register_display_name(id, display_name)?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(Some(notifier))
}

fn register_display_name(id: &str, display_name: &str) -> std::io::Result<()> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "AppUserModelID is invalid",
        ));
    }
    let current_user = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = current_user.create_subkey(format!(r"Software\Classes\AppUserModelId\{id}"))?;
    match key.get_value::<String, _>("DisplayName") {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            key.set_value("DisplayName", &display_name)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires an interactive Windows session with notifications enabled"]
fn first_toast_reaches_history_without_a_start_menu_entry() -> Result<(), Box<dyn std::error::Error>>
{
    let id = format!(
        "com.toolsdesktop.toasttest.{}",
        uuid::Uuid::new_v4().simple()
    );
    let app_id = HSTRING::from(&id);
    let history = ToastNotificationManager::History()?;
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let settings =
        format!(r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\{id}");
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let notifier = registered_notifier(&id, "Aier test")?.ok_or("notifications disabled")?;
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(
            r#"<toast><visual><binding template="ToastGeneric"><text>Aier test</text></binding></visual><audio silent="true"/></toast>"#,
        ))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        toast.SetSuppressPopup(true)?;
        notifier.Show(&toast)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        // Windows may persist the settings key after the toast appears in history.
        // Wait for both before removing this test identity.
        while history.GetHistoryWithId(&app_id)?.Size()? == 0
            || user.open_subkey(&settings).is_err()
        {
            if std::time::Instant::now() >= deadline {
                return Err("Windows did not record the first toast and its settings".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if registered_notifier(&id, "Aier test")?.is_none() {
            return Err("subsequent notifications disabled".into());
        }
        Ok(())
    })();
    history.ClearWithId(&app_id)?;
    for path in [format!(r"Software\Classes\AppUserModelId\{id}"), settings] {
        if let Err(error) = user.delete_subkey(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error.into());
        }
    }
    result
}
