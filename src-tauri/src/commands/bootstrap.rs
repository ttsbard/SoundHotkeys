//! The commands that load the window, and the ones about the application itself.

use std::sync::Arc;

use ms_core::models::{SettingsData, SoundboardData, UpdaterState};
use ms_core::playback::AudioDeviceInfo;
use ms_core::ports::CoreError;
use serde::Serialize;
use tauri::{AppHandle, State};

use crate::commands::on_core;
use crate::ipc::CommandError;
use crate::localization::{catalog, LocalizationSnapshot};
use crate::state::{AppState, Core, PlayableView, PlayingCopy, UnfinishedImportView};
use crate::tree::Place;

/// Increments on every version that should display the changelog (`MS.latestWithLog`).
pub const LATEST_WITH_LOG: usize = 5;

/// The changelog the window shows (`src/res/news.html`): a static page of its own, trusted.
const NEWS_HTML: &str = include_str!("../../../src/res/news.html");

/// Everything the window needs when it loads (`IInitialContent`). The window is destroyed while
/// the application sits in the tray, so a window has no state of its own: it starts from this.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitialContent {
    pub settings: SettingsData,
    pub soundboards: Vec<SoundboardData>,
    pub initial_playables: Vec<PlayableView>,
    pub should_show_changelog: bool,
    pub audio_devices: Vec<AudioDeviceInfo>,
    pub playing_instances: Vec<PlayingCopy>,
    /// The soundboard `initial_playables` are of, which is not always the one the settings
    /// select: a hotkey or the tray may have changed it since.
    pub current_soundboard_uuid: Option<String>,
    /// Unfinished import operations found in `ImportOperations.json` at startup, so the UI can
    /// let the user consciously resume or cancel them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unfinished_imports: Vec<UnfinishedImportView>,
}

impl Core {
    /// The snapshot of the application for a window that loads.
    pub fn initial_content(&self, audio_devices: Vec<AudioDeviceInfo>) -> InitialContent {
        let settings = self.settings();
        InitialContent {
            should_show_changelog: settings.latest_log_viewed < LATEST_WITH_LOG,
            soundboards: self.get_soundboards(),
            initial_playables: self.items_of(&Place::soundboard(self.current_index())),
            playing_instances: self.playing.clone(),
            settings,
            audio_devices,
            current_soundboard_uuid: self.current_soundboard().map(|b| b.base.uuid.clone()),
            unfinished_imports: self.unfinished_imports_view(),
        }
    }
}

/// The snapshot a window starts from: asked for when the window loads, and again each time the
/// window is made after the application was in the tray.
#[tauri::command]
pub async fn get_initial_content(
    state: State<'_, AppState>,
) -> Result<InitialContent, CommandError> {
    let app = Arc::clone(&state.0);
    // Listing the devices asks the system, off the threads of the runtime. A system without an
    // output device is no reason for the window not to load.
    let audio = Arc::clone(app.audio());
    let audio_devices = tauri::async_runtime::spawn_blocking(move || audio.list_output_devices())
        .await
        .unwrap_or_else(|error| {
            Err(CoreError::Other(format!(
                "the thread that lists the devices was lost: {error}"
            )))
        })
        .unwrap_or_else(|error| {
            log::warn!("The output devices could not be listed: {error}");
            Vec::new()
        });
    on_core(&app, move |core| core.initial_content(audio_devices)).await
}

/// The dictionary of the language of the settings, English filling in what it lacks.
#[tauri::command]
pub fn get_localization(state: State<'_, AppState>) -> LocalizationSnapshot {
    catalog().snapshot(state.0.settings().locale.as_str())
}

/// The version of the application, as its package says.
#[tauri::command]
pub fn get_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
pub fn get_news_html() -> &'static str {
    NEWS_HTML
}

#[tauri::command]
pub fn should_show_changelog(state: State<'_, AppState>) -> bool {
    state.0.settings().latest_log_viewed < LATEST_WITH_LOG
}

#[tauri::command]
pub fn flag_changelog_viewed(state: State<'_, AppState>) {
    state.0.change_settings(true, |settings| {
        settings.latest_log_viewed = LATEST_WITH_LOG
    });
}

/// There is no update feed for this version of the application: the state stays unknown, and
/// the window says neither that there is an update nor that there is none.
#[tauri::command]
pub fn check_update() -> UpdaterState {
    UpdaterState::Unknown
}

/// Nothing to install (see [`check_update`]).
#[tauri::command]
pub fn install_update() {}

/// Exits the application completely, stopping all engines first.
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    crate::shutdown::start(app);
}

/// The "×" of the title bar: what the setting `closeAction` says — the application in its
/// tray, or the end of it ([`crate::window::close_from_titlebar`]). `Alt+F4` and the close of
/// the system never come through here, and always end the application.
#[tauri::command]
pub fn close_main_window(app: AppHandle) {
    crate::window::close_from_titlebar(&app);
}

/// `flushCompleted`: the window handed over what it still held that was not saved, as the
/// request `request` of `flushRequested` asked it to, and may go away
/// ([`window::flush`](crate::window::flush) waits for this).
#[tauri::command]
pub fn flush_completed(state: State<'_, AppState>, request: u64) {
    state.0.handed_over(request);
}
