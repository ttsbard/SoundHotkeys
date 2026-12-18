//! How the application ends, whoever asks for it: the tray, the last window, or the system.
//!
//! The engines are stopped in the order the `before-quit` of the fork had, on the thread of the
//! core, which owns the playback engine ([`Core::shutdown`]): the launches that started are
//! committed, the playback state is written at once, every sound stops, the push to talk keys
//! are let go, and the keyboard hook is stopped. Then the settings are saved, with the place
//! the window was last seen in, and the process ends.
//!
//! Before any of it the window, while there is one, hands over what it still holds of the
//! settings that is not saved ([`window::flush`](crate::window::flush)): with the webview gone,
//! or the engines stopped, it could not.
//!
//! # The window that leaves for the tray, and the exit asked for on its way
//!
//! A window that leaves for the tray is destroyed, not hidden ([`window`](crate::window)). The
//! runtime asks to end the process the moment its last window is destroyed. On Windows, all on
//! the thread of the event loop, one right after the other:
//!
//! 1. `CloseRequested` — the cross of the title bar or Alt+F4. The close is kept from going
//!    through; the window is asked to hand over what it holds, and is destroyed.
//! 2. `Destroyed` — the window is gone. [`window_gone`] runs here, while it is still known why
//!    it went: the flag of the unloading is taken away here, and is nothing to go by after.
//! 3. `ExitRequested`, with no code — the runtime's own, for its last window being gone.
//!    [`exit_requested`] tells it from an exit that is asked for: when the window went to the
//!    tray it is not let through, and nothing is stopped. The application ends only when
//!    something asks it to — "Close" of the tray, a close that says exit, or a window that is
//!    gone for good.
//!
//! An `ExitRequested` with a code is the application's own: `AppHandle::exit`, once it stopped.
//! That one goes through.
//!
//! A shutdown of Windows itself does not come this way: the window toolkit ends the process
//! where it stands when Windows ends the session, and none of this runs.

use std::sync::Arc;

use tauri::{AppHandle, Manager};

use crate::state::{App, AppState};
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

    // The update scheduler stops with the application: no scheduled check or
    // install probe runs while the engines are being stopped.
    if let Some(updates) = handle.try_state::<crate::updates::UpdatesShutdown>() {
        updates.inner().0.cancel();
    }

    // What the window still holds that is not saved is written before anything is stopped:
    // with the engines stopped, or the webview gone, it could not be. The window has nothing
    // to hand over once it is gone.
    if !window::flush(&handle, &app).await {
        log::warn!("The main window did not hand over what it held before the stop");
    }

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

/// What follows the main window being gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AfterWindowGone {
    /// It left for the tray, and the application stays. With `true`, the window was asked for
    /// while it was on its way, and is to be made again.
    Tray { reopen: bool },
    /// Closed for good: the application ends with its window.
    Exit,
    /// The application is stopping already: nothing more is done here.
    Stopping,
}

/// The main window is gone (`Destroyed`): the recording it still held is ended, and what
/// follows is said.
pub(crate) fn window_gone(app: &App) -> AfterWindowGone {
    if app.is_shutting_down() {
        return AfterWindowGone::Stopping;
    }
    // The window can no longer end the session it recorded: hotkeys stay suppressed. Nor can
    // it say that its text fields let go of the keys: said here.
    app.input().stop_all_recording();
    app.input().set_text_input_active(false);
    if app.end_unload() {
        // Left for the tray. The runtime asks for the exit right after this event, and by then
        // the flag that was just taken away says nothing: that it is this leaving is said here.
        app.expect_tray_exit();
        AfterWindowGone::Tray {
            reopen: app.take_reopen(),
        }
    } else {
        AfterWindowGone::Exit
    }
}

/// What the run loop does with a request to exit the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExitVerdict {
    /// Let through: the application stopped, and this is it ending the process.
    Release,
    /// Not let through, and nothing else is done.
    Prevent,
    /// Not let through, and the application stops: it ends the process itself once it did.
    Stop,
}

/// What a request to exit is (`RunEvent::ExitRequested`). Without a code it is the runtime's
/// own, for its last window being destroyed or for the system ending things; with one, it is
/// `AppHandle::exit`.
pub(crate) fn exit_requested(app: &App, code: Option<i32>) -> ExitVerdict {
    // The window just left for the tray: the runtime asks for the end of the process because
    // its last window is gone, and that leaving is all there was to it.
    if code.is_none() && app.take_tray_exit() {
        return ExitVerdict::Prevent;
    }
    if app.is_shutting_down() {
        // Stopping already — once, whoever asks — and it ends the process itself once it
        // stopped. A request that comes meanwhile does not cut that short.
        return if code.is_some() {
            ExitVerdict::Release
        } else {
            ExitVerdict::Prevent
        };
    }
    ExitVerdict::Stop
}
