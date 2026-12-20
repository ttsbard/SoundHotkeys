//! The three JSON files of the application, under `<app data>/SoundHotkeys`, read and written
//! the way `dataAccess.ts` does it.
//!
//! A file is saved whole or not at all ([`crate::persistence`]), and the saves of one file land
//! in the order they were called in. `Soundboards.json` of a version before uuids is migrated
//! as it is read: every node gets a uuid of its own, written to disk at once, so that the saved
//! playback progress keeps belonging to its groups.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, OnceLock, PoisonError},
};

use ms_core::{
    models::{BaseData, PlaybackStateData, SettingsData, SoundboardData},
    ports::CoreError,
};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::persistence::{config_write_lock, write_json_atomically};

/// The file name of the settings.
pub const SETTINGS_FILE: &str = "settings.json";
/// The file name of the soundboards.
pub const SOUNDBOARDS_FILE: &str = "soundboards.json";
/// The file name of the playback progress.
pub const PLAYBACK_STATE_FILE: &str = "playbackState.json";
/// The file name of the remembered import operations.
pub const IMPORT_OPERATIONS_FILE: &str = "ImportOperations.json";

/// The folder of the profile inside the app data directory.
const PROFILE_DIR: &str = "SoundHotkeys";
/// Where imported sounds go when the settings name no folder.
const SOUNDS_DIR: &str = "sounds";
/// What a soundboard that has nothing saved yet is called.
const DEFAULT_SOUNDBOARD_NAME: &str = "Default";

/// The profile of the application: its three JSON files in `<app data>/SoundHotkeys`.
#[derive(Debug, Clone)]
pub struct Storage {
    dir: PathBuf,
    sounds_dir: PathBuf,
}

/// What [`Storage::load_soundboards`] made of the saved file.
#[derive(Debug)]
pub struct LoadedSoundboards {
    /// The soundboards to start with.
    pub soundboards: Vec<SoundboardData>,
    /// The uuid migration: `Some(Ok(()))` when uuids were assigned and written back at once;
    /// `Some(Err(_))` when that write failed, in which case the soundboards are usable all the
    /// same and the migration is done again on the next start. `None` when every node already
    /// had a uuid of its own.
    pub migration: Option<Result<(), CoreError>>,
}

impl LoadedSoundboards {
    fn new(soundboards: Vec<SoundboardData>) -> Self {
        Self {
            soundboards,
            migration: None,
        }
    }
}

impl Storage {
    /// The profile under `app_data`: `<app_data>/SoundHotkeys`.
    pub fn new(app_data: impl AsRef<Path>) -> Self {
        let dir = app_data.as_ref().join(PROFILE_DIR);
        let sounds_dir = dir.join(SOUNDS_DIR);
        Self { dir, sounds_dir }
    }

    /// The folder of the profile.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// `<app data>/SoundHotkeys/Settings.json`.
    pub fn settings_path(&self) -> PathBuf {
        self.dir.join(SETTINGS_FILE)
    }

    /// `<app data>/SoundHotkeys/Soundboards.json`.
    pub fn soundboards_path(&self) -> PathBuf {
        self.dir.join(SOUNDBOARDS_FILE)
    }

    /// `<app_data>/SoundHotkeys/playbackState.json`.
    pub fn playback_state_path(&self) -> PathBuf {
        self.dir.join(PLAYBACK_STATE_FILE)
    }

    /// `<app_data>/SoundHotkeys/ImportOperations.json`.
    pub fn import_operations_path(&self) -> PathBuf {
        self.dir.join(IMPORT_OPERATIONS_FILE)
    }

    /// `<app data>/SoundHotkeys/sounds`: where imported sounds go when the settings name no
    /// folder (`MS.defaultSoundsPath`).
    pub fn default_sounds_dir(&self) -> &Path {
        &self.sounds_dir
    }

    /// The folder an import moves files to: the one the settings name, or the default one when
    /// they name none.
    pub fn sounds_location(&self, settings: &SettingsData) -> PathBuf {
        if settings.sounds_location.as_os_str().is_empty() {
            self.sounds_dir.clone()
        } else {
            settings.sounds_location.clone()
        }
    }

    /// The saved settings, or those of a new profile when there is no file yet. A file that
    /// cannot be read or parsed is an error, and stays as it is.
    pub fn load_settings(&self) -> Result<SettingsData, CoreError> {
        match self.read_json(&self.settings_path())? {
            // A file that is not an object at all gives a new profile, like a missing file does.
            Some(value) => Ok(serde_json::from_value(value)?),
            None => Ok(SettingsData::default()),
        }
    }

    /// Saves the settings, all of them, as `Settings.json`.
    pub fn save_settings(&self, settings: &SettingsData) -> Result<(), CoreError> {
        self.write_json(&self.settings_path(), &to_json(settings)?)
    }

    /// The saved soundboards, or one new `Default` soundboard when there is no file yet. A
    /// file that cannot be read or parsed is an error, and stays as it is.
    ///
    /// Every soundboard and playable comes out with a uuid of its own. Old files have none, and
    /// copied or imported data can contain duplicates: the first node that carries a uuid keeps
    /// it, the others get a new one, and the result is written to disk right away (see
    /// [`LoadedSoundboards::migration`]).
    pub fn load_soundboards(&self) -> Result<LoadedSoundboards, CoreError> {
        self.load_soundboards_inner(true)
    }

    /// As [`Storage::load_soundboards`], but nothing is written to disk: the uuids assigned to
    /// an old file live in memory only, and [`LoadedSoundboards::migration`] is `None`. For a
    /// start whose profile must stay as it is on disk.
    pub fn load_soundboards_no_write(&self) -> Result<LoadedSoundboards, CoreError> {
        self.load_soundboards_inner(false)
    }

    fn load_soundboards_inner(
        &self,
        write_migration: bool,
    ) -> Result<LoadedSoundboards, CoreError> {
        let Some(saved) = self.read_json(&self.soundboards_path())? else {
            return Ok(LoadedSoundboards::new(vec![new_soundboard(
                DEFAULT_SOUNDBOARD_NAME,
            )]));
        };
        let Some(list) = saved.get("soundboards").and_then(Value::as_array) else {
            return Ok(LoadedSoundboards::new(vec![new_soundboard(
                DEFAULT_SOUNDBOARD_NAME,
            )]));
        };

        let mut list = list.clone();
        let migrated = ensure_unique_uuids(&mut list);
        let soundboards = list
            .iter()
            .map(|saved| serde_json::from_value(saved.clone()).map_err(CoreError::from))
            .collect::<Result<Vec<SoundboardData>, _>>()?;

        // The uuids key the saved playback progress and the interface settings: stored only in
        // memory, they would be generated anew on every start until the user edits something.
        let migration = if write_migration {
            migrated.then(|| self.save_soundboards(&soundboards))
        } else {
            None
        };
        Ok(LoadedSoundboards {
            soundboards,
            migration,
        })
    }

    /// Saves the soundboards as `Soundboards.json`.
    pub fn save_soundboards(&self, soundboards: &[SoundboardData]) -> Result<(), CoreError> {
        let file = SoundboardsFile { soundboards };
        self.write_json(&self.soundboards_path(), &to_json(&file)?)
    }

    /// The saved playback progress, or an empty one when there is no file yet. A file that
    /// cannot be read or parsed is an error, and stays as it is.
    pub fn load_playback_state(&self) -> Result<PlaybackStateData, CoreError> {
        match self.read_json(&self.playback_state_path())? {
            Some(value) if value.is_object() => Ok(serde_json::from_value(value)?),
            // Without the object, or with something else in its place, the state is empty.
            _ => Ok(PlaybackStateData::default()),
        }
    }

    /// Saves the playback progress as `playbackState.json`.
    pub fn save_playback_state(&self, state: &PlaybackStateData) -> Result<(), CoreError> {
        self.write_json(&self.playback_state_path(), &to_json(state)?)
    }

    /// The remembered import operations, or default when there is no file yet.
    pub fn load_import_operations<T: serde::de::DeserializeOwned + Default>(
        &self,
    ) -> Result<T, CoreError> {
        let text = match fs::read_to_string(self.import_operations_path()) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(T::default()),
            Err(error) => return Err(error.into()),
        };
        Ok(serde_json::from_str(&text)?)
    }

    /// Saves the remembered import operations atomically as `ImportOperations.json`.
    pub fn save_import_operations<T: Serialize>(&self, operations: &T) -> Result<(), CoreError> {
        self.write_json(&self.import_operations_path(), &to_json(operations)?)
    }

    /// The JSON of a file; `None` when there is no file yet.
    fn read_json(&self, path: &Path) -> Result<Option<Value>, CoreError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        Ok(Some(serde_json::from_str(&text)?))
    }

    /// Saves a file the way `writeFileAtomic` does: in call order, under the write lock,
    /// through a temporary file that replaces the old one only once it is complete. The folder
    /// is created when it does not exist yet.
    fn write_json(&self, path: &Path, content: &str) -> Result<(), CoreError> {
        let turn = Writes::turn(path);
        #[cfg(test)]
        test_hooks::before_write(path)?;
        turn.wait();
        let _guard = config_write_lock()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_json_atomically(path, content)
    }
}

/// A new soundboard with a fresh uuid, full volume and no hotkey, like `Soundboard.getDefault`.
pub fn new_soundboard(name: impl Into<String>) -> SoundboardData {
    SoundboardData {
        base: BaseData::new(name),
        linked_folder: None,
        children: Vec::new(),
    }
}

/// The shape of `Soundboards.json`.
#[derive(Serialize)]
struct SoundboardsFile<'a> {
    soundboards: &'a [SoundboardData],
}

/// Gives every soundboard and playable a uuid of its own (`ensureUniqueUuids`): the first node
/// that carries a non-empty uuid no node before it had keeps it, every other one gets a new one.
/// Returns whether any uuid was replaced.
fn ensure_unique_uuids(soundboards: &mut [Value]) -> bool {
    let mut seen = HashSet::new();
    soundboards.iter_mut().fold(false, |changed, soundboard| {
        claim_uuid(soundboard, &mut seen) | claim_children(soundboard, &mut seen) | changed
    })
}

/// The playables inside a node: under whichever of the names the fork reads children from they
/// are saved.
fn claim_children(node: &mut Value, seen: &mut HashSet<String>) -> bool {
    let mut changed = false;
    if let Some(object) = node.as_object_mut() {
        for name in ["playables", "sounds", "children"] {
            if let Some(children) = object.get_mut(name).and_then(Value::as_array_mut) {
                for child in children {
                    changed |= claim_uuid(child, seen) | claim_children(child, seen);
                }
            }
        }
    }
    changed
}

fn claim_uuid(node: &mut Value, seen: &mut HashSet<String>) -> bool {
    let Some(object) = node.as_object_mut() else {
        return false;
    };
    let unique = object
        .get("uuid")
        .and_then(Value::as_str)
        .filter(|uuid| !uuid.is_empty() && !seen.contains(*uuid))
        .map(str::to_owned);
    let replaced = unique.is_none();
    let uuid = unique.unwrap_or_else(|| {
        let uuid = Uuid::new_v4().to_string();
        object.insert("uuid".to_owned(), Value::String(uuid.clone()));
        uuid
    });
    // A replaced uuid is taken as well: a later node that carries the old duplicate gets a new one.
    seen.insert(uuid);
    replaced
}

/// Serialize profile files with a consistent four-space indent.
pub fn to_json<T: Serialize>(value: &T) -> Result<String, CoreError> {
    let mut buffer = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    value.serialize(&mut serde_json::Serializer::with_formatter(
        &mut buffer,
        formatter,
    ))?;
    String::from_utf8(buffer).map_err(|error| CoreError::Other(error.to_string()))
}

// =====================================================================================
// Saves in call order
// =====================================================================================

/// The saves of each file, in the order they were called in (`writeQueues`): a save waits for
/// the ones called before it, so an older save that is slow on its way can never overwrite a
/// newer one.
struct Writes {
    /// How the save that has the file at the moment ends.
    last_turn: Mutex<HashMap<PathBuf, Arc<TurnEnd>>>,
}

/// Whether a turn to save a file is over.
struct TurnEnd(Mutex<bool>, Condvar);

impl TurnEnd {
    fn new(done: bool) -> Self {
        Self(Mutex::new(done), Condvar::new())
    }

    fn wait(&self) {
        let mut done = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        while !*done {
            done = self.1.wait(done).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn finish(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.1.notify_all();
    }
}

impl Writes {
    /// Takes the place at the end of the line for `path`, at call time.
    fn turn(path: &Path) -> Turn {
        static WRITES: OnceLock<Writes> = OnceLock::new();
        let writes = WRITES.get_or_init(|| Writes {
            last_turn: Mutex::new(HashMap::new()),
        });
        let mut last_turn = writes
            .last_turn
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let previous = last_turn
            .get(path)
            .cloned()
            .unwrap_or_else(|| Arc::new(TurnEnd::new(true)));
        let mine = Arc::new(TurnEnd::new(false));
        last_turn.insert(path.to_path_buf(), Arc::clone(&mine));
        Turn { previous, mine }
    }
}

/// A save's turn: taken when a `save_*` is called, given up when it returns.
struct Turn {
    previous: Arc<TurnEnd>,
    mine: Arc<TurnEnd>,
}

impl Turn {
    /// Waits for the saves called before this one to be over.
    fn wait(&self) {
        self.previous.wait();
    }
}

impl Drop for Turn {
    // Also on a failure or a panic: the next save must not be kept waiting.
    fn drop(&mut self) {
        self.mine.finish();
    }
}

/// What the fork's tests have by replacing `fsp.writeFile` and `fs.rename`: how often a file was
/// written, a write parked halfway as on a slow disk, and a write made to fail.
#[cfg(test)]
pub(crate) mod test_hooks {
    use super::*;

    #[derive(Default)]
    struct Started {
        writes: Vec<PathBuf>,
        gates: HashMap<PathBuf, Arc<Gate>>,
        /// How many of the next writes of a file fail.
        failures: HashMap<PathBuf, usize>,
    }

    /// Parks the next write of a file: it holds its turn until it is released.
    struct Gate {
        state: Mutex<(bool, bool)>,
        reached: Condvar,
        open: Condvar,
    }

    static STARTED: OnceLock<Mutex<Started>> = OnceLock::new();

    fn started() -> &'static Mutex<Started> {
        STARTED.get_or_init(|| Mutex::new(Started::default()))
    }

    /// How often a save of the file was called since the process started, whether it went
    /// through or not.
    pub fn writes(path: &Path) -> usize {
        started()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .writes
            .iter()
            .filter(|written| *written == path)
            .count()
    }

    /// Makes the next `count` writes of a file fail.
    pub fn fail_next_writes_of(path: &Path, count: usize) {
        started()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .failures
            .insert(path.to_path_buf(), count);
    }

    /// Parks the next write of a file: it holds its turn until [`Parked::release`] is called.
    pub fn park_next_write_of(path: &Path) -> Parked {
        let gate = Arc::new(Gate {
            state: Mutex::new((false, false)),
            reached: Condvar::new(),
            open: Condvar::new(),
        });
        started()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .gates
            .insert(path.to_path_buf(), Arc::clone(&gate));
        Parked(gate)
    }

    pub struct Parked(Arc<Gate>);

    impl Parked {
        /// Waits until a write of the file has reached the park.
        pub fn reached(&self) {
            let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
            while !state.0 {
                state = self
                    .0
                    .reached
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }

        /// Lets the parked write go on.
        pub fn release(&self) {
            let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.1 = true;
            self.0.open.notify_all();
        }
    }

    impl Drop for Parked {
        // A test that ends early must not leave a write parked forever.
        fn drop(&mut self) {
            self.release();
        }
    }

    pub(super) fn before_write(path: &Path) -> Result<(), CoreError> {
        let (gate, fails) = {
            let mut started = started().lock().unwrap_or_else(PoisonError::into_inner);
            started.writes.push(path.to_path_buf());
            let gate = started.gates.remove(path);
            let fails = started
                .failures
                .get_mut(path)
                .filter(|left| **left > 0)
                .map(|left| {
                    *left -= 1;
                    true
                });
            (gate, fails.unwrap_or(false))
        };
        if let Some(gate) = gate {
            let mut state = gate.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.0 = true;
            gate.reached.notify_all();
            while !state.1 {
                state = gate
                    .open
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
        if fails {
            return Err(CoreError::Other("simulated write failure".to_owned()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use ms_core::models::{CloseAction, GroupMode, PlayableNode, SoundData};
    use serde_json::json;

    use super::*;

    fn sound(uuid: &str) -> PlayableNode {
        PlayableNode::Sound(SoundData {
            base: BaseData {
                uuid: uuid.to_owned(),
                name: uuid.to_owned(),
                volume: 1.0,
                keys: Vec::new(),
            },
            path: PathBuf::from(format!("C:/audio/{uuid}.mp3")),
        })
    }

    fn group(uuid: &str, mode: GroupMode, children: Vec<PlayableNode>) -> PlayableNode {
        PlayableNode::Group(ms_core::models::GroupData {
            base: BaseData {
                uuid: uuid.to_owned(),
                name: uuid.to_owned(),
                volume: 1.0,
                keys: Vec::new(),
            },
            children,
            mode,
            busy_policy: Default::default(),
            progress: None,
        })
    }

    fn board(uuid: &str, children: Vec<PlayableNode>) -> SoundboardData {
        SoundboardData {
            base: BaseData {
                uuid: uuid.to_owned(),
                name: uuid.to_owned(),
                volume: 1.0,
                keys: Vec::new(),
            },
            linked_folder: None,
            children,
        }
    }

    /// The playable bound to a combination, the way a profile of the fork holds one.
    fn with_keys(node: PlayableNode, keys: &[u32]) -> PlayableNode {
        match node {
            PlayableNode::Sound(mut data) => {
                data.base.keys = keys.to_vec();
                PlayableNode::Sound(data)
            }
            PlayableNode::Group(mut data) => {
                data.base.keys = keys.to_vec();
                PlayableNode::Group(data)
            }
        }
    }

    fn group_of(board: &SoundboardData) -> &PlayableNode {
        &board.children[0]
    }

    /// Uuids of the soundboards and of every playable inside them, depth first.
    fn uuids_of(soundboards: &[SoundboardData]) -> Vec<String> {
        fn walk(node: &PlayableNode, out: &mut Vec<String>) {
            out.push(node.uuid().to_owned());
            if let PlayableNode::Group(group) = node {
                for child in &group.children {
                    walk(child, out);
                }
            }
        }
        let mut out = Vec::new();
        for board in soundboards {
            out.push(board.base.uuid.clone());
            for child in &board.children {
                walk(child, &mut out);
            }
        }
        out
    }

    /// Walks the stored JSON next to the loaded playables: every node on disk must carry the
    /// uuid of its model.
    fn assert_stored_uuids(stored: &Value, playable: &PlayableNode) {
        assert_eq!(stored["uuid"], playable.uuid(), "the uuid on disk");
        if let PlayableNode::Group(group) = playable {
            let stored_children = stored["playables"]
                .as_array()
                .expect("the children of the group on disk");
            assert_eq!(stored_children.len(), group.children.len());
            for (child, stored) in group.children.iter().zip(stored_children) {
                assert_stored_uuids(stored, child);
            }
        }
    }

    fn assert_stored_board_uuids(stored: &Value, board: &SoundboardData) {
        assert_eq!(stored["uuid"], board.base.uuid);
        let stored_children = stored["sounds"].as_array().expect("children on disk");
        assert_eq!(stored_children.len(), board.children.len());
        for (child, stored) in board.children.iter().zip(stored_children) {
            assert_stored_uuids(stored, child);
        }
    }

    fn read_json(path: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    // The save format of versions without uuids.
    fn legacy_sound(name: &str) -> Value {
        json!({ "name": name, "volume": 1, "keys": [], "path": format!("C:/audio/{name}.mp3") })
    }
    fn legacy_group(name: &str, mode: &str, playables: impl IntoIterator<Item = Value>) -> Value {
        json!({ "name": name, "volume": 1, "keys": [], "playables": playables.into_iter().collect::<Vec<_>>(), "mode": mode, "busyPolicy": "app" })
    }
    fn legacy_board(name: &str, sounds: impl IntoIterator<Item = Value>) -> Value {
        json!({ "name": name, "volume": 1, "keys": [], "linkedFolder": null, "sounds": sounds.into_iter().collect::<Vec<_>>() })
    }

    /// The node with its uuid replaced, as `{ ...node, "uuid": … }` gives in JavaScript.
    fn with_uuid(mut node: Value, uuid: &str) -> Value {
        node["uuid"] = json!(uuid);
        node
    }

    fn write_soundboards_file(storage: &Storage, soundboards: Value) {
        fs::create_dir_all(storage.dir()).unwrap();
        fs::write(
            storage.soundboards_path(),
            serde_json::to_string_pretty(&json!({ "soundboards": soundboards })).unwrap(),
        )
        .unwrap();
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn leftovers(storage: &Storage) -> Vec<String> {
        fs::read_dir(storage.dir())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.ends_with(".tmp"))
            })
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn children_uuids(node: &PlayableNode) -> Vec<String> {
        match node {
            PlayableNode::Group(group) => {
                group.children.iter().map(|c| c.uuid().to_owned()).collect()
            }
            PlayableNode::Sound(_) => Vec::new(),
        }
    }

    fn progress_for(node: &PlayableNode, last_choice: &str) -> ms_core::models::GroupProgress {
        ms_core::models::GroupProgress {
            mode: GroupMode::Sequence,
            child_uuids: children_uuids(node),
            sequence_index: 0,
            shuffle_order: Vec::new(),
            shuffle_index: 0,
            last_choice_uuid: Some(last_choice.to_owned()),
        }
    }

    fn sequence_progress(sequence_index: isize, last_choice: &str) -> PlaybackStateData {
        PlaybackStateData {
            groups: [(
                "G1".to_owned(),
                ms_core::models::GroupProgress {
                    mode: GroupMode::Sequence,
                    child_uuids: vec!["A".to_owned(), "B".to_owned()],
                    sequence_index,
                    shuffle_order: Vec::new(),
                    shuffle_index: 0,
                    last_choice_uuid: Some(last_choice.to_owned()),
                },
            )]
            .into_iter()
            .collect(),
        }
    }

    // --- Settings ---

    /// `Settings.json` as the fork writes it: it has no `locale` yet.
    const LEGACY_SETTINGS: &str = r#"{
    "minToTray": false,
    "mainDevice": "default",
    "mainDeviceVolume": 80,
    "enableKeybinds": false,
    "enableKeybindsKeys": [42, 75],
    "overlapSounds": false,
    "soundsLocation": "D:\\Sounds",
    "selectedSoundboard": 2
}"#;

    #[test]
    fn without_a_settings_file_a_new_profile_starts_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());

        assert_eq!(storage.load_settings().unwrap(), SettingsData::default());
        // Reading does not create the profile folder.
        assert!(!storage.dir().exists());
    }

    #[test]
    fn legacy_shortcuts_survive_a_profile_restart_without_normalization() {
        use ms_core::models::ActionName;
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![63]);
        settings
            .quick_action_states
            .insert(ActionName::ToggleKeybinds, false);
        let boards: Vec<_> = [79, 61007, 207, 123456]
            .into_iter()
            .map(|code| {
                let mut board = new_soundboard(code.to_string());
                board.base.keys = vec![code];
                board
            })
            .collect();
        storage.save_settings(&settings).unwrap();
        storage.save_soundboards(&boards).unwrap();

        let reopened = Storage::new(dir.path());
        assert_eq!(reopened.load_settings().unwrap(), settings);
        assert_eq!(reopened.load_soundboards().unwrap().soundboards, boards);
    }

    #[test]
    fn settings_survive_a_restart_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let settings = SettingsData {
            close_action: CloseAction::Exit,
            minimize_to_taskbar: true,
            main_device_volume: 0.5,
            selected_soundboard: 2,
            ptt_keys: vec![29, 57],
            ..SettingsData::default()
        };

        // The first save creates the folder.
        storage.save_settings(&settings).unwrap();

        // Every field, indented by four, the two settings of the close first.
        let text = read(&storage.settings_path());
        assert!(
            text.starts_with("{\n    \"closeAction\": \"exit\",\n    \"minimizeToTaskbar\": true,\n    \"mainDevice\": \"default\","),
            "{text}"
        );
        assert!(text.contains("\"mainDeviceVolume\": 0.5,"), "{text}");
        assert!(
            text.ends_with(
                "    \"locale\": \"en\",\n    \"theme\": \"dark\",\n    \"updates\": {\n        \"startupCheckEnabled\": true,\n        \"periodicCheckEnabled\": false,\n        \"checkIntervalDays\": 1\n    }\n}"
            ),
            "{text}"
        );
        assert_eq!(storage.load_settings().unwrap(), settings);
    }

    #[test]
    fn a_settings_file_of_an_older_version_loads() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        fs::create_dir_all(storage.dir()).unwrap();
        fs::write(storage.settings_path(), LEGACY_SETTINGS).unwrap();

        let settings = storage.load_settings().unwrap();
        assert_eq!(settings.close_action, CloseAction::Exit);
        assert!(settings.minimize_to_taskbar);
        assert_eq!(settings.main_device_volume, 0.8);
        assert_eq!(settings.selected_soundboard, 2);
        assert_eq!(settings.sounds_location, PathBuf::from("D:\\Sounds"));
        assert_eq!(
            settings.quick_action_keys[&ms_core::models::ActionName::ToggleKeybinds],
            [42, 75]
        );
        // Saving adds what the old version did not have; nothing is lost on the way.
        storage.save_settings(&settings).unwrap();
        assert_eq!(storage.load_settings().unwrap(), settings);
    }

    #[test]
    fn a_damaged_settings_file_is_an_error_and_stays_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        fs::create_dir_all(storage.dir()).unwrap();
        fs::write(storage.settings_path(), "{{{broken!!!").unwrap();

        // The caller decides what to do: the defaults are what the fork starts with.
        assert!(storage.load_settings().is_err());
        assert_eq!(
            storage.load_settings().unwrap_or_default(),
            SettingsData::default()
        );
        assert_eq!(read(&storage.settings_path()), "{{{broken!!!");
    }

    #[test]
    fn sounds_go_to_the_folder_of_the_settings_or_to_the_default_one() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let default = storage.sounds_location(&SettingsData::default());
        assert_eq!(default, dir.path().join("SoundHotkeys").join("sounds"));
        assert_eq!(default, storage.default_sounds_dir());

        let settings = SettingsData {
            sounds_location: PathBuf::from("D:\\My Sounds"),
            ..SettingsData::default()
        };
        assert_eq!(
            storage.sounds_location(&settings),
            PathBuf::from("D:\\My Sounds")
        );
    }

    // --- Playback state ---

    /// `playbackState.json` as the fork writes it.
    const PLAYBACK_STATE: &str = r#"{
    "groups": {
        "G1": {
            "mode": "shuffle",
            "childUuids": [
                "a",
                "b"
            ],
            "sequenceIndex": -1,
            "shuffleOrder": [
                "b",
                "a"
            ],
            "shuffleIndex": 1,
            "lastChoiceUuid": "b"
        }
    }
}"#;

    #[test]
    fn without_a_playback_state_file_the_state_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());

        assert_eq!(
            storage.load_playback_state().unwrap(),
            PlaybackStateData::default()
        );
        // A file without the object gives an empty state too.
        fs::create_dir_all(storage.dir()).unwrap();
        for text in ["{}", r#"{"groups": null}"#, "[]", r#""none""#] {
            fs::write(storage.playback_state_path(), text).unwrap();
            assert_eq!(
                storage.load_playback_state().unwrap(),
                PlaybackStateData::default(),
                "{text}"
            );
        }
    }

    #[test]
    fn playback_state_round_trips_through_the_file_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        fs::create_dir_all(storage.dir()).unwrap();
        fs::write(storage.playback_state_path(), PLAYBACK_STATE).unwrap();

        let state = storage.load_playback_state().unwrap();
        assert_eq!(state.groups.len(), 1);
        assert_eq!(state.groups["G1"].shuffle_index, 1);

        storage.save_playback_state(&state).unwrap();
        assert_eq!(read(&storage.playback_state_path()), PLAYBACK_STATE);
    }

    #[test]
    fn a_damaged_playback_state_file_is_an_error_and_stays_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        fs::create_dir_all(storage.dir()).unwrap();
        fs::write(storage.playback_state_path(), "garbage").unwrap();

        assert!(storage.load_playback_state().is_err());
        assert_eq!(
            storage.load_playback_state().unwrap_or_default(),
            PlaybackStateData::default()
        );
        assert_eq!(read(&storage.playback_state_path()), "garbage");
    }

    // --- 3. Soundboard uuids ---

    #[test]
    fn a_saved_soundboard_keeps_the_uuid_of_the_soundboard_and_of_every_playable_inside() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let saved = board(
            "BOARD-SAVE",
            vec![
                sound("S-INSIDE"),
                group("G-INSIDE", GroupMode::Shuffle, vec![sound("S-NESTED")]),
            ],
        );

        storage
            .save_soundboards(std::slice::from_ref(&saved))
            .unwrap();

        let file = read_json(&storage.soundboards_path());
        assert_stored_board_uuids(&file["soundboards"][0], &saved);
    }

    /// A profile can hold one combination on several bindings, whatever the window does about
    /// new ones: an older version or a hand edit wrote it, and it must come back as it is.
    #[test]
    fn duplicate_hotkeys_survive_a_restart_without_being_stripped() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let saved = board(
            "BOARD-DUAL",
            vec![
                with_keys(sound("S-FIRST"), &[42, 38]),
                group(
                    "G-DUAL",
                    GroupMode::Sequence,
                    vec![with_keys(sound("S-SECOND"), &[42, 38])],
                ),
            ],
        );

        storage
            .save_soundboards(std::slice::from_ref(&saved))
            .unwrap();

        // Restart: new models, read from disk, duplicates and all. A second restart changes
        // nothing either: nothing is stripped on the way in or out.
        assert_eq!(
            storage.load_soundboards().unwrap().soundboards,
            vec![saved.clone()]
        );
        assert_eq!(storage.load_soundboards().unwrap().soundboards, vec![saved]);

        // The duplicates sit side by side in the file itself.
        let file = read_json(&storage.soundboards_path());
        let stored = &file["soundboards"][0];
        assert_eq!(stored["sounds"][0]["keys"], json!([42, 38]));
        assert_eq!(stored["sounds"][1]["playables"][0]["keys"], json!([42, 38]));
    }

    #[test]
    fn the_uuid_of_a_soundboard_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let saved = board(
            "BOARD-PREFS",
            vec![
                sound("S-PREFS"),
                group(
                    "G-PREFS",
                    GroupMode::Sequence,
                    vec![sound("S-P-1"), sound("S-P-2")],
                ),
            ],
        );
        storage
            .save_soundboards(std::slice::from_ref(&saved))
            .unwrap();

        // Restart: new models, read from disk.
        let restarted = storage.load_soundboards().unwrap().soundboards;
        assert_eq!(restarted, vec![saved.clone()]);
        // A second restart changes nothing either.
        assert_eq!(storage.load_soundboards().unwrap().soundboards, vec![saved]);
    }

    #[test]
    fn new_soundboards_own_their_uuid_right_away() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let first = new_soundboard("First");
        let second = new_soundboard("Second");

        assert!(!first.base.uuid.is_empty() && !second.base.uuid.is_empty());
        assert_ne!(first.base.uuid, second.base.uuid);

        // The uuid is written with the soundboard and found again after a restart.
        storage
            .save_soundboards(&[first.clone(), second.clone()])
            .unwrap();
        let restarted = storage.load_soundboards().unwrap().soundboards;
        assert_eq!(restarted, vec![first, second]);
    }

    #[test]
    fn without_a_soundboards_file_a_default_soundboard_starts() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());

        let loaded = storage.load_soundboards().unwrap();
        assert_eq!(loaded.soundboards.len(), 1);
        assert_eq!(loaded.soundboards[0].base.name, "Default");
        assert!(Uuid::parse_str(&loaded.soundboards[0].base.uuid).is_ok());
        assert!(loaded.migration.is_none(), "nothing to migrate");
        // Reading does not create the profile folder.
        assert!(!storage.dir().exists());

        // A file without the list is as good as none.
        fs::create_dir_all(storage.dir()).unwrap();
        fs::write(storage.soundboards_path(), r#"{"soundboards": "none"}"#).unwrap();
        let loaded = storage.load_soundboards().unwrap();
        assert_eq!(loaded.soundboards.len(), 1);
        assert!(loaded.migration.is_none());
    }

    // --- 4. Uuids assigned during a migration ---

    #[test]
    fn an_old_file_without_uuids_is_migrated_and_written_to_disk_once() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        write_soundboards_file(
            &storage,
            json!([legacy_board(
                "Legacy",
                [
                    legacy_sound("One"),
                    legacy_group(
                        "Cycle",
                        "sequence",
                        [legacy_sound("A"), legacy_sound("B"), legacy_sound("C")]
                    ),
                ]
            )]),
        );
        assert!(
            !read(&storage.soundboards_path()).contains("\"uuid\""),
            "precondition: no uuids at all"
        );
        let writes_before = test_hooks::writes(&storage.soundboards_path());

        let loaded = storage.load_soundboards().unwrap();

        let uuids = uuids_of(&loaded.soundboards);
        assert_eq!(
            uuids.len(),
            6,
            "soundboard, sound, group and its three sounds"
        );
        assert!(
            uuids
                .iter()
                .all(|uuid| Uuid::parse_str(uuid).is_ok_and(|uuid| uuid.get_version_num() == 4)),
            "a node was left without a uuid"
        );
        let unique: HashSet<&String> = uuids.iter().collect();
        assert_eq!(unique.len(), uuids.len(), "a uuid is not unique");
        // The migration is written right away, once.
        assert!(matches!(&loaded.migration, Some(Ok(()))));
        assert_eq!(
            test_hooks::writes(&storage.soundboards_path()),
            writes_before + 1
        );
        assert_stored_board_uuids(
            &read_json(&storage.soundboards_path())["soundboards"][0],
            &loaded.soundboards[0],
        );
        let written_once = read(&storage.soundboards_path());

        // The next start finds the uuids and leaves the file alone.
        let second = storage.load_soundboards().unwrap();
        assert_eq!(
            uuids_of(&second.soundboards),
            uuids,
            "the uuids changed between two starts"
        );
        assert!(second.migration.is_none());
        assert_eq!(
            test_hooks::writes(&storage.soundboards_path()),
            writes_before + 1,
            "the file was written a second time"
        );
        assert_eq!(read(&storage.soundboards_path()), written_once);
    }

    #[test]
    fn duplicated_uuids_are_replaced_and_the_first_occurrence_keeps_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        write_soundboards_file(
            &storage,
            json!([{
                "uuid": "BOARD", "name": "Board", "volume": 1, "keys": [], "linkedFolder": null,
                "sounds": [
                    with_uuid(legacy_sound("first"), "DUP"),
                    with_uuid(legacy_sound("second"), "DUP"),
                    with_uuid(legacy_sound("third"), "BOARD"), // Clashes with its own soundboard.
                    legacy_group("Group", "shuffle", [with_uuid(legacy_sound("nested"), "DUP")]),
                ],
            }]),
        );

        let loaded = storage.load_soundboards().unwrap();
        let loaded_board = &loaded.soundboards[0];
        let [first, second, third, group] = loaded_board.children.as_slice() else {
            unreachable!("the fixture has four children");
        };
        let PlayableNode::Group(group) = group else {
            panic!("a group");
        };
        let nested = &group.children[0];

        assert_eq!(loaded_board.base.uuid, "BOARD");
        assert_eq!(first.uuid(), "DUP", "the first occurrence keeps the uuid");
        for node in [second, third, nested] {
            assert!(
                !["BOARD", "DUP"].contains(&node.uuid()),
                "\"{}\" kept a duplicated uuid",
                node.base().name
            );
        }
        let uuids = uuids_of(&loaded.soundboards);
        let unique: HashSet<&String> = uuids.iter().collect();
        assert_eq!(unique.len(), 6, "every uuid is unique now");
        assert_stored_board_uuids(
            &read_json(&storage.soundboards_path())["soundboards"][0],
            loaded_board,
        );
    }

    #[test]
    fn a_file_with_uuids_that_are_all_unique_is_not_written_at_load() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let saved = board(
            "BOARD",
            vec![group("G", GroupMode::First, vec![sound("S")])],
        );
        write_soundboards_file(&storage, json!([saved]));
        let before = read(&storage.soundboards_path());
        let writes_before = test_hooks::writes(&storage.soundboards_path());

        let loaded = storage.load_soundboards().unwrap();

        assert_eq!(loaded.soundboards, vec![saved]);
        assert!(loaded.migration.is_none());
        // Not even to normalize the shape: the file is left exactly as it was.
        assert_eq!(
            test_hooks::writes(&storage.soundboards_path()),
            writes_before
        );
        assert_eq!(read(&storage.soundboards_path()), before);
    }

    #[test]
    fn a_duplicated_uuid_across_soundboards_is_replaced_too() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        write_soundboards_file(
            &storage,
            json!([
                { "uuid": "BOARD", "name": "a", "volume": 1, "keys": [], "linkedFolder": null, "sounds": [] },
                { "uuid": "BOARD", "name": "b", "volume": 1, "keys": [], "linkedFolder": null, "sounds": [] },
                { "uuid": "", "name": "c", "volume": 1, "keys": [], "linkedFolder": null, "sounds": [] },
            ]),
        );

        let loaded = storage.load_soundboards().unwrap();
        let uuids: Vec<&str> = loaded
            .soundboards
            .iter()
            .map(|soundboard| soundboard.base.uuid.as_str())
            .collect();
        assert_eq!(uuids[0], "BOARD", "the first occurrence keeps the uuid");
        let unique: HashSet<&str> = uuids.iter().copied().collect();
        assert_eq!(unique.len(), 3, "every uuid is unique now");
        assert!(uuids.iter().all(|uuid| !uuid.is_empty()));
        assert!(matches!(&loaded.migration, Some(Ok(()))));
    }

    /// The storage half of the two fork checks about an old file whose Sequence or Shuffle
    /// cycle continues after a quit: the uuids the first start assigned are the ones the
    /// progress was saved under, and the second start finds the group under the same one.
    #[test]
    fn the_progress_saved_for_a_group_of_a_migrated_file_is_found_again_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        write_soundboards_file(
            &storage,
            json!([legacy_board(
                "Legacy",
                [legacy_group(
                    "Cycle",
                    "sequence",
                    [legacy_sound("A"), legacy_sound("B"), legacy_sound("C")]
                ),]
            )]),
        );

        // Start 1: loading assigns the uuids and stores them.
        let first = storage.load_soundboards().unwrap();
        let cycle = group_of(&first.soundboards[0]);
        let cycle_uuid = cycle.uuid().to_owned();
        let played = children_uuids(cycle)[0].clone();
        assert!(
            matches!(&first.migration, Some(Ok(()))),
            "precondition: the migration was written"
        );
        let stored_after_start = read(&storage.soundboards_path());
        let writes_after_start = test_hooks::writes(&storage.soundboards_path());

        // A variant is played; the progress is captured for the group and saved on quit.
        storage
            .save_playback_state(&PlaybackStateData {
                groups: [(cycle_uuid.clone(), progress_for(cycle, &played))]
                    .into_iter()
                    .collect(),
            })
            .unwrap();

        // The user edited nothing: the soundboards file is as the migration left it.
        assert_eq!(
            test_hooks::writes(&storage.soundboards_path()),
            writes_after_start
        );
        assert_eq!(read(&storage.soundboards_path()), stored_after_start);

        // Start 2: the group has the same uuid, so the saved progress is the one for it.
        let second = storage.load_soundboards().unwrap();
        let restored = group_of(&second.soundboards[0]);
        assert_eq!(
            restored.uuid(),
            cycle_uuid,
            "the group uuid changed between the starts"
        );
        let state = storage.load_playback_state().unwrap();
        let progress = &state.groups[restored.uuid()];
        assert_eq!(progress.sequence_index, 0);
        assert_eq!(progress.last_choice_uuid.as_deref(), Some(played.as_str()));
        assert_eq!(progress.child_uuids, children_uuids(restored));
    }

    #[test]
    fn a_migration_that_cannot_be_written_does_not_keep_the_app_from_starting() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        write_soundboards_file(
            &storage,
            json!([legacy_board("Legacy", [legacy_sound("One")])]),
        );
        let original = read(&storage.soundboards_path());
        test_hooks::fail_next_writes_of(&storage.soundboards_path(), 1);

        let loaded = storage.load_soundboards().unwrap();

        assert_eq!(loaded.soundboards.len(), 1);
        let uuids = uuids_of(&loaded.soundboards);
        assert_eq!(uuids.len(), 2);
        assert!(
            !loaded.soundboards[0].base.uuid.is_empty(),
            "the soundboards are usable all the same"
        );
        assert!(
            matches!(&loaded.migration, Some(Err(_))),
            "the failed write is reported"
        );
        assert_eq!(read(&storage.soundboards_path()), original);

        // On the next start the migration is simply done again, and written this time.
        let second = storage.load_soundboards().unwrap();
        let uuids = uuids_of(&second.soundboards);
        assert_eq!(uuids.len(), 2);
        assert!(matches!(&second.migration, Some(Ok(()))));
        assert_eq!(
            read_json(&storage.soundboards_path())["soundboards"][0]["uuid"],
            uuids[0]
        );
    }

    #[test]
    fn a_damaged_soundboards_file_is_an_error_and_stays_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        fs::create_dir_all(storage.dir()).unwrap();

        // Not JSON at all: the caller is told, and nothing is written over it.
        let truncated = "{\"soundboards\":[";
        fs::write(storage.soundboards_path(), truncated).unwrap();
        let error = storage.load_soundboards().unwrap_err();
        assert!(matches!(error, CoreError::Json(_)), "{error}");
        assert_eq!(read(&storage.soundboards_path()), truncated);

        // A playable that is not an object.
        let malformed = r#"{"soundboards":[{"name":"Legacy","sounds":[3]}]}"#;
        fs::write(storage.soundboards_path(), malformed).unwrap();
        assert!(storage.load_soundboards().is_err());
        assert_eq!(read(&storage.soundboards_path()), malformed);
    }

    /// The write gets as far as a complete temporary file and then cannot replace the target,
    /// as when the disk is full: the original stays byte for byte, and no temporary file is
    /// left behind.
    #[cfg(windows)]
    #[test]
    fn an_interrupted_migration_write_leaves_the_original_intact_and_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        write_soundboards_file(
            &storage,
            json!([legacy_board(
                "Legacy",
                [
                    legacy_sound("One"),
                    legacy_group("Cycle", "sequence", [legacy_sound("A"), legacy_sound("B")]),
                ]
            )]),
        );
        let original_bytes = fs::read(storage.soundboards_path()).unwrap();

        let lock = crate::test_support::hold_without_delete(&storage.soundboards_path());
        let loaded = storage.load_soundboards().unwrap();
        assert!(matches!(&loaded.migration, Some(Err(_))));
        assert_eq!(uuids_of(&loaded.soundboards).len(), 5);

        assert_eq!(
            fs::read(storage.soundboards_path()).unwrap(),
            original_bytes,
            "original Soundboards.json must stay byte-identical"
        );
        assert!(
            leftovers(&storage).is_empty(),
            "failed temp file must be removed, found {:?}",
            leftovers(&storage)
        );
        drop(lock);

        // Next start migrates cleanly.
        let migrated = storage.load_soundboards().unwrap();
        let uuids = uuids_of(&migrated.soundboards);
        assert_eq!(uuids.len(), 5);
        assert_stored_board_uuids(
            &read_json(&storage.soundboards_path())["soundboards"][0],
            &migrated.soundboards[0],
        );
        assert!(leftovers(&storage).is_empty());
    }

    // --- Saves in call order ---

    use std::time::{Duration, Instant};

    /// Waits until `condition` holds; `false` when it does not within a few seconds.
    fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !condition() {
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// Whether `condition` stays false for a short while.
    fn stays_false_for(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_millis(200);
        while Instant::now() < deadline {
            if condition() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        !condition()
    }

    #[test]
    fn a_slow_first_save_never_overwrites_a_newer_second_save() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let old_board = board("OLD-BOARD", vec![]);
        let new_board = board("NEW-BOARD", vec![]);
        let path = storage.soundboards_path();

        // The first save is under way when the second one is called.
        let parked = test_hooks::park_next_write_of(&path);
        let first = {
            let storage = storage.clone();
            std::thread::spawn(move || storage.save_soundboards(&[old_board]))
        };
        parked.reached();
        let calls_before = test_hooks::writes(&path);
        let second = {
            let storage = storage.clone();
            std::thread::spawn(move || storage.save_soundboards(&[new_board]))
        };
        assert!(
            wait_until(|| test_hooks::writes(&path) == calls_before + 1),
            "the second save was called"
        );
        // The second save waits for the first: nothing reaches the disk while the first is held.
        assert!(
            stays_false_for(|| path.exists()),
            "the newer save overtook the older one"
        );

        parked.release();
        first.join().unwrap().unwrap();
        second.join().unwrap().unwrap();

        let loaded = storage.load_soundboards().unwrap().soundboards;
        assert_eq!(loaded.len(), 1);
        assert_eq!(
            loaded[0].base.uuid, "NEW-BOARD",
            "newer save must win over delayed older save"
        );
    }

    #[test]
    fn a_failed_first_save_does_not_block_the_second_one_queued_behind_it() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let failed_board = board("FAIL-BOARD", vec![]);
        let ok_board = board("OK-BOARD", vec![]);
        let path = storage.soundboards_path();

        let parked = test_hooks::park_next_write_of(&path);
        test_hooks::fail_next_writes_of(&path, 1);
        let first = {
            let storage = storage.clone();
            std::thread::spawn(move || storage.save_soundboards(&[failed_board]))
        };
        parked.reached();
        let calls_before = test_hooks::writes(&path);
        let second = {
            let storage = storage.clone();
            std::thread::spawn(move || storage.save_soundboards(&[ok_board]))
        };
        assert!(
            wait_until(|| test_hooks::writes(&path) == calls_before + 1),
            "the second save was called"
        );
        assert!(
            stays_false_for(|| path.exists()),
            "the newer save overtook the older one"
        );

        parked.release();
        assert!(first.join().unwrap().is_err());
        second.join().unwrap().unwrap();

        let loaded = storage.load_soundboards().unwrap().soundboards;
        assert_eq!(loaded[0].base.uuid, "OK-BOARD");
    }

    #[test]
    fn a_save_called_at_quit_wins_over_an_older_one_still_in_flight() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let old_state = sequence_progress(0, "A");
        let new_state = sequence_progress(1, "B");
        let path = storage.playback_state_path();

        // The older save is in flight when the one at quit is called.
        let parked = test_hooks::park_next_write_of(&path);
        let older = {
            let storage = storage.clone();
            std::thread::spawn(move || storage.save_playback_state(&old_state))
        };
        parked.reached();
        let calls_before = test_hooks::writes(&path);
        let at_quit = {
            let storage = storage.clone();
            std::thread::spawn(move || storage.save_playback_state(&new_state))
        };
        assert!(
            wait_until(|| test_hooks::writes(&path) == calls_before + 1),
            "the save at quit was called"
        );
        assert!(
            stays_false_for(|| path.exists()),
            "the save at quit overtook the older one"
        );

        parked.release();
        older.join().unwrap().unwrap();
        at_quit.join().unwrap().unwrap();

        let restored = storage.load_playback_state().unwrap();
        assert_eq!(
            restored.groups["G1"].last_choice_uuid.as_deref(),
            Some("B"),
            "the write at quit must not be overwritten by the stale older write"
        );
        assert_eq!(restored.groups["G1"].sequence_index, 1);
    }

    /// What the turns guarantee on their own: a turn is served only once the ones called
    /// before it are over, whatever the threads do.
    #[test]
    fn turns_are_served_in_call_order() {
        let path = PathBuf::from("turns-are-served-in-call-order.json");
        let turns: Vec<Turn> = (0..5).map(|_| Writes::turn(&path)).collect();
        let served = Arc::new(Mutex::new(Vec::new()));

        // The threads race for their turn; whichever runs first cannot overtake the ones before it.
        std::thread::scope(|scope| {
            for (called, turn) in turns.into_iter().enumerate() {
                let served = Arc::clone(&served);
                scope.spawn(move || {
                    turn.wait();
                    served.lock().unwrap().push(called);
                });
            }
        });

        assert_eq!(*served.lock().unwrap(), (0..5).collect::<Vec<_>>());
    }
}
