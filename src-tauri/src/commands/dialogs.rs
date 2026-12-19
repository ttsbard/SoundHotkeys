//! The commands that ask the system: the native dialogs, the links, and the paths.

use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::{DialogExt, FilePath};

use crate::commands::on_blocking;
use crate::ipc::CommandError;
use crate::paths;
use crate::state::AppState;
use crate::window;

const REPO_URL: &str = "https://github.com/ttsbard/SoundHotkeys";
const FEEDBACK_URL: &str = "https://github.com/ttsbard/SoundHotkeys/issues/new";
/// What a release page opens through: only the pages of this repository, what
/// the update checks announce, are allowed.
const RELEASE_URL_PREFIX: &str = "https://github.com/ttsbard/SoundHotkeys/releases/";

/// The audio files a dialog offers (`validSoundExts`).
const AUDIO_EXTENSIONS: [&str; 3] = ["mp3", "wav", "ogg"];

/// The extension of a soundboard package, which a sound dialog offers too: a package is
/// imported as a soundboard when it is picked.
const PACKAGE_EXTENSIONS: [&str; 1] = ["mspkg"];

/// Both, as the first filter of the dialog offers them.
const AUDIO_AND_PACKAGE_EXTENSIONS: [&str; 4] = ["mp3", "wav", "ogg", "mspkg"];

/// The files of a dialog as the window reads them: the paths it picked, in its order.
fn picked(paths: Option<Vec<FilePath>>) -> Vec<String> {
    paths
        .unwrap_or_default()
        .into_iter()
        .map(|path| path.to_string())
        .collect()
}

/// Lets the user pick sound files, or packages, which become soundboards of their own.
/// Nothing picked, or cancelled, is an empty list.
///
/// A blocking dialog, which is why the command is `async`: it runs on the thread pool of the
/// runtime and not on the thread of the event loop.
#[tauri::command]
pub async fn browse_sounds(handle: AppHandle) -> Vec<String> {
    let mut dialog = handle
        .dialog()
        .file()
        .add_filter("Audio & packages", &AUDIO_AND_PACKAGE_EXTENSIONS)
        .add_filter("Audio files", &AUDIO_EXTENSIONS)
        .add_filter("Packages", &PACKAGE_EXTENSIONS);
    if let Some(parent) = handle.get_webview_window(window::MAIN) {
        dialog = dialog.set_parent(&parent);
    }
    picked(dialog.blocking_pick_files())
}

/// Lets the user pick a folder. Nothing picked, or cancelled, is `None`.
#[tauri::command]
pub async fn browse_folder(handle: AppHandle) -> Option<String> {
    let mut dialog = handle.dialog().file();
    if let Some(parent) = handle.get_webview_window(window::MAIN) {
        dialog = dialog.set_parent(&parent);
    }
    dialog.blocking_pick_folder().map(|path| path.to_string())
}

/// The name a sound gets from its file: the file name without its extension.
#[tauri::command]
pub fn get_name_from_path(path: String) -> String {
    paths::name_from_path(&path).to_owned()
}

/// Where imported sounds go when the settings name no folder (`MS.defaultSoundsPath`).
#[tauri::command]
pub fn get_default_move_path(state: State<'_, AppState>) -> String {
    state
        .0
        .storage()
        .default_sounds_dir()
        .to_string_lossy()
        .into_owned()
}

/// A path as the fork read it: the separators of the platform, without `.` on the way. `None`
/// for a bare file name, which is not a location.
#[tauri::command]
pub fn parse_path(path: String) -> Option<String> {
    paths::parse_path(&path)
}

/// A sound file in the file manager of the platform, with the file itself selected. The file
/// has to be there: a path to nothing, as an empty one, is a failure.
///
/// The opener asks the system, which takes as long as the system pleases — a sleeping network
/// drive included — which is why the command is `async`: the work runs on the thread pool of
/// the runtime and not on the thread of the event loop.
#[tauri::command]
pub async fn reveal_in_explorer(path: String) -> Result<(), CommandError> {
    on_blocking(move || reveal_item(&path)).await?
}

/// What the command reveals, without the runtime of Tauri around it: what
/// [`reveal_in_explorer`] runs off the thread of the event loop, and what a test calls
/// directly.
fn reveal_item(path: &str) -> Result<(), CommandError> {
    if path.is_empty() {
        return Err(CommandError::unknown("No file path"));
    }
    tauri_plugin_opener::reveal_item_in_dir(std::path::Path::new(path))
        .map_err(CommandError::unknown)
}

/// The repository of the application, in the browser. Opened off the thread of the event
/// loop, as the opener asks the system for it.
#[tauri::command]
pub async fn open_repo() -> Result<(), CommandError> {
    on_blocking(|| open(REPO_URL)).await?
}

/// Where a problem is reported, in the browser. Opened off the thread of the event loop, as
/// the opener asks the system for it.
#[tauri::command]
pub async fn open_feedback() -> Result<(), CommandError> {
    on_blocking(|| open(FEEDBACK_URL)).await?
}

/// The page of a release the update checks found, in the browser. Only the
/// release pages of this repository open: the card of the About dialog says
/// nothing but what GitHub announces of them, and the URL it carries is not
/// taken on trust further than that.
#[tauri::command]
pub async fn open_release(url: String) -> Result<(), CommandError> {
    if !url.starts_with(RELEASE_URL_PREFIX) {
        return Err(CommandError::unknown(format!(
            "not a release page of this repository: {url}"
        )));
    }
    on_blocking(move || open(&url)).await?
}

/// A URL in the browser of the platform, as the system opens it.
fn open(url: &str) -> Result<(), CommandError> {
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(CommandError::unknown)
}
