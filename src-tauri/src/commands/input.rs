//! The commands of the key recording: the sessions the window opens to read a hotkey off the
//! keyboard.

use ms_core::models::KeyRecordingSession;
use tauri::State;

use crate::ipc::CommandError;
use crate::state::AppState;

/// Starts a key recording session, and returns it as the window reads it: `{ sessionId,
/// hookAvailable }`. With a hook, the keys pressed reach the window as `keyRecordingProgress`
/// events under the id. Without one, no key is reported: the window reads them off its own
/// keyboard events, and ends the session by its id all the same.
///
/// However a session ends — every key came back up, an Escape went down under it, it was
/// stopped, the window lost the focus, or another session started — it reports that exactly
/// once, as its last `keyRecordingProgress` event, marked `completed` or `cancelled`.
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

/// Ends a key recording session, which reports itself as given up (`cancelled`).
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
