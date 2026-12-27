use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::{
    error::AppResult,
    infrastructure::{
        self, database::Persistence, desktop_profile::DesktopProfile, logging::LogRuntime,
    },
    modules::ui_performance::{native_stage, process_started_at},
};
use uuid::Uuid;

pub(super) struct StartupStorage {
    pub(super) app_data: PathBuf,
    pub(super) profile: DesktopProfile,
    pub(super) log_runtime: Option<LogRuntime>,
    pub(super) restoration: (Option<Uuid>, bool),
    pub(super) persistence: Persistence,
    pub(super) backup: AppResult<Option<Uuid>>,
}

pub(super) fn open(app_data: PathBuf, bindings_duration: Duration) -> AppResult<StartupStorage> {
    let profile = DesktopProfile::open(&app_data)?;
    infrastructure::developer_diagnostics::restore(&app_data);
    infrastructure::developer_diagnostics::install_panic_hook();
    let log_runtime = infrastructure::logging::initialize(&app_data.join("logs"));
    tracing::info!(target: "app::performance", stage = "bindings", duration_ms = bindings_duration.as_millis() as u64, "native startup stage");
    native_stage("before_persistence", process_started_at());
    let started = Instant::now();
    #[cfg(windows)]
    let restoration = {
        use infrastructure::database::archive_restore;
        let id = archive_restore::apply_pending(&profile)?;
        (id, archive_restore::review_needed(&app_data)?)
    };
    #[cfg(not(windows))]
    let restoration = (None, false);

    let (database, create) = profile.database()?;
    let persistence = tauri::async_runtime::block_on(Persistence::initialize(&database, create))?;
    if let Err(error) = profile.record_initialized() {
        tauri::async_runtime::block_on(persistence.close());
        return Err(error);
    }
    let backup = profile.pending_backup().and_then(|id| {
        if let Some(id) = id {
            tauri::async_runtime::block_on(persistence.create_manual_backup(&database, id))?;
            profile.clear_backup_request()?;
        }
        Ok(id)
    });
    native_stage("persistence", started);
    Ok(StartupStorage {
        app_data,
        profile,
        log_runtime,
        restoration,
        persistence,
        backup,
    })
}
