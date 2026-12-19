//! The commands over the folders: where the profile and the sounds are, the opening of both
//! in the file manager, and the transfer of the sounds to another folder
//! (`docs/roadmaps/10-folders.md`, after `commands/storage.rs` of `app-tts-v2`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use ms_core::models::{PlayableNode, SoundboardData};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::commands::on_blocking;
use crate::ipc::{error_code, CommandError};
use crate::state::{backup_blocked_error, App, AppState, Core};
use crate::storage_transfer::{self, TransferError, TransferPhase};

/// The progress of a transfer, said while the copying goes on. Emitted straight from the
/// Tauri handle, not through the channel of the core.
pub(crate) const SOUNDS_TRANSFER_PROGRESS_EVENT: &str = "soundsTransferProgress";

/// One transfer of the sounds at a time: two at once would copy the same files twice over.
static TRANSFER_GUARD: OnceLock<Mutex<()>> = OnceLock::new();

fn transfer_guard() -> &'static Mutex<()> {
    TRANSFER_GUARD.get_or_init(|| Mutex::new(()))
}

/// What a transfer that cannot go ahead is told as: the conflict of two filled folders has
/// a code of its own — nothing is merged by itself — and the rest is worth asking again.
fn transfer_command_error(error: TransferError) -> CommandError {
    match error {
        TransferError::ManualTransferRequired => CommandError::new(
            error_code::STORAGE_MANUAL_TRANSFER,
            error.to_string(),
            false,
        ),
        failed @ TransferError::Failed(_) => CommandError::new(
            error_code::STORAGE_TRANSFER_FAILED,
            failed.to_string(),
            true,
        ),
    }
}

/// Where the profile is, and where the sounds are in it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageInfo {
    pub config_dir: String,
    pub sounds_dir: String,
    pub is_default_sounds_dir: bool,
}

/// What preparing a transfer found: what moves, where to, and how much of it there is.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferPrepareInfo {
    pub source_path: String,
    pub target_path: String,
    pub total_bytes: u64,
}

/// What a completed transfer left the folders as.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferSoundsResult {
    pub path: String,
    pub is_default: bool,
}

/// The progress of a running transfer, as the event carries it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TransferProgressPayload {
    operation_id: String,
    phase: &'static str,
    completed_bytes: u64,
    total_bytes: u64,
}

/// Where the profile is, and where the sounds are in it.
#[tauri::command]
pub fn get_storage_info(state: State<'_, AppState>) -> StorageInfo {
    let app = &state.0;
    let settings = app.settings();
    let storage = app.storage();
    StorageInfo {
        config_dir: storage.dir().to_string_lossy().into_owned(),
        sounds_dir: storage
            .sounds_location(&settings)
            .to_string_lossy()
            .into_owned(),
        is_default_sounds_dir: settings.sounds_location.as_os_str().is_empty(),
    }
}

/// The folder of the profile, in the file manager of the platform. Made when it is not there
/// yet: a profile that nothing was saved to may have none.
#[tauri::command]
pub async fn open_config_folder(state: State<'_, AppState>) -> Result<(), CommandError> {
    open_folder(state.0.storage().dir().to_path_buf()).await
}

/// The folder the sounds are in now, in the file manager of the platform.
#[tauri::command]
pub async fn open_sounds_folder(state: State<'_, AppState>) -> Result<(), CommandError> {
    let settings = state.0.settings();
    open_folder(state.0.storage().sounds_location(&settings)).await
}

async fn open_folder(dir: PathBuf) -> Result<(), CommandError> {
    on_blocking(move || {
        std::fs::create_dir_all(&dir).map_err(|error| {
            CommandError::unknown(format!("{} could not be created: {error}", dir.display()))
        })?;
        let dir = dir.canonicalize().map_err(|error| {
            CommandError::unknown(format!("{} could not be resolved: {error}", dir.display()))
        })?;
        // The opener asks the system, which takes as long as the system pleases: the work
        // runs off the thread of the event loop, as [`on_blocking`] does.
        tauri_plugin_opener::open_path(&dir, None::<&str>).map_err(CommandError::unknown)
    })
    .await?
}

/// The target of a transfer: the folder the window picked, or the standard one for a reset.
fn resolve_target(app: &App, path: &Option<String>) -> PathBuf {
    match picked_path(path) {
        Some(picked) => PathBuf::from(picked),
        None => app.storage().default_sounds_dir().to_path_buf(),
    }
}

/// What the window picked, without the whitespace around it: `None` for nothing, which is
/// the reset.
fn picked_path(path: &Option<String>) -> Option<String> {
    path.as_deref()
        .map(str::trim)
        .filter(|picked| !picked.is_empty())
        .map(str::to_owned)
}

/// What the settings name for the sounds after the transfer: the folder picked, or nothing
/// for the standard one.
fn new_sounds_setting(path: &Option<String>) -> Option<String> {
    picked_path(path)
}

/// Scans the sounds and checks the target: what a transfer would move, where to, and how
/// much of it there is. Nothing is created, and nothing stops another transfer from being
/// asked for meanwhile: the check is made again when one is confirmed.
#[tauri::command]
pub async fn prepare_sounds_transfer(
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<TransferPrepareInfo, CommandError> {
    let app = state.0.clone();
    on_blocking(move || prepare_of(&app, path)).await?
}

fn prepare_of(app: &App, path: Option<String>) -> Result<TransferPrepareInfo, CommandError> {
    let settings = app.settings();
    let source = app.storage().sounds_location(&settings);
    let target = resolve_target(app, &path);
    let config_dir = app.storage().dir().to_path_buf();
    let plan = storage_transfer::build_transfer_plan(&source, &target, &config_dir)
        .map_err(transfer_command_error)?;
    Ok(TransferPrepareInfo {
        source_path: source.to_string_lossy().into_owned(),
        target_path: target.to_string_lossy().into_owned(),
        total_bytes: plan.total_bytes,
    })
}

/// Moves the sounds to the folder, or back to the standard one with `path` left out. The
/// progress arrives as [`SOUNDS_TRANSFER_PROGRESS_EVENT`] under the `operation_id` the
/// window names the attempt with; the answer comes once the sounds are copied, the profile
/// is saved, and the old folder is cleaned out.
#[tauri::command]
pub async fn transfer_sounds(
    state: State<'_, AppState>,
    app_handle: AppHandle,
    path: Option<String>,
    operation_id: String,
) -> Result<TransferSoundsResult, CommandError> {
    let app = state.0.clone();
    on_blocking(move || transfer_of(&app, &app_handle, path, operation_id)).await?
}

fn transfer_of(
    app: &Arc<App>,
    app_handle: &AppHandle,
    path: Option<String>,
    operation_id: String,
) -> Result<TransferSoundsResult, CommandError> {
    let _guard = transfer_guard().try_lock().map_err(|_| {
        CommandError::new(
            error_code::STORAGE_TRANSFER_FAILED,
            "a transfer of the sounds is already under way",
            false,
        )
    })?;

    let settings = app.settings();
    let source = app.storage().sounds_location(&settings);
    let target = resolve_target(app, &path);
    let config_dir = app.storage().dir().to_path_buf();
    let plan = storage_transfer::build_transfer_plan(&source, &target, &config_dir)
        .map_err(transfer_command_error)?;

    let op = operation_id.clone();
    let emitter = app_handle.clone();
    let mut progress = move |phase: TransferPhase, completed: u64, total: u64| {
        let _ = emitter.emit(
            SOUNDS_TRANSFER_PROGRESS_EVENT,
            TransferProgressPayload {
                operation_id: op.clone(),
                phase: phase.as_str(),
                completed_bytes: completed,
                total_bytes: total,
            },
        );
    };

    let app_for_persist = Arc::clone(app);
    let old_root = source.clone();
    let new_root = target.clone();
    let new_setting = new_sounds_setting(&path);
    let persist = move || {
        app_for_persist
            .request(move |core| core.commit_sounds_transfer(&old_root, &new_root, new_setting))
            .map_err(|error| error.to_string())
            .and_then(|saved| saved.map_err(|error| error.to_string()))
    };

    storage_transfer::execute_transfer(plan, &mut progress, persist)
        .map_err(transfer_command_error)?;

    let settings = app.settings();
    Ok(TransferSoundsResult {
        path: app
            .storage()
            .sounds_location(&settings)
            .to_string_lossy()
            .into_owned(),
        is_default: settings.sounds_location.as_os_str().is_empty(),
    })
}

/// The part of `path` that is under `root`, with the separators of Windows: `None` when the
/// file is not inside the folder. The letters are compared the way Windows reads a path —
/// without a mind for their case — and kept the way they were written.
fn relative_to(path: &Path, root: &Path) -> Option<String> {
    let key = |text: &str| text.replace('/', "\\").to_ascii_lowercase();
    let path_text = path.to_string_lossy();
    let root_key = key(root.to_string_lossy().trim_end_matches('\\'));
    let path_key = key(&path_text);
    if !path_key.starts_with(&root_key) {
        return None;
    }
    let rest = path_key[root_key.len()..].strip_prefix('\\')?;
    // The letters were only read, not rewritten: the same count of bytes, so the tail of the
    // key is the tail of the path as it was written — said with the separators of Windows,
    // the way the paths of the application are written.
    let start = path_text.len() - rest.len();
    Some(path_text[start..].replace('/', "\\"))
}

/// The sounds inside the old folder follow it: their `path` carries the new folder in the
/// place of the old one. A sound the user pointed at themselves, outside the folder, and the
/// linked folder of a soundboard are left as they are.
fn rewrite_sound_paths(soundboards: &mut [SoundboardData], old_root: &Path, new_root: &Path) {
    fn rewrite(node: &mut PlayableNode, old_root: &str, new_root: &str) {
        match node {
            PlayableNode::Sound(sound) => {
                if let Some(rest) = relative_to(&sound.path, Path::new(old_root)) {
                    // The root of a drive carries its separator with it; any other folder is
                    // joined with one.
                    let joiner = if new_root.ends_with('\\') { "" } else { "\\" };
                    sound.path = PathBuf::from(format!("{new_root}{joiner}{rest}"));
                }
            }
            PlayableNode::Group(group) => {
                for child in &mut group.children {
                    rewrite(child, old_root, new_root);
                }
            }
        }
    }
    let old_root = old_root.to_string_lossy();
    let new_root = new_root.to_string_lossy();
    for board in soundboards {
        for child in &mut board.children {
            rewrite(child, &old_root, &new_root);
        }
    }
}

impl Core {
    /// Finishes a transfer of the sounds: the soundboards are told of the new folder first,
    /// then the settings name it (`None` for the standard one), and both are on disk before
    /// the caller deletes anything of the old folder. A save that fails puts both back — on
    /// disk as far as it can be helped, and in memory all the same — so that an attempt
    /// again starts from where this one started.
    pub(crate) fn commit_sounds_transfer(
        &mut self,
        old_root: &Path,
        new_root: &Path,
        new_setting: Option<String>,
    ) -> Result<(), ms_core::ports::CoreError> {
        if self.backup_blocked {
            return Err(backup_blocked_error());
        }
        // The soundboards first: the paths they carry are what the copy has made true
        // already, and a refusal of the settings after this is taken back the easier.
        let boards_before = self.soundboards.clone();
        rewrite_sound_paths(&mut self.soundboards, old_root, new_root);
        if let Err(error) = self.save_library() {
            self.soundboards = boards_before;
            return Err(error);
        }
        let settings_before = self.settings();
        self.edit_settings(|settings| {
            settings.sounds_location = new_setting.unwrap_or_default().into();
        });
        let saved = self.settings();
        if let Err(error) = self.save_settings_file(&saved) {
            self.soundboards = boards_before;
            self.edit_settings(|settings| {
                settings.sounds_location = settings_before.sounds_location.clone();
            });
            // The soundboards were written with the new paths: they go back too, so that
            // what is on disk says the same as what the folder still holds.
            if let Err(resave) = self.save_library() {
                log::error!("Soundboards.json could not be put back after a refused save of the settings: {resave}");
            }
            return Err(error);
        }
        self.library_changed();
        self.settings_applied();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{picked_path, relative_to, rewrite_sound_paths};
    use ms_core::models::{
        BaseData, GroupBusyPolicy, GroupData, GroupMode, PlayableNode, SoundData, SoundboardData,
    };
    use std::path::{Path, PathBuf};

    fn base(name: &str) -> BaseData {
        BaseData {
            uuid: name.to_owned(),
            name: name.to_owned(),
            volume: 1.0,
            keys: Vec::new(),
        }
    }

    fn sound(name: &str, path: &str) -> PlayableNode {
        PlayableNode::Sound(SoundData {
            base: base(name),
            path: PathBuf::from(path),
        })
    }

    #[test]
    fn a_sound_inside_the_folder_gains_the_new_one() {
        let rest = relative_to(Path::new(r"D:\Sounds\a\b.mp3"), Path::new(r"D:\Sounds"));
        assert_eq!(rest.as_deref(), Some(r"a\b.mp3"));
        // A different drive, a name that only starts like the folder, the folder itself.
        assert_eq!(
            relative_to(Path::new(r"D:\Other\a.mp3"), Path::new(r"D:\Sounds")),
            None
        );
        assert_eq!(
            relative_to(Path::new(r"D:\SoundsMore\a.mp3"), Path::new(r"D:\Sounds")),
            None
        );
        assert_eq!(
            relative_to(Path::new(r"D:\Sounds"), Path::new(r"D:\Sounds")),
            None
        );
        // The case of Windows and the separators either way: matched, and kept as written.
        assert_eq!(
            relative_to(Path::new("D:/sounds/Sub/Tone.WAV"), Path::new(r"d:\SOUNDS")).as_deref(),
            Some(r"Sub\Tone.WAV")
        );
    }

    #[test]
    fn only_the_sounds_of_the_folder_follow_it() {
        let mut boards = vec![SoundboardData {
            base: base("board"),
            linked_folder: Some(PathBuf::from(r"D:\Sounds")),
            children: vec![
                sound("in", r"D:\Sounds\one.mp3"),
                sound("outside", r"E:\Music\two.mp3"),
                PlayableNode::Group(GroupData {
                    base: base("group"),
                    children: vec![
                        sound("nested", r"D:\Sounds\sub\three.mp3"),
                        sound("cousin", r"D:\Sounds2\four.mp3"),
                    ],
                    mode: GroupMode::Sequence,
                    busy_policy: GroupBusyPolicy::App,
                    progress: None,
                }),
            ],
        }];
        rewrite_sound_paths(
            &mut boards,
            Path::new(r"D:\Sounds"),
            Path::new(r"C:\Library\Sounds"),
        );
        assert_eq!(
            boards[0].linked_folder.as_deref(),
            Some(Path::new(r"D:\Sounds"))
        );
        assert_eq!(boards[0].children[0].uuid(), "in");
        assert_eq!(
            path_of(&boards[0].children[0]),
            r"C:\Library\Sounds\one.mp3"
        );
        assert_eq!(path_of(&boards[0].children[1]), r"E:\Music\two.mp3");
        let group = &boards[0].children[2];
        let PlayableNode::Group(group) = group else {
            panic!("the second child is a group");
        };
        assert_eq!(
            path_of(&group.children[0]),
            r"C:\Library\Sounds\sub\three.mp3"
        );
        assert_eq!(path_of(&group.children[1]), r"D:\Sounds2\four.mp3");
    }

    fn path_of(node: &PlayableNode) -> &Path {
        let PlayableNode::Sound(sound) = node else {
            panic!("a sound was expected");
        };
        &sound.path
    }

    #[test]
    fn what_the_window_picked_is_trimmed_and_nothing_is_a_reset() {
        assert_eq!(
            picked_path(&Some(" D:\\Sounds ".to_owned())).as_deref(),
            Some(r"D:\Sounds")
        );
        assert_eq!(picked_path(&Some("   ".to_owned())), None);
        assert_eq!(picked_path(&Some(String::new())), None);
        assert_eq!(picked_path(&None), None);
    }
}
