//! The commands of the key recording: the sessions the window opens to read a hotkey off the
//! keyboard.

use tauri::State;

use crate::ipc::CommandError;
use crate::state::AppState;

/// Starts a key recording session and returns its id. The keys pressed reach the window as
/// `keyRecordingProgress` events until the session is stopped.
#[tauri::command]
pub fn start_key_recording_session(state: State<'_, AppState>) -> Result<String, CommandError> {
    state
        .0
        .input()
        .start_recording()
        .map_err(CommandError::from)
}

/// Ends a key recording session.
#[tauri::command]
pub fn stop_key_recording_session(state: State<'_, AppState>, session_id: String) {
    state.0.input().stop_recording(&session_id);
}
