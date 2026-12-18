//! The commands of the update checks and the in-app installation
//! (`docs/roadmaps/09-updates.md`, stage 2). The window learns them with the
//! stage 3; they are registered and callable meanwhile.
//!
//! Every status command returns the full [`UpdateStatusDto`] so the card and
//! the bubble are always driven by one snapshot. Check failures are reported
//! as stable codes inside the DTO, never as command rejections, so the
//! window maps them to fixed locale keys instead of showing raw backend
//! text. The install commands drive the backend pipeline from
//! `crate::updates::install`; progress travels through the
//! `update-install-progress` event, and command rejections carry stable code
//! strings ([`InstallErrorKind`]-compatible plus `updates.busy`).

use std::sync::Arc;

use tauri::{AppHandle, State};

use crate::ipc::CommandError;
use crate::state::{App, AppState};
use crate::updates::install::{self, InstallState, UpdateInstallProgressDto};
use crate::updates::state::UpdateStateStore;
use crate::updates::{perform_manual_check, status_snapshot, UpdateStatusDto, UpdatesState};

/// What a rejected install command carries: the stable code first, the text
/// of it for the log.
fn install_error(code: impl Into<String>, message: impl Into<String>) -> CommandError {
    CommandError::new(&code.into(), message, false)
}

/// Read the current update state without starting a check. The cached
/// release from a previous process is probed and broadcast by the
/// scheduler's delayed startup pass instead of here.
#[tauri::command]
pub async fn updates_get_status(
    state: State<'_, AppState>,
    store: State<'_, Arc<UpdateStateStore>>,
    updates: State<'_, Arc<UpdatesState>>,
    install: State<'_, Arc<InstallState>>,
) -> Result<UpdateStatusDto, CommandError> {
    Ok(status_snapshot(
        &state.0.settings(),
        &store,
        &updates,
        &install,
    ))
}

/// Manual "check now": performs a fetch and records the attempt (time and
/// outcome). Like any completed attempt, a manual one moves the periodic
/// schedule base (`lastAttemptAt`) — to itself on success, together with the
/// last success time.
#[tauri::command]
pub async fn updates_check_now(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    store: State<'_, Arc<UpdateStateStore>>,
    updates: State<'_, Arc<UpdatesState>>,
    install: State<'_, Arc<InstallState>>,
) -> Result<UpdateStatusDto, CommandError> {
    let app: Arc<App> = Arc::clone(&state.0);
    let settings = crate::updates::app_settings_source(&app);
    let status = perform_manual_check(&app_handle, &store, &settings, &updates, &install).await;
    // The schedule base may have moved; wake the scheduler so it re-computes
    // the next due time from the fresh check time.
    updates.notify_schedule_changed();
    Ok(status)
}

/// Change the schedule of the update checks: what the command names is
/// changed, what it leaves out stays. The interval is clamped to 1..=7 days.
/// The settings are saved and the window is told through the usual
/// `settingsChanged`; the scheduler wakes and recomputes its deadline.
#[tauri::command]
pub async fn updates_set_schedule(
    state: State<'_, AppState>,
    store: State<'_, Arc<UpdateStateStore>>,
    updates: State<'_, Arc<UpdatesState>>,
    install: State<'_, Arc<InstallState>>,
    startup_check_enabled: Option<bool>,
    periodic_check_enabled: Option<bool>,
    check_interval_days: Option<u32>,
) -> Result<UpdateStatusDto, CommandError> {
    let app: Arc<App> = Arc::clone(&state.0);
    let settings = app.change_settings(true, |settings| {
        if let Some(enabled) = startup_check_enabled {
            settings.updates.startup_check_enabled = enabled;
        }
        if let Some(enabled) = periodic_check_enabled {
            settings.updates.periodic_check_enabled = enabled;
        }
        if let Some(days) = check_interval_days {
            settings.updates.check_interval_days =
                ms_core::models::UpdateSettings::clamp_interval_days(days);
        }
    });
    updates.notify_schedule_changed();
    Ok(status_snapshot(&settings, &store, &updates, &install))
}

/// Hide the update panel for this release version, including after repeated
/// checks and restarts. The card keeps showing the release.
#[tauri::command]
pub async fn updates_dismiss(
    state: State<'_, AppState>,
    store: State<'_, Arc<UpdateStateStore>>,
    updates: State<'_, Arc<UpdatesState>>,
    install: State<'_, Arc<InstallState>>,
    version: String,
) -> Result<UpdateStatusDto, CommandError> {
    store
        .update(|record| record.dismissed_version = Some(version))
        .map_err(CommandError::unknown)?;
    Ok(status_snapshot(
        &state.0.settings(),
        &store,
        &updates,
        &install,
    ))
}

/// Start the in-app update installation: check the latest GitHub release,
/// download and verify the NSIS installer, launch it and coordinate graceful
/// exit. The pipeline runs detached; progress arrives through the
/// `update-install-progress` event, so a dropped invoke promise never
/// cancels a download. Rejections carry stable code strings.
#[tauri::command]
pub async fn updates_install_start(
    app_handle: AppHandle,
    install: State<'_, Arc<InstallState>>,
) -> Result<UpdateInstallProgressDto, CommandError> {
    install::begin_install(&app_handle, &install)
        .await
        .map_err(|code| {
            if code == "busy" {
                install_error("updates.busy", "an update installation is already running")
            } else {
                install_error(
                    format!("updates.{code}"),
                    format!("the update cannot start: {code}"),
                )
            }
        })
}

/// Cancel the running installation while it is still downloading (the modal
/// close button included). Returns the `cancelled` progress, or `None` when
/// nothing cancellable is running anymore.
#[tauri::command]
pub async fn updates_install_cancel(
    install: State<'_, Arc<InstallState>>,
) -> Result<Option<UpdateInstallProgressDto>, CommandError> {
    Ok(install::cancel_install(&install))
}
