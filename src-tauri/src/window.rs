//! The main window: made when it is shown, destroyed when the application goes to the tray,
//! and made again when it comes back.
//!
//! A window holds a WebView, which costs tens of megabytes and processes of its own. When it
//! goes to the tray — a close or a minimize the settings send there — it is destroyed: what is
//! left is the core thread and the engines, and the tray brings the window back, made anew and
//! starting from `get_initial_content`.

use std::sync::Arc;

use ms_core::models::CloseAction;
use tauri::{AppHandle, Manager, WebviewWindow, WebviewWindowBuilder, Window, WindowEvent};

use crate::shutdown;
use crate::state::{App, AppState};

/// The label of the main window, in `tauri.conf.json` and here.
pub const MAIN: &str = "main";

/// What Tauri reports of a window: the main one is the only one there is.
pub fn on_event(window: &Window, event: &WindowEvent) {
    if window.label() != MAIN {
        return;
    }
    let handle = window.app_handle();
    let Some(app) = handle.try_state::<AppState>() else {
        return;
    };
    let app = app.0.clone();
    if app.is_shutting_down() {
        return;
    }

    match event {
        WindowEvent::CloseRequested { api, .. } => {
            // A close is what the settings say it is: to the tray, a minimize to the taskbar,
            // or the end.
            match app.settings().close_action {
                CloseAction::Tray => {
                    api.prevent_close();
                    unload(handle, &app);
                }
                CloseAction::Minimize => {
                    api.prevent_close();
                    minimize_to_the_taskbar(window, &app);
                }
                // The close goes through, and `Destroyed` ends the application.
                CloseAction::Exit => {}
            }
        }
        WindowEvent::Resized(_) => {
            if app.is_unloading() {
                return;
            }
            // The size the event carries is no minimized signal (the runtime reads it again
            // from the window): the window is asked what it is.
            match window.is_minimized() {
                Ok(true) => {
                    // The minimize a close asked for stays on the taskbar whatever the
                    // settings say of minimizing; every other one goes to the tray when the
                    // settings say so.
                    if !app.is_taskbar_minimize() && !app.settings().minimize_to_taskbar {
                        unload(handle, &app);
                    }
                }
                Ok(false) => {
                    app.end_taskbar_minimize();
                    remember(handle, &app);
                }
                Err(error) => log::warn!("The state of the main window is not known: {error}"),
            }
        }
        WindowEvent::Moved(_) => {
            if !app.is_unloading() {
                remember(handle, &app);
            }
        }
        WindowEvent::Focused(focused) => {
            if !*focused {
                // The keys go to another window now: no text field of ours holds them, and a
                // session the window was recording can no longer be ended by its recorder.
                app.input().set_text_input_active(false);
                app.input().stop_all_recording();
            }
        }
        WindowEvent::Destroyed => {
            // The window can no longer end the session it recorded: hotkeys stay suppressed.
            app.input().stop_all_recording();
            // Nor can it say that its text fields let go of the keys: said here.
            app.input().set_text_input_active(false);
            if !app.end_unload() {
                // Closed for good: the application ends with its window.
                shutdown::start(handle.clone());
            } else if app.take_reopen() {
                // Asked for while it was on its way to the tray. Made again off this event,
                // which is still on the window that is gone.
                let handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    tauri::async_runtime::spawn_blocking(move || show(&handle)).await
                });
            }
        }
        _ => {}
    }
}

/// Shows the window: the one there is, or a new one when the application was in the tray.
pub fn show(handle: &AppHandle) {
    let Some(app) = handle.try_state::<AppState>() else {
        return;
    };
    let app = app.0.clone();
    if app.is_shutting_down() {
        return;
    }
    if app.is_unloading() {
        // On its way to the tray this moment: it is made again once it is gone.
        app.request_reopen();
        return;
    }
    match handle.get_webview_window(MAIN) {
        Some(window) => {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
        None => {
            if let Err(error) = create(handle, &app) {
                log::error!("The main window could not be made: {error}");
            }
        }
    }
}

/// Minimizes the window to the taskbar, as a close that says so asks. One minimize can report
/// itself through more than one `Resized`, so the mark stays on until the window is back, and
/// every `Resized` of the minimized window lets it be.
fn minimize_to_the_taskbar(window: &Window, app: &Arc<App>) {
    app.begin_taskbar_minimize();
    if let Err(error) = window.minimize() {
        log::warn!("The main window could not be minimized: {error}");
        app.end_taskbar_minimize();
    }
}

/// Writes down where the window is and how big, for the next time it is made. A window that is
/// maximized or minimized keeps the place and the size it had when it was neither: those are
/// what it comes back to. Nothing is written to disk here; the settings are saved at exit.
pub fn remember_geometry(window: &WebviewWindow, app: &App) {
    let (Ok(maximized), Ok(minimized), Ok(scale)) = (
        window.is_maximized(),
        window.is_minimized(),
        window.scale_factor(),
    ) else {
        return;
    };
    app.edit_settings(|settings| {
        settings.window_is_maximized = maximized;
        if maximized || minimized {
            return;
        }
        if let Ok(size) = window.inner_size() {
            let size = size.to_logical::<f64>(scale);
            if size.width >= 1.0 && size.height >= 1.0 {
                settings.window_size = vec![size.width, size.height];
            }
        }
        if let Ok(position) = window.outer_position() {
            let position = position.to_logical::<f64>(scale);
            settings.window_position = vec![position.x, position.y];
        }
    });
}

fn remember(handle: &AppHandle, app: &App) {
    if let Some(window) = handle.get_webview_window(MAIN) {
        remember_geometry(&window, app);
    }
}

/// Destroys the window to leave the room to the tray. Where it was is written down first.
fn unload(handle: &AppHandle, app: &Arc<App>) {
    if !app.begin_unload() {
        return;
    }
    let Some(window) = handle.get_webview_window(MAIN) else {
        app.end_unload();
        return;
    };
    // The recorder of a window that goes away never gets to end its session: ended here, and
    // its text fields let go of the keys with it.
    app.input().stop_all_recording();
    app.input().set_text_input_active(false);
    remember_geometry(&window, app);
    // Out of sight at once, for a close: what is left of it is destroyed a moment later.
    let _ = window.hide();

    // A window is not destroyed on the thread of the event loop, which is where its events
    // arrive: it is done from another thread.
    let app = Arc::clone(app);
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = window.destroy() {
            log::error!("The main window could not be unloaded: {error}");
            app.end_unload();
            let _ = window.show();
        }
    });
}

/// Makes the window as `tauri.conf.json` describes it, where it was the last time, and shows
/// it.
fn create(handle: &AppHandle, app: &App) -> Result<WebviewWindow, Box<dyn std::error::Error>> {
    let settings = app.settings();
    let config = handle
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == MAIN)
        .cloned()
        .ok_or("there is no `main` window in tauri.conf.json")?;
    let mut builder = WebviewWindowBuilder::from_config(handle, &config)?;
    if let [width, height] = settings.window_size.as_slice() {
        if *width > 0.0 && *height > 0.0 {
            builder = builder.inner_size(*width, *height);
        }
    }

    // Where it was, when that is on a screen. In the middle otherwise, as the fork placed a
    // window whose place was gone.
    let position = match settings.window_position.as_slice() {
        [x, y] if on_a_monitor(handle, *x, *y) => Some((*x, *y)),
        _ => None,
    };
    builder = match position {
        Some((x, y)) if !settings.window_is_maximized => builder.position(x, y),
        _ => builder.center(),
    };
    let window = builder.build()?;
    if settings.window_is_maximized {
        let _ = window.maximize();
    }
    let _ = window.show();
    let _ = window.set_focus();
    log::info!("The main window is shown");
    Ok(window)
}

/// Whether a point, in logical pixels, is on one of the screens. The scales of the screens are
/// not known before there is a window on them: the primary screen's is taken for all.
fn on_a_monitor(handle: &AppHandle, x: f64, y: f64) -> bool {
    let Ok(monitors) = handle.available_monitors() else {
        return false;
    };
    let scale = handle
        .primary_monitor()
        .ok()
        .flatten()
        .map_or(1.0, |monitor| monitor.scale_factor());
    let (x, y) = (x * scale, y * scale);
    monitors.iter().any(|monitor| {
        let (origin, size) = (monitor.position(), monitor.size());
        let inside = |point: f64, start: i32, length: u32| {
            point >= f64::from(start) && point <= f64::from(start) + f64::from(length)
        };
        inside(x, origin.x, size.width) && inside(y, origin.y, size.height)
    })
}
