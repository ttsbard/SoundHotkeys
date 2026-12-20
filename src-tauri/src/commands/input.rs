//! The commands of the key recording: the sessions the window opens to read a hotkey off the
//! keyboard, and what the window hears of the registrations.

use ms_core::models::KeyRecordingSession;
use tauri::State;

use crate::commands::on_core;
use crate::ipc::CommandError;
use crate::state::{App, AppState};

/// Suspend registrations while the focused webview records a shortcut.
#[tauri::command]
pub fn start_key_recording_session(
    state: State<'_, AppState>,
) -> Result<KeyRecordingSession, CommandError> {
    state
        .0
        .input()
        .start_recording()
        .map_err(CommandError::from)
}

#[tauri::command]
pub fn stop_key_recording_session(state: State<'_, AppState>, session_id: String) {
    state.0.input().stop_recording(&session_id);
    refresh_registrations(&state.0);
}

/// Says whether a text field of the window has the focus, so the keys the user types set no
/// hotkey off.
#[tauri::command]
pub fn set_text_input_active(state: State<'_, AppState>, active: bool) {
    state.0.input().set_text_input_active(active);
}

/// The keycodes of the assignments Windows would not register, as the last refresh of the
/// registrations reported them.
#[tauri::command]
pub async fn get_unavailable_hotkeys(
    state: State<'_, AppState>,
) -> Result<Vec<Vec<u32>>, CommandError> {
    on_core(&state.0, move |core| core.unavailable_hotkeys()).await
}

/// Asks for every registration again, and answers with what Windows still refuses.
#[tauri::command]
pub async fn retry_hotkeys(state: State<'_, AppState>) -> Result<Vec<Vec<u32>>, CommandError> {
    on_core(&state.0, move |core| core.retry_hotkeys()).await
}

/// Asks for the registrations again from the core thread, whatever ended a recording: the
/// restore of the shortcuts is the engine's own doing, and what Windows refuses after it is
/// said from there, serialized with the saves of the profile. The recorder ending its
/// session and the window losing the focus both end one this way.
pub(crate) fn refresh_registrations(app: &App) {
    app.post(|core| {
        core.retry_hotkeys();
    });
}
