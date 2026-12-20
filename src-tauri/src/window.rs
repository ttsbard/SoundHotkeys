//! The main window: made when it is shown, destroyed when the application goes to the tray,
//! and made again when it comes back.
//!
//! A window holds a WebView, which costs tens of megabytes and processes of its own. When it
//! goes to a tray — a close or a minimize the settings send there — it is destroyed: what is
//! left is the core thread and the engines, and the tray brings the window back, made anew and
//! starting from `get_initial_content`.
//!
//! What the window still holds that is not saved goes with it when it is destroyed. So it is
//! asked to hand that over first, every time it is about to go away ([`flush`]).
//!
//! The two buttons of the title bar go each by its own answer of the settings, and the close
//! of the system is its own ([`on_close`], [`on_minimize`], [`on_event`]). The "×" button
//! leaves the application in its tray, or ends it, as `close_action` says; the "−" button
//! minimizes on the taskbar, or goes to the tray, as `minimize_to_taskbar` says; and `Alt+F4`
//! and every close of the system end the application, whatever the settings say of the "×".
//! What starts with Windows and is set to begin minimized makes no window at all
//! ([`setup`](crate::setup)).

use std::sync::Arc;
use std::time::Duration;

use ms_core::models::{CloseAction, SettingsData, Theme, DEFAULT_ZOOM};
use ms_core::ports::AppEvent;
use tauri::{
    AppHandle, Emitter, Manager, WebviewWindow, WebviewWindowBuilder, Window, WindowEvent,
};

use crate::shutdown::{self, AfterWindowGone};
use crate::state::{App, AppState};

pub(crate) mod geometry;

/// The label of the main window, in `tauri.conf.json` and here.
pub const MAIN: &str = "main";

/// How long the window is given to hand over what it still holds. A window that answers takes
/// one round trip of its webview; one that has nothing to answer with yet — its page is still
/// loading — or one that hangs is not kept waiting for longer.
const HANDOVER_TIMEOUT: Duration = Duration::from_millis(2000);

/// What the "×" button of the title bar does, by the setting `close_action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnClose {
    /// Destroyed, with the application in its tray.
    Tray,
    /// The end of the application, tray included.
    Exit,
}

/// What becomes of a minimized window: the "−" button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnMinimize {
    /// The window stays on the taskbar.
    Taskbar,
    /// Destroyed, with the application in its tray.
    Tray,
}

pub(crate) fn on_close(settings: &SettingsData) -> OnClose {
    match settings.close_action {
        CloseAction::Exit => OnClose::Exit,
        CloseAction::Tray => OnClose::Tray,
    }
}

pub(crate) fn on_minimize(settings: &SettingsData) -> OnMinimize {
    if settings.minimize_to_taskbar {
        OnMinimize::Taskbar
    } else {
        OnMinimize::Tray
    }
}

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
    // A close asked for while the application is stopping is not let through, a second click
    // on the cross, say: the window goes once the engines are stopped, and not before it
    // handed over what it still holds.
    if let WindowEvent::CloseRequested { api, .. } = event {
        if app.is_shutting_down() {
            api.prevent_close();
            return;
        }
    }
    if app.is_shutting_down() {
        return;
    }

    match event {
        WindowEvent::CloseRequested { api, .. } => {
            // A close that is not the "×" button — `Alt+F4`, or the close of the system —
            // always ends the application, whatever the settings say of the "×". The "×"
            // button does not come through here: it is a command of the window
            // ([`close_from_titlebar`]), whose way is the setting's. The close itself does
            // not go through: it would take the webview, and what it holds, before anything
            // could be handed over (`shutdown::coordinate` asks for it first).
            api.prevent_close();
            shutdown::start(handle.clone());
        }
        WindowEvent::Resized(_) => {
            if app.is_unloading() || app.is_creating() {
                return;
            }
            // The size the event carries is no minimized signal (the runtime reads it again
            // from the window): the window is asked what it is.
            match window.is_minimized() {
                Ok(true) => {
                    // A minimize goes to the tray when the settings say so, and stays on the
                    // taskbar when they do not.
                    if on_minimize(&app.settings()) == OnMinimize::Tray {
                        unload(handle, &app);
                    }
                }
                Ok(false) => remember(handle, &app),
                Err(error) => log::warn!("The state of the main window is not known: {error}"),
            }
        }
        WindowEvent::Moved(_) => {
            if !app.is_unloading() && !app.is_creating() {
                remember(handle, &app);
            }
        }
        WindowEvent::Focused(focused) => {
            log::debug!("Main window focused={focused}");
            if !*focused {
                // The keys go to another window now: no text field of ours holds them, and a
                // session the window was recording can no longer be ended by its recorder.
                app.input().set_text_input_active(false);
                app.input().stop_all_recording();
                // The registrations are back with the focus gone: what Windows refuses now
                // is said from the core thread, serialized with the saves of the profile.
                crate::commands::input::refresh_registrations(&app);
            }
        }
        WindowEvent::Destroyed => {
            // What the window still held is ended, and why it went is read while that is still
            // known — the flag of the unloading is taken away there, and the exit the runtime
            // asks for right after this event goes by what it wrote down instead
            // (`shutdown::window_gone`).
            match shutdown::window_gone(&app) {
                // Asked for while it was on its way to the tray. Made again off this event,
                // which is still on the window that is gone.
                AfterWindowGone::Tray { reopen: true } => {
                    let handle = handle.clone();
                    tauri::async_runtime::spawn(async move {
                        tauri::async_runtime::spawn_blocking(move || show(&handle)).await
                    });
                }
                // In the tray, and to stay there.
                AfterWindowGone::Tray { reopen: false } => {}
                // Closed for good: the application ends with its window.
                AfterWindowGone::Exit => shutdown::start(handle.clone()),
                AfterWindowGone::Stopping => {}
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
            // Made once, however many ask for it at the same time — the tray, a second copy of
            // the application, and the way back from the tray can overlap —, and made again
            // only once that is over.
            if app.begin_create() {
                let made = create(handle, &app);
                app.end_create();
                if let Err(error) = made {
                    log::error!("The main window could not be made: {error}");
                }
            }
        }
    }
}

/// The "×" button of the title bar: what the setting `close_action` says — the application in
/// its tray with the window destroyed, or the end of it. It is a command of the window, and
/// never a close of the system: `Alt+F4` and the system's close end the application
/// (`on_event`), whatever this setting says.
pub fn close_from_titlebar(handle: &AppHandle) {
    let Some(app) = handle
        .try_state::<AppState>()
        .map(|state| Arc::clone(&state.0))
    else {
        return;
    };
    if app.is_shutting_down() {
        return;
    }
    match on_close(&app.settings()) {
        OnClose::Tray => unload(handle, &app),
        OnClose::Exit => shutdown::start(handle.clone()),
    }
}

/// Reads the geometry of the main window from its own file, or from the settings of a version
/// before that file, and keeps it for the window that is to be made. Called before anything of
/// the profile is saved.
pub fn load_window_state(handle: &AppHandle, app: &App) {
    let monitors = monitors(handle);
    let state = geometry::load(app.storage(), &monitors, app.backup_blocked());
    app.set_window_state(state);
}

/// Writes down where the window is and how big, for the next time it is made. A window that is
/// maximized or minimized keeps the place and the size it had when it was neither: those are
/// what it comes back to. Nothing is written to disk here; the geometry is saved before the
/// window is destroyed for the tray and when the application exits.
pub fn remember_geometry(window: &WebviewWindow, app: &App) {
    let Ok(minimized) = window.is_minimized() else {
        return;
    };
    if minimized {
        return;
    }
    let Ok(maximized) = window.is_maximized() else {
        return;
    };
    let scale_factor = window.scale_factor().ok();
    let inner_size = window
        .inner_size()
        .ok()
        .map(|size| [size.width, size.height]);
    let outer_position = window
        .outer_position()
        .ok()
        .map(|position| [position.x, position.y]);
    app.edit_window_state(|state| {
        geometry::remember(
            state,
            geometry::WindowObservation {
                minimized,
                maximized,
                scale_factor,
                inner_size,
                outer_position,
            },
        );
    });
}

/// Saves the remembered geometry atomically. Nothing is written while the profile is blocked
/// by a failed pre-migration backup.
pub(crate) fn save_geometry(app: &App) {
    if app.backup_blocked() {
        return;
    }
    if let Err(error) = app.save_window_state() {
        log::error!("windowState.json could not be saved: {error}");
    }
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
    // arrive: it is done from another thread — once the window handed over what it still held.
    let (handle, app) = (handle.clone(), Arc::clone(app));
    tauri::async_runtime::spawn(async move {
        flush(&handle, &app).await;
        tauri::async_runtime::spawn_blocking(move || {
            // Atomic replacement can retry on sharing violations. Keep it off the UI thread.
            save_geometry(&app);
            if let Err(error) = window.destroy() {
                log::error!("The main window could not be unloaded: {error}");
                app.end_unload();
                let _ = window.show();
            }
        });
    });
}

/// Asks the window to hand over what it still holds that is not saved — the settings the user
/// changed while a save of others was on its way (`renderer/util/settingsQueue.ts`) — and
/// waits until it says it did (`flush_completed`, with the number the request went out under),
/// for at most `HANDOVER_TIMEOUT`. What it handed over is ahead of the answer on the channel
/// of the core, and is written whatever becomes of the window afterwards.
///
/// To call before the webview is destroyed or the engines are stopped: with the webview gone,
/// what it held is gone. A window there is not has nothing to hand over. `false` when the
/// window was not there to ask, or did not answer in time.
pub async fn flush(handle: &AppHandle, app: &Arc<App>) -> bool {
    if handle.get_webview_window(MAIN).is_none() {
        return true;
    }
    let request = app.request_handover();
    let event = AppEvent::FlushRequested(request);
    if handle.emit(event.name(), request).is_err() {
        return false;
    }
    let app = Arc::clone(app);
    tauri::async_runtime::spawn_blocking(move || app.wait_for_handover(request, HANDOVER_TIMEOUT))
        .await
        .unwrap_or(false)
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
    // Match html/body (--color-normalL) before WebView2 paints its first document.
    let background = match settings.theme {
        Theme::Light => tauri::window::Color(0xe3, 0xe3, 0xe7, 255),
        Theme::Dark => tauri::window::Color(0x25, 0x25, 0x2b, 255),
    };
    let mut builder =
        WebviewWindowBuilder::from_config(handle, &config)?.background_color(background);
    if settings.theme == Theme::Light {
        // Document-start can precede <html>. Apply the profile before CSS is evaluated.
        builder = builder.initialization_script(
            r#"(() => {
                const apply = () => document.documentElement.setAttribute('data-theme', 'light');
                if (document.documentElement) return apply();
                const observer = new MutationObserver(() => {
                    if (!document.documentElement) return;
                    observer.disconnect();
                    apply();
                });
                observer.observe(document, { childList: true });
            })();"#,
        );
    }
    // Where it was, when that is on a screen. In the middle otherwise, as the fork placed a
    // window whose place was gone. The size is in logical pixels of the screen it is on, and
    // the position is the physical one of the outer window.
    let placement = geometry::placement(&app.window_state(), &monitors(handle));
    if let Some([width, height]) = placement.size_logical {
        builder = builder.inner_size(width, height);
    }
    builder = match placement.position_logical {
        Some([x, y]) => builder.position(x, y),
        None => builder.center(),
    };
    let window = builder.build()?;
    // The builder takes logical pixels, whose conversion on a desktop of screens with different
    // scales can pick another screen. The physical geometry is set once more, before the window
    // is shown, so that it lands where it was saved.
    if let Some([width, height]) = placement.size_physical {
        if let Err(error) = window.set_size(tauri::PhysicalSize::new(width, height)) {
            log::warn!("The size of the main window could not be restored: {error}");
        }
    }
    if let Some([x, y]) = placement.position_physical {
        if let Err(error) = window.set_position(tauri::PhysicalPosition::new(x, y)) {
            log::warn!("The place of the main window could not be restored: {error}");
        }
    }
    #[cfg(windows)]
    if let Err(error) = window.with_webview(|webview| {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
        use windows_core::Interface;

        // SAFETY: Tauri invokes this callback on the WebView2 controller's thread.
        let result = unsafe {
            (|| -> windows_core::Result<()> {
                let settings = webview.controller().CoreWebView2()?.Settings()?;
                // Custom DOM context menus remain available.
                settings.SetAreDefaultContextMenusEnabled(false)?;
                settings
                    .cast::<ICoreWebView2Settings3>()?
                    .SetAreBrowserAcceleratorKeysEnabled(false)
            })()
        };
        if let Err(error) = result {
            log::warn!("Could not configure WebView2 menus and shortcuts: {error}");
        }
    }) {
        log::warn!("Could not access the main WebView: {error}");
    }
    // The zoom the window was left with, before anything is shown: a webview starts at 100%,
    // and keeps no zoom of its own from one window to the next. The window reads what was set
    // from the settings it starts with (`TauriTransport`), as Tauri cannot be asked for it.
    if settings.zoom_factor != DEFAULT_ZOOM {
        if let Err(error) = window.set_zoom(settings.zoom_factor) {
            log::warn!("The zoom of the main window could not be set: {error}");
        }
    }
    if placement.maximized {
        let _ = window.maximize();
    }
    let _ = window.show();
    let _ = window.set_focus();
    log::info!("The main window is shown");
    Ok(window)
}

/// The screens in physical pixels, the primary first: it is the screen a window without a
/// remembered place is centered on, and the first one whose scale breaks a tie of an old
/// logical position.
fn monitors(handle: &AppHandle) -> Vec<geometry::MonitorGeometry> {
    let make = |monitor: &tauri::Monitor| geometry::MonitorGeometry {
        position: [monitor.position().x, monitor.position().y],
        size: [monitor.size().width, monitor.size().height],
        scale_factor: monitor.scale_factor(),
    };
    let mut monitors: Vec<geometry::MonitorGeometry> = handle
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(make)
        .collect();
    if let Ok(Some(primary)) = handle.primary_monitor() {
        let primary = make(&primary);
        if let Some(index) = monitors.iter().position(|monitor| *monitor == primary) {
            let primary = monitors.remove(index);
            monitors.insert(0, primary);
        }
    }
    monitors
}
