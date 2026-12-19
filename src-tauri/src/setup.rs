//! What is done once Tauri is up: the tray is made, a second copy of the application knows
//! where to knock, the thread of the core starts, and the window is shown.

use std::sync::mpsc::Receiver;
use std::sync::Arc;

use ms_core::models::SettingsData;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::autostart;
use crate::event_loop::{self, Ui};
use crate::events::Message;
use crate::state::AppState;
use crate::state::Core;
use crate::tray;
use crate::window;

/// Where the event loop sends what it handled: the window, when there is one.
struct WindowUi {
    handle: AppHandle,
}

impl Ui for WindowUi {
    /// Sends the event to the window. With the application in the tray there is none to hear
    /// it: the window, made again, starts from `get_initial_content`, which has what became of
    /// everything in the meantime.
    fn emit(&self, name: &str, payload: Value) {
        if let Err(error) = self.handle.emit(name, payload) {
            log::warn!("The event {name} could not be sent to the window: {error}");
        }
    }

    fn refresh_tray(&self, settings: &SettingsData) {
        tray::update(&self.handle, settings);
    }
}

/// The hook of the builder, which runs on the thread of the event loop.
pub fn init(
    handle: &mut tauri::App,
    core: Core,
    receiver: Receiver<Message>,
) -> Result<(), Box<dyn std::error::Error>> {
    // The tray, and what a second copy of the application asks for: the window shown.
    let handle = handle.app_handle();
    // The geometry of the window is read before anything can make or save it: before the tray
    // and the single-instance callback can ask for the window, and before the profile is saved.
    let shell_app = handle.state::<AppState>().0.clone();
    window::load_window_state(handle, &shell_app);
    tray::create(handle)?;
    // What the registry says of the autostart, said once: an entry the user switched off in
    // the Task Manager, or one left for another path of the application, is seen here.
    match autostart::status_now() {
        Ok(state) => log::info!("The autostart entry of Windows: {state:?}"),
        Err(error) => log::warn!("The state of the autostart could not be read: {error}"),
    }
    #[cfg(windows)]
    crate::single_instance::register_show_callback({
        let handle = handle.clone();
        move || window::show(&handle)
    });

    // From here on the soundboards and the playback engine belong to the thread of the core.
    // It starts before the window, whose first commands wait for it.
    let ui: Arc<dyn Ui> = Arc::new(WindowUi {
        handle: handle.clone(),
    });
    std::thread::Builder::new()
        .name("ms-core".to_owned())
        .spawn(move || event_loop::run(core, receiver, ui))?;

    // A start Windows made out of the autostart, set to begin in the tray, makes no window:
    // the tray, the hotkeys and the single instance work without one, and no window flashes.
    // The window is made when the tray asks for it, or a second copy of the application —
    // a launch by hand, which always shows the window.
    let background = autostart::is_autostart_launch(std::env::args())
        && handle
            .state::<AppState>()
            .0
            .settings()
            .start_minimized_to_tray;
    if background {
        log::info!("The application starts with Windows, minimized: no window is made");
    } else {
        window::show(handle);
    }

    // The update checks (`updates/`): the scheduler starts once the shell is
    // up — whether this start has a window or sits in the tray — and runs
    // its startup pass after its settle delay, on its own.
    let updates_state = handle
        .state::<Arc<crate::updates::UpdatesState>>()
        .inner()
        .clone();
    let update_store = handle
        .state::<Arc<crate::updates::state::UpdateStateStore>>()
        .inner()
        .clone();
    let install_state = handle
        .state::<Arc<crate::updates::install::InstallState>>()
        .inner()
        .clone();
    let updates_shutdown = handle
        .state::<crate::updates::UpdatesShutdown>()
        .inner()
        .0
        .clone();
    crate::updates::spawn_update_scheduler(
        handle.app_handle().clone(),
        crate::updates::app_settings_source(&shell_app),
        update_store,
        updates_state.clone(),
        install_state,
        updates_shutdown,
    );
    // The shell is up: the scheduler may run its delayed startup pass. Said
    // once; a second saying changes nothing.
    updates_state.mark_startup_ready();
    Ok(())
}
