//! How the application ends, whoever asks for it: the tray, the last window, or the system.
//!
//! The engines are stopped in the order the `before-quit` of the fork had, on the thread of the
//! core, which owns the playback engine ([`Core::shutdown`]): the launches that started are
//! committed, the playback state is written at once, every sound stops, the push to talk keys
//! are let go, and the keyboard hook is stopped. Then the settings are saved, with the place
//! the window was last seen in, and the process ends.

use std::sync::Arc;

use tauri::{AppHandle, Manager};

use crate::state::AppState;
use crate::window;

/// Starts the exit from wherever it is asked for. Asking a second time changes nothing.
pub fn start(handle: AppHandle) {
    tauri::async_runtime::spawn(coordinate(handle));
}

async fn coordinate(handle: AppHandle) {
    let Some(app) = handle
        .try_state::<AppState>()
        .map(|state| Arc::clone(&state.0))
    else {
        return;
    };
    // Said once: from here on, whoever asks knows the application is on its way out.
    if !app.begin_shutdown() {
        return;
    }
    log::info!("The application is stopping");

    // Where the window is, for the next start, while there still is one.
    if let Some(window) = handle.get_webview_window(window::MAIN) {
        window::remember_geometry(&window, &app);
    }

    let stopping = Arc::clone(&app);
    let stopped =
        tauri::async_runtime::spawn_blocking(move || stopping.request(|core| core.shutdown()))
            .await;
    match stopped {
        Ok(Ok(())) => {}
        Ok(Err(error)) => log::error!("The core of the application could not be stopped: {error}"),
        Err(error) => log::error!("The thread that stopped the engines was lost: {error}"),
    }

    // A profile whose files could not be backed up is never written.
    if !app.backup_blocked() {
        if let Err(error) = app.storage().save_settings(&app.settings()) {
            log::error!("Settings.json could not be saved: {error}");
        }
    }

    handle.exit(0);
}
