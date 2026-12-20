//! The commands over the settings: what the window reads, and the drafts it saves.

use ms_core::models::{ActionName, SettingsData, MAX_ZOOM, MIN_ZOOM};
use serde_json::{Map, Value};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};

use crate::autostart;
use crate::commands::on_core_result;
use crate::hotkey_conflicts::{self, HotkeyClaim};
use crate::ipc::CommandError;
use crate::state::{App, AppState, Core};

impl Core {
    /// `saveSettings`: a draft of the window over the settings as they are. What the draft
    /// names replaces what was saved, a field of it as a whole — the map of the quick actions
    /// included; what it leaves out is as it was. Resolves once the settings are written; a
    /// rejection means nothing was saved, and the settings are as they were.
    ///
    /// Validate only changed bindings and register before writing any profile data.
    pub fn save_settings(&mut self, draft: Map<String, Value>) -> Result<(), CommandError> {
        check_draft(&draft)?;
        let mut merged = serde_json::to_value(self.settings()).map_err(CommandError::unknown)?;
        // The settings are an object; the fields of the draft replace the ones they name.
        if let Some(object) = merged.as_object_mut() {
            object.extend(draft);
        }
        let settings: SettingsData =
            serde_json::from_value(merged).map_err(CommandError::unknown)?;
        let before = self.settings();
        // What the draft changes to a combination that is not empty is what the rules are
        // asked of; clearing an action, or a draft that leaves it as it is, is not.
        let mut claims = Vec::new();
        for action in ActionName::ALL {
            let new_keys = settings.quick_action_keys.get(&action);
            if new_keys == before.quick_action_keys.get(&action) {
                continue;
            }
            let Some(keys) = new_keys.filter(|keys| !keys.is_empty()) else {
                continue;
            };
            hotkey_conflicts::validate_new_hotkey(keys)?;
            let claim = HotkeyClaim::Action(action);
            if let Some(owner) =
                hotkey_conflicts::find_conflict(&settings, &self.soundboards, &claim, keys)
            {
                return Err(hotkey_conflicts::conflict_error(keys, &owner));
            }
            claims.push((action, keys.clone()));
        }
        let enabling = !before.action_is_on(ActionName::ToggleKeybinds)
            && settings.action_is_on(ActionName::ToggleKeybinds);
        if enabling {
            hotkey_conflicts::check_activation(&settings, &self.soundboards)?;
        }
        let probing = !claims.is_empty();
        if probing {
            let unavailable = self.control.update(&settings, &self.soundboards);
            if let Some((_, keys)) = claims
                .iter()
                .find(|(_, keys)| hotkey_conflicts::is_unavailable(&unavailable, keys))
            {
                self.refresh_registrations();
                return Err(hotkey_conflicts::unavailable_error(keys));
            }
        }
        let result = self.set_settings(true, |current| *current = settings);
        if result.is_err() && probing {
            self.refresh_registrations();
        }
        result.map_err(CommandError::settings_save_failed)
    }
}

/// Whether the draft reads as the fields it names, before it is merged into the settings: a
/// field of the wrong shape must not silently become its default (`pttKeys` sent as a text
/// would drop the keys the user has). A field this version does not know is left alone.
fn check_draft(draft: &Map<String, Value>) -> Result<(), CommandError> {
    for (key, value) in draft {
        let (expected, fits) = match key.as_str() {
            "showSoundDragTutorial"
            | "processKeysOnRelease"
            | "minimizeToTaskbar"
            | "startOnWindowsLogin"
            | "startMinimizedToTray" => ("a flag", value.is_boolean()),
            // `minimize`, the third answer a version before this one gave a close, is read from
            // a profile as the two flags; the window sends those.
            "closeAction" => (
                "one of tray, exit",
                matches!(value.as_str(), Some("tray" | "exit")),
            ),
            "mainDevice" | "secondaryDevice" | "soundsLocation" | "selectedSoundboardUuid" => {
                ("a text", value.is_string())
            }
            "locale" => ("a language", matches!(value.as_str(), Some("en" | "ru"))),
            "theme" => (
                "dark or light",
                matches!(value.as_str(), Some("dark" | "light")),
            ),
            "mainDeviceVolume" | "secondaryDeviceVolume" => (
                "a volume between 0 and 1",
                value
                    .as_f64()
                    .is_some_and(|volume| (0.0..=1.0).contains(&volume)),
            ),
            "zoomFactor" => (
                "a zoom between 0.2 and 2",
                value
                    .as_f64()
                    .is_some_and(|zoom| (MIN_ZOOM..=MAX_ZOOM).contains(&zoom)),
            ),
            "selectedSoundboard" | "latestLogViewed" => ("a count", value.as_u64().is_some()),
            "pttKeys" => ("a list of keys", is_keycodes(value)),
            "quickActionKeys" => (
                "the keys of the actions",
                is_action_object(value, is_keycodes),
            ),
            "quickActionStates" => (
                "the flags of the actions",
                is_action_object(value, Value::is_boolean),
            ),
            _ => continue,
        };
        if !fits {
            return Err(CommandError::unknown(format!(
                "{key} of the settings is not {expected}"
            )));
        }
    }
    Ok(())
}

fn is_keycodes(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|list| list.iter().all(Value::is_u64))
}

/// Whether the value names nothing but quick actions, each with a value `fits`.
fn is_action_object(value: &Value, fits: fn(&Value) -> bool) -> bool {
    value.as_object().is_some_and(|object| {
        object.iter().all(|(name, value)| {
            ActionName::ALL.iter().any(|action| action.as_str() == name) && fits(value)
        })
    })
}

/// The settings as they are, all of them.
#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> SettingsData {
    state.0.settings()
}

/// What the draft asks of the entry of the Windows autostart ([`autostart`]): nothing, or
/// which of the two states it is to be brought to. Nothing, when the draft does not name the
/// setting, or names the one that is already so; the registry is written for a change alone.
fn autostart_change(current: bool, draft: Option<bool>) -> Option<bool> {
    match draft {
        Some(wanted) if wanted != current => Some(wanted),
        _ => None,
    }
}

/// The command `save_settings`: a draft of the window over the settings as they are. What the
/// entry of the autostart is to become goes first, so that a registry that refuses is told
/// before anything of the settings is saved; the write of the settings refusing afterwards
/// takes the registry back.
#[tauri::command]
pub async fn save_settings(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    settings: Map<String, Value>,
) -> Result<(), CommandError> {
    let wanted = autostart_change(
        state.0.settings().start_on_windows_login,
        settings.get("startOnWindowsLogin").and_then(Value::as_bool),
    );
    let carried_updates = settings.contains_key("updates");
    let take_back = match wanted {
        None => None,
        Some(true) => {
            autostart::enable().map_err(|error| CommandError::unknown(autostart_failed(&error)))?;
            Some(false)
        }
        Some(false) => {
            autostart::disable()
                .map_err(|error| CommandError::unknown(autostart_failed(&error)))?;
            Some(true)
        }
    };
    match on_core_result(&state.0, move |core| core.save_settings(settings)).await {
        Ok(()) => {
            // The schedule of the update checks may have moved: the scheduler
            // recomputes its next deadline from the fresh settings. Said for a
            // patch that carries the section; the updates the draft names
            // whole, so its presence is the schedule being asked for.
            if carried_updates {
                if let Some(updates) = app_handle.try_state::<Arc<crate::updates::UpdatesState>>() {
                    updates.inner().notify_schedule_changed();
                }
            }
            Ok(())
        }
        Err(error) => {
            // The settings are as they were; the registry is to be. What it was told to
            // become, the other way takes back, as well as it can — and the failure of that
            // is in the log, the refusal being told already.
            if let Some(wanted) = take_back {
                let outcome = if wanted {
                    autostart::enable()
                } else {
                    autostart::disable()
                };
                if let Err(revert_error) = outcome {
                    log::error!("The autostart entry could not be taken back: {revert_error}");
                }
            }
            Err(error)
        }
    }
}

/// What the user is told when the registry refused what the settings asked of it.
fn autostart_failed(error: &str) -> String {
    format!("Windows autostart could not be changed: {error}")
}

/// Sets the main device, or its volume, or both; what is left out is as it was.
#[tauri::command]
pub fn set_main_device(state: State<'_, AppState>, id: Option<String>, volume: Option<f64>) {
    state.0.change_settings(true, move |settings| {
        if let Some(id) = id {
            settings.main_device = id;
        }
        if let Some(volume) = volume {
            settings.main_device_volume = volume;
        }
    });
}

/// Sets the secondary device, or its volume, or both. A device given as `""` clears the
/// secondary device; one left out (`None`) leaves it as it was.
#[tauri::command]
pub fn set_secondary_device(state: State<'_, AppState>, id: Option<String>, volume: Option<f64>) {
    set_secondary_device_of(&state.0, id, volume);
}

/// What the command does, without Tauri's `State` around the application.
pub(crate) fn set_secondary_device_of(app: &App, id: Option<String>, volume: Option<f64>) {
    app.change_settings(true, move |settings| {
        if let Some(id) = id {
            settings.secondary_device = id;
        }
        if let Some(volume) = volume {
            settings.secondary_device_volume = volume;
        }
    });
}

/// A quick action, as the button of the window runs it: a failure is brought to the user.
#[tauri::command]
pub async fn execute_quick_action(
    state: State<'_, AppState>,
    name: ActionName,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| core.run_quick_action(name, false)).await
}

#[cfg(test)]
mod tests {
    use super::autostart_change;

    #[test]
    fn the_autostart_is_touched_for_a_change_alone() {
        // Nothing asked: nothing to write, whatever is so.
        assert_eq!(autostart_change(false, None), None);
        assert_eq!(autostart_change(true, None), None);
        // What is asked and already so: nothing to write.
        assert_eq!(autostart_change(true, Some(true)), None);
        assert_eq!(autostart_change(false, Some(false)), None);
        // A change: the state it is to be brought to.
        assert_eq!(autostart_change(false, Some(true)), Some(true));
        assert_eq!(autostart_change(true, Some(false)), Some(false));
    }
}
