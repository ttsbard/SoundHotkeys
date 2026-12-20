//! The contract with the window: the names of the commands and of the events the backend
//! emits, and the shape of a command that failed.
//!
//! The names are those of `src/transport/commands.ts`, and a test reads that file: a command
//! renamed on one side and not on the other does not build.

use std::fmt;

use ms_core::ports::CoreError;
use serde::{Deserialize, Serialize};

/// The commands the actions of the window reach the backend with (`commandNames` of
/// `commands.ts`). The function of each is its name.
pub mod command {
    pub const ADD_SOUNDS: &str = "add_sounds";
    pub const SAVE_SOUNDBOARDS: &str = "save_soundboards";
    pub const GET_UNFINISHED_IMPORTS: &str = "get_unfinished_imports";
    pub const CANCEL_UNFINISHED_IMPORT: &str = "cancel_unfinished_import";
    pub const EDIT_PLAYABLE: &str = "edit_playable";
    pub const COPY_OR_MOVE_PLAYABLE: &str = "copy_or_move_playable";
    pub const DELETE_PLAYABLE: &str = "delete_playable";
    pub const GET_SOUND_DATA_FROM_PATHS: &str = "get_sound_data_from_paths";
    pub const GET_VALID_SOUND_PATHS: &str = "get_valid_sound_paths";
    pub const GET_PLAYABLE_ROOT: &str = "get_playable_root";
    pub const GET_PLAYABLE: &str = "get_playable";
    pub const GET_CONTAINER_ITEMS: &str = "get_container_items";
    pub const GET_CONTAINER_NAMES: &str = "get_container_names";
    pub const CREATE_GROUP: &str = "create_group";
    pub const UNGROUP_GROUP: &str = "ungroup_group";
    pub const CREATE_EMPTY_GROUP: &str = "create_empty_group";
    pub const RESET_GROUP_PROGRESS: &str = "reset_group_progress";
    pub const GET_SOUNDBOARD: &str = "get_soundboard";
    pub const GET_NEW_SOUNDBOARD: &str = "get_new_soundboard";
    pub const ADD_SOUNDBOARD: &str = "add_soundboard";
    pub const MOVE_SOUNDBOARD: &str = "move_soundboard";
    pub const DELETE_SOUNDBOARD: &str = "delete_soundboard";
    pub const EDIT_SOUNDBOARD: &str = "edit_soundboard";
    pub const SET_CURRENT_SOUNDBOARD: &str = "set_current_soundboard";
    pub const GET_CURRENT_SOUNDBOARD: &str = "get_current_soundboard";
    pub const GET_SOUNDBOARDS: &str = "get_soundboards";
    pub const GET_INITIAL_SOUNDBOARD_INDEX: &str = "get_initial_soundboard_index";
    pub const SORT_SOUNDBOARD: &str = "sort_soundboard";
    pub const INSTALL_UPDATE: &str = "install_update";
    pub const QUIT_APP: &str = "quit_app";
    /// The "×" of the title bar, by the setting `closeAction`.
    pub const CLOSE_MAIN_WINDOW: &str = "close_main_window";
    pub const CHECK_UPDATE: &str = "check_update";
    pub const SET_MAIN_DEVICE: &str = "set_main_device";
    pub const SET_SECONDARY_DEVICE: &str = "set_secondary_device";
    pub const LIST_OUTPUT_DEVICES: &str = "list_output_devices";
    pub const UPDATE_DEVICE_VOLUME: &str = "update_device_volume";
    pub const GET_SETTINGS: &str = "get_settings";
    pub const SAVE_SETTINGS: &str = "save_settings";
    pub const EXECUTE_QUICK_ACTION: &str = "execute_quick_action";
    pub const OPEN_REPO: &str = "open_repo";
    pub const OPEN_FEEDBACK: &str = "open_feedback";
    pub const BROWSE_SOUNDS: &str = "browse_sounds";
    pub const BROWSE_FOLDER: &str = "browse_folder";
    pub const GET_NAME_FROM_PATH: &str = "get_name_from_path";
    pub const GET_DEFAULT_MOVE_PATH: &str = "get_default_move_path";
    pub const PARSE_PATH: &str = "parse_path";
    pub const REVEAL_IN_EXPLORER: &str = "reveal_in_explorer";
    /// The keycodes of the assignments Windows would not register, as the last refresh of
    /// the registrations reported them.
    pub const GET_UNAVAILABLE_HOTKEYS: &str = "get_unavailable_hotkeys";
    /// Asks for every registration again, and answers with what Windows still refuses.
    pub const RETRY_HOTKEYS: &str = "retry_hotkeys";
    pub const START_KEY_RECORDING_SESSION: &str = "start_key_recording_session";
    pub const STOP_KEY_RECORDING_SESSION: &str = "stop_key_recording_session";
    pub const SET_TEXT_INPUT_ACTIVE: &str = "set_text_input_active";
    pub const GET_VERSION: &str = "get_version";
    /// The window handed over what it still held, as `flushRequested` asked it to.
    pub const FLUSH_COMPLETED: &str = "flush_completed";
    pub const PLAY: &str = "play";
    pub const STOP: &str = "stop";
    pub const STOP_ALL: &str = "stop_all";
    pub const SEEK: &str = "seek";
    /// The update state whole, without starting a check.
    pub const UPDATES_GET_STATUS: &str = "updates_get_status";
    /// A manual check now.
    pub const UPDATES_CHECK_NOW: &str = "updates_check_now";
    /// The schedule switches and the interval, what the caller names.
    pub const UPDATES_SET_SCHEDULE: &str = "updates_set_schedule";
    /// The update panel hidden for one release version.
    pub const UPDATES_DISMISS: &str = "updates_dismiss";
    /// The signed installer downloaded, verified and started.
    pub const UPDATES_INSTALL_START: &str = "updates_install_start";
    /// A download still on its way given up.
    pub const UPDATES_INSTALL_CANCEL: &str = "updates_install_cancel";
    /// The page of a release, in the browser.
    pub const OPEN_RELEASE: &str = "open_release";
    /// Where the profile is, and where the sounds are in it.
    pub const GET_STORAGE_INFO: &str = "get_storage_info";
    /// The folder of the profile, in the file manager.
    pub const OPEN_CONFIG_FOLDER: &str = "open_config_folder";
    /// The folder the sounds are in, in the file manager.
    pub const OPEN_SOUNDS_FOLDER: &str = "open_sounds_folder";
    /// What a transfer of the sounds would move, where to, and how much of it.
    pub const PREPARE_SOUNDS_TRANSFER: &str = "prepare_sounds_transfer";
    /// The sounds moved, with the progress said as it goes.
    pub const TRANSFER_SOUNDS: &str = "transfer_sounds";
}

/// The commands that load the window. No element calls them, so they are not in `Actions`
/// (`bootstrapCommands`).
pub mod bootstrap {
    pub const GET_INITIAL_CONTENT: &str = "get_initial_content";
    pub const GET_LOCALIZATION: &str = "get_localization";
}

/// Every command the backend registers, in the order of `commands.ts`.
pub const COMMANDS: &[&str] = &[
    command::ADD_SOUNDS,
    command::SAVE_SOUNDBOARDS,
    command::GET_UNFINISHED_IMPORTS,
    command::CANCEL_UNFINISHED_IMPORT,
    command::EDIT_PLAYABLE,
    command::COPY_OR_MOVE_PLAYABLE,
    command::DELETE_PLAYABLE,
    command::GET_SOUND_DATA_FROM_PATHS,
    command::GET_VALID_SOUND_PATHS,
    command::GET_PLAYABLE_ROOT,
    command::GET_PLAYABLE,
    command::GET_CONTAINER_ITEMS,
    command::GET_CONTAINER_NAMES,
    command::CREATE_GROUP,
    command::UNGROUP_GROUP,
    command::CREATE_EMPTY_GROUP,
    command::RESET_GROUP_PROGRESS,
    command::GET_SOUNDBOARD,
    command::GET_NEW_SOUNDBOARD,
    command::ADD_SOUNDBOARD,
    command::MOVE_SOUNDBOARD,
    command::DELETE_SOUNDBOARD,
    command::EDIT_SOUNDBOARD,
    command::SET_CURRENT_SOUNDBOARD,
    command::GET_CURRENT_SOUNDBOARD,
    command::GET_SOUNDBOARDS,
    command::GET_INITIAL_SOUNDBOARD_INDEX,
    command::SORT_SOUNDBOARD,
    command::INSTALL_UPDATE,
    command::QUIT_APP,
    command::CLOSE_MAIN_WINDOW,
    command::CHECK_UPDATE,
    command::SET_MAIN_DEVICE,
    command::SET_SECONDARY_DEVICE,
    command::LIST_OUTPUT_DEVICES,
    command::UPDATE_DEVICE_VOLUME,
    command::GET_SETTINGS,
    command::SAVE_SETTINGS,
    command::EXECUTE_QUICK_ACTION,
    command::OPEN_REPO,
    command::OPEN_FEEDBACK,
    command::BROWSE_SOUNDS,
    command::BROWSE_FOLDER,
    command::GET_NAME_FROM_PATH,
    command::GET_DEFAULT_MOVE_PATH,
    command::PARSE_PATH,
    command::REVEAL_IN_EXPLORER,
    command::GET_UNAVAILABLE_HOTKEYS,
    command::RETRY_HOTKEYS,
    command::START_KEY_RECORDING_SESSION,
    command::STOP_KEY_RECORDING_SESSION,
    command::SET_TEXT_INPUT_ACTIVE,
    command::GET_VERSION,
    command::FLUSH_COMPLETED,
    command::PLAY,
    command::STOP,
    command::STOP_ALL,
    command::SEEK,
    command::UPDATES_GET_STATUS,
    command::UPDATES_CHECK_NOW,
    command::UPDATES_SET_SCHEDULE,
    command::UPDATES_DISMISS,
    command::UPDATES_INSTALL_START,
    command::UPDATES_INSTALL_CANCEL,
    command::OPEN_RELEASE,
    command::GET_STORAGE_INFO,
    command::OPEN_CONFIG_FOLDER,
    command::OPEN_SOUNDS_FOLDER,
    command::PREPARE_SOUNDS_TRANSFER,
    command::TRANSFER_SOUNDS,
    bootstrap::GET_INITIAL_CONTENT,
    bootstrap::GET_LOCALIZATION,
];

/// The events the backend emits (`backendEvents`): the ones the window listens for. The three
/// events of the window itself (`windowStateChanged`, `windowFocusChanged`,
/// `zoomFactorChanged`) are raised by its transport from the Tauri window API, and are not
/// here. `flushRequested` is the one the backend sends the window directly, from the thread of
/// the event loop, and not through the channel of the core. The events emitted straight from
/// the Tauri handle, not through the channel of the core, are the three of the updates
/// (`updateStatusChanged`, `updateInstallProgress`) and the one of the transfer of the sounds
/// (`soundsTransferProgress`).
pub const BACKEND_EVENTS: &[&str] = &[
    "keybindsStateChanged",
    "overlapSoundsStateChanged",
    "loopSoundsChanged",
    "settingsChanged",
    "playablesAdded",
    "playableChanged",
    "playableRemoved",
    "soundsAddFailed",
    "groupProgressChanged",
    "soundboardAdded",
    "soundboardChanged",
    "soundboardRemoved",
    "containerSorted",
    "currentSoundboardChanged",
    "flushRequested",
    "updateStatusChanged",
    "updateInstallProgress",
    "soundsTransferProgress",
    "play",
    "stop",
    "playing",
    "notPlaying",
    "playError",
    "playbackEvent",
];

/// The codes of the error registry. Each has a message of its own under `errors.<code>` in the
/// catalogs of the interface, which is what the user reads; the text of the backend is for the
/// logs.
pub mod error_code {
    /// What the window could not make sense of, or the backend did not classify.
    pub const IPC_UNKNOWN: &str = "ipc.unknown";
    pub const LIBRARY_NOT_FOUND: &str = "library.notFound";
    pub const LIBRARY_SAVE_FAILED: &str = "library.saveFailed";
    pub const SETTINGS_SAVE_FAILED: &str = "settings.saveFailed";
    pub const SOUNDS_ADD_FAILED: &str = "sounds.addFailed";
    /// The sounds could not be moved to the folder they were asked for; nothing was lost,
    /// and asking again may work.
    pub const STORAGE_TRANSFER_FAILED: &str = "storage.transferFailed";
    /// The folder the sounds were to move into already holds sounds of its own: nothing is
    /// merged by itself.
    pub const STORAGE_MANUAL_TRANSFER: &str = "storage.manualTransferRequired";
    /// A combination another assignment already holds; the save was refused and what held
    /// it is named in the message. Nothing was moved: the owner keeps its keys.
    pub const HOTKEY_CONFLICT: &str = "hotkeyConflict";
    /// The combination was saved, but Windows would not register it: it fires nothing
    /// until the registration is asked for again and granted.
    pub const HOTKEY_UNAVAILABLE: &str = "hotkeyUnavailable";
}

/// What a command that fails rejects with: `{ code, message, retryable }`, the envelope the
/// window reads as a `CommandErrorDto`. Never the text alone: the window shows the message of
/// the code in the language of the interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl CommandError {
    pub fn new(code: &str, message: impl Into<String>, retryable: bool) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
            retryable,
        }
    }

    /// Something the window asked for by uuid is no longer in the library.
    pub fn not_found(what: impl fmt::Display) -> Self {
        Self::new(
            error_code::LIBRARY_NOT_FOUND,
            format!("{what} is not in the library"),
            false,
        )
    }

    /// The soundboards could not be written; what was changed in memory stands.
    pub fn library_save_failed(error: impl fmt::Display) -> Self {
        Self::new(error_code::LIBRARY_SAVE_FAILED, error.to_string(), false)
    }

    /// The settings could not be written, and are as they were.
    pub fn settings_save_failed(error: impl fmt::Display) -> Self {
        Self::new(error_code::SETTINGS_SAVE_FAILED, error.to_string(), false)
    }

    /// The sounds could not be added, for a reason that is neither a move nor a save.
    pub fn sounds_add_failed(error: impl fmt::Display) -> Self {
        Self::new(error_code::SOUNDS_ADD_FAILED, error.to_string(), false)
    }

    /// A failure the registry has no code of its own for.
    pub fn unknown(error: impl fmt::Display) -> Self {
        Self::new(error_code::IPC_UNKNOWN, error.to_string(), false)
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for CommandError {}

impl From<CoreError> for CommandError {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::NotFound(what) => Self::not_found(what),
            other => Self::unknown(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CommandError, BACKEND_EVENTS, COMMANDS};

    /// The string literals of the object (or array) that `open` starts in a TypeScript source,
    /// up to `close`: the values of `name: "value"` entries and the bare `"value"` ones alike.
    fn literals(source: &str, open: &str, close: &str) -> Vec<String> {
        let start = source
            .find(open)
            .unwrap_or_else(|| panic!("`{open}` is not in the source anymore"))
            + open.len();
        let end = start + source[start..].find(close).expect("the closing marker");
        source[start..end]
            .split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn every_command_of_the_window_is_registered_and_nothing_else_is() {
        let source = include_str!("../../src/transport/commands.ts");

        let mut expected = literals(source, "export const commandNames = {", "} as const");
        expected.extend(literals(
            source,
            "export const bootstrapCommands = {",
            "} as const",
        ));
        expected.sort_unstable();

        let mut registered = COMMANDS.to_vec();
        registered.sort_unstable();
        assert_eq!(registered, expected);
    }

    #[test]
    fn every_registered_command_is_a_tauri_command_by_that_name() {
        let sources = [
            include_str!("commands/audio.rs"),
            include_str!("commands/bootstrap.rs"),
            include_str!("commands/dialogs.rs"),
            include_str!("commands/input.rs"),
            include_str!("commands/library.rs"),
            include_str!("commands/settings.rs"),
            include_str!("commands/storage.rs"),
            include_str!("commands/updates.rs"),
        ];
        for name in COMMANDS {
            // Sync or async, each is a function by that name.
            let defined = sources
                .iter()
                .any(|source| source.contains(&format!("fn {name}(")));
            assert!(defined, "no command function is called `{name}`");
        }

        // And each is in the list `invoke_handler` is given, as the path of its function.
        let module = include_str!("commands/mod.rs");
        let list = module
            .split_once("tauri::generate_handler![")
            .expect("the list of the handler")
            .1;
        let list = list.split(']').next().expect("the end of the list");
        let registered: Vec<&str> = list
            .split([',', '\n'])
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .collect();
        assert!(
            registered
                .iter()
                .all(|path| path.starts_with("$crate::commands::")),
            "the list has what is not a path to a command: {registered:?}"
        );
        let missing: Vec<&str> = COMMANDS
            .iter()
            .filter(|name| {
                !registered
                    .iter()
                    .any(|path| path.rsplit("::").next() == Some(**name))
            })
            .copied()
            .collect();
        assert!(missing.is_empty(), "not in generate_handler!: {missing:?}");
        assert_eq!(
            registered.len(),
            COMMANDS.len(),
            "a command is listed twice"
        );
    }

    #[test]
    fn the_window_listens_to_the_events_the_backend_emits() {
        let source = include_str!("../../src/transport/commands.ts");
        let listened = literals(
            source,
            "export const backendEvents = [",
            "] as const satisfies",
        );
        assert_eq!(listened, BACKEND_EVENTS);
    }

    #[test]
    fn a_failed_command_rejects_with_the_envelope_of_the_window() {
        let error = CommandError::new("library.saveFailed", "disk full", false);
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            serde_json::json!({ "code": "library.saveFailed", "message": "disk full", "retryable": false })
        );
        assert_eq!(error.to_string(), "[library.saveFailed] disk full");
    }

    #[test]
    fn the_codes_have_a_message_in_both_catalogs() {
        let english: serde_json::Value =
            serde_json::from_str(include_str!("../../locales/en.json")).unwrap();
        let russian: serde_json::Value =
            serde_json::from_str(include_str!("../../locales/ru.json")).unwrap();
        for code in [
            super::error_code::IPC_UNKNOWN,
            super::error_code::LIBRARY_NOT_FOUND,
            super::error_code::LIBRARY_SAVE_FAILED,
            super::error_code::SETTINGS_SAVE_FAILED,
            super::error_code::SOUNDS_ADD_FAILED,
            super::error_code::STORAGE_TRANSFER_FAILED,
            super::error_code::STORAGE_MANUAL_TRANSFER,
        ] {
            let key = format!("errors.{code}");
            assert!(english["messages"][&key].is_string(), "{key} in en.json");
            assert!(russian["messages"][&key].is_string(), "{key} in ru.json");
        }
    }
}
