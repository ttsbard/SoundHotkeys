//! The commands of the audio: starting, stopping, the devices, and the quick actions.

use std::sync::Arc;

use ms_core::models::ActionName;
use ms_core::playback::{AudioDeviceInfo, DeviceSlot};
use ms_core::ports::CoreError;
use tauri::State;

use crate::ipc::CommandError;
use crate::state::{toggle_event, AppState, Core};
use crate::tree;

impl Core {
    /// `play`. A click is shown what went wrong (`soft_error` off); a hotkey only hears it.
    pub fn play(&mut self, uuid: &str, soft_error: bool) {
        if let Err(error) = self.engine.play(&self.soundboards, uuid, soft_error) {
            log::warn!("{uuid} could not be played: {error}");
        }
    }

    /// `stop`: every copy under the playable stops, and its progress is committed: an explicit
    /// stop consumes the variant.
    pub fn stop(&mut self, uuid: &str) {
        if let Err(error) = self.engine.stop(&self.soundboards, uuid) {
            log::warn!("{uuid} could not be stopped: {error}");
        }
    }

    /// `stopAll`.
    pub fn stop_all(&mut self) {
        self.engine.stop_all(&self.soundboards);
    }

    /// A quick action (`actionBindings`), as a hotkey and the tray run it. `soft_error` says
    /// whether a failure is only heard.
    pub fn run_quick_action(
        &mut self,
        action: ActionName,
        soft_error: bool,
    ) -> Result<(), CommandError> {
        match action {
            ActionName::StopSounds => self.stop_all(),
            ActionName::PlayRandomSound => {
                // Empty groups (with no sounds even through nested groups) have nothing to
                // play: they are skipped.
                let Some(board) = self.current_soundboard() else {
                    return Err(CommandError::unknown("There is no current soundboard."));
                };
                let candidates: Vec<String> = board
                    .children
                    .iter()
                    .filter(|child| tree::has_playable_sounds(child))
                    .map(|child| child.uuid().to_owned())
                    .collect();
                if !candidates.is_empty() {
                    let picked = candidates[fastrand::usize(..candidates.len())].clone();
                    self.play(&picked, soft_error);
                }
            }
            toggle => {
                if toggle == ActionName::ToggleKeybinds && !self.settings().action_is_on(toggle) {
                    crate::hotkey_conflicts::check_activation(&self.settings(), &self.soundboards)?;
                }
                let mut on = false;
                self.set_settings(true, |settings| {
                    on = !settings.action_is_on(toggle);
                    settings.quick_action_states.insert(toggle, on);
                })
                .map_err(CommandError::settings_save_failed)?;
                self.emit(toggle_event(toggle, on));
            }
        }
        Ok(())
    }
}

/// Starts a sound or a group; the copies it launches come back as `play` events.
#[tauri::command]
pub fn play(state: State<'_, AppState>, uuid: String) {
    state.0.post(move |core| core.play(&uuid, false));
}

/// Stops every copy of a playable.
#[tauri::command]
pub fn stop(state: State<'_, AppState>, uuid: String) {
    state.0.post(move |core| core.stop(&uuid));
}

#[tauri::command]
pub fn stop_all(state: State<'_, AppState>) {
    state.0.post(|core| core.stop_all());
}

/// Moves one launched copy, by the instance id it was started with, to a position.
#[tauri::command]
pub fn seek(state: State<'_, AppState>, instance_id: String, position_ms: u64) {
    state.0.audio().seek(&instance_id, position_ms);
}

/// Changes the volume of a device while its instances are playing, without saving anything:
/// the live preview of the volume sliders.
#[tauri::command]
pub fn update_device_volume(state: State<'_, AppState>, device: DeviceSlot, volume: f64) {
    state.0.audio().update_device_volume(device, volume as f32);
}

/// The output devices the user can pick from.
#[tauri::command]
pub async fn list_output_devices(
    state: State<'_, AppState>,
) -> Result<Vec<AudioDeviceInfo>, CommandError> {
    let audio: Arc<dyn ms_core::ports::AudioBackend> = Arc::clone(state.0.audio());
    tauri::async_runtime::spawn_blocking(move || audio.list_output_devices())
        .await
        .unwrap_or_else(|error| {
            Err(CoreError::Other(format!(
                "the thread that lists the devices was lost: {error}"
            )))
        })
        .map_err(CommandError::from)
}
