//! The commands over the settings: what the window reads, and the drafts it saves.

use ms_core::models::{ActionName, SettingsData};
use serde_json::{Map, Value};
use tauri::State;

use crate::commands::on_core_result;
use crate::ipc::CommandError;
use crate::state::{App, AppState, Core};

impl Core {
    /// `saveSettings`: the draft of the window over the settings as they are, saved whole.
    /// What the draft leaves out is as it was. Resolves once the settings are written; a
    /// rejection means nothing was saved, and the settings are as they were.
    pub fn save_settings(&mut self, draft: Map<String, Value>) -> Result<(), CommandError> {
        check_draft(&draft)?;
        let mut merged = serde_json::to_value(self.settings()).map_err(CommandError::unknown)?;
        // The settings are an object; the fields of the draft replace the ones they name.
        if let Some(object) = merged.as_object_mut() {
            object.extend(draft);
        }
        let settings = serde_json::from_value(merged).map_err(CommandError::unknown)?;
        self.set_settings(true, |current| *current = settings)
            .map_err(CommandError::settings_save_failed)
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
            | "windowIsMaximized"
            | "minimizeToTaskbar" => ("a flag", value.is_boolean()),
            "closeAction" => (
                "one of tray, minimize, exit",
                matches!(value.as_str(), Some("tray" | "minimize" | "exit")),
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
            "selectedSoundboard" | "latestLogViewed" => ("a count", value.as_u64().is_some()),
            "pttKeys" => ("a list of keys", is_keycodes(value)),
            "windowSize" | "windowPosition" => (
                "a list of numbers",
                value
                    .as_array()
                    .is_some_and(|list| list.iter().all(Value::is_number)),
            ),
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

#[tauri::command]
pub async fn save_settings(
    state: State<'_, AppState>,
    settings: Map<String, Value>,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| core.save_settings(settings)).await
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
