//! The main window: made when it is shown, destroyed when the application goes to the tray,
//! and made again when it comes back.
//!
//! A window holds a WebView, which costs tens of megabytes and processes of its own. With
//! `minToTray` on, minimizing or closing the window destroys it: what is left is the core
//! thread and the engines, and the tray brings the window back, made anew and starting from
//! `get_initial_content`.

use std::sync::Arc;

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
            // With minToTray a close is not the end: the window is unloaded and the tray keeps
            // the application.
            if app.settings().min_to_tray {
                api.prevent_close();
                unload(handle, &app);
            }
            // Without it the close goes through, and `Destroyed` ends the application.
        }
        WindowEvent::Resized(_) => {
            if app.is_unloading() {
                return;
            }
            // The size the event carries is no minimized signal (the runtime reads it again
            // from the window): the window is asked what it is.
            match window.is_minimized() {
                Ok(true) => {
                    if app.settings().min_to_tray {
                        unload(handle, &app);
                    }
                }
                Ok(false) => remember(handle, &app),
                Err(error) => log::warn!("The state of the main window is not known: {error}"),
            }
        }
        WindowEvent::Moved(_) => {
            if !app.is_unloading() {
                remember(handle, &app);
            }
        }
        WindowEvent::Destroyed => {
            // The window can no longer end the session it recorded: hotkeys stay suppressed.
            app.input().stop_all_recording();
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
    // The recorder of a window that goes away never gets to end its session: ended here.
    app.input().stop_all_recording();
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
