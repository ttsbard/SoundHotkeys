//! The commands of the key recording: the sessions the window opens to read a hotkey off the
//! keyboard.

use ms_core::models::KeyRecordingSession;
use tauri::State;

use crate::ipc::CommandError;
use crate::state::AppState;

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
}

/// Says whether a text field of the window has the focus, so the keys the user types set no
/// hotkey off.
#[tauri::command]
pub fn set_text_input_active(state: State<'_, AppState>, active: bool) {
    state.0.input().set_text_input_active(active);
}
