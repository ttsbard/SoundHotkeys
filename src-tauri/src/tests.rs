//! The tests of the application around the engines, with engines that write down what is asked
//! of them and play nothing: what the core thread does with the soundboards, what the window
//! hears of it, and in which order everything is stopped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ms_core::models::{
    ActionName, BaseData, CloseAction, GroupBusyPolicy, GroupData, GroupMode, KeyRecordingSession,
    Locale, PlayableNode, PlaybackStateData, SettingsData, SoundData, SoundboardData, Theme,
    UpdateSettings,
};
use ms_core::playback::{
    AudioDeviceInfo, AudioLaunchItem, DeviceSlot, InstanceId, OutputTargets, PlaybackEvent,
};
use ms_core::ports::{AppEvent, AudioBackend, CoreError, EventSink, InputBackend};
use ms_library::package;
use ms_library::storage::{new_soundboard, Storage};
use serde_json::{json, Map, Value};
use tempfile::TempDir;

use crate::commands::library::AddSoundsResult;
use crate::event_loop::{handle_message, Ui};
use crate::events::{ChannelSink, Message};
use crate::ipc::{error_code, CommandError};
use crate::shutdown::{exit_requested, window_gone, AfterWindowGone, ExitVerdict};
use crate::state::{
    check_audio_devices, load_profile, toggle_event, undo_change, App, Core, DeadInput,
    HotkeyControl, InputControl, InputEngine, Problem, ProblemKind,
};
use crate::tree;
use crate::window::{on_close, on_minimize, OnClose, OnMinimize};

// =====================================================================================
// What stands in for the engines
// =====================================================================================

/// What was asked of the engines, in the order it was asked.
#[derive(Default)]
struct Log {
    lines: Mutex<Vec<String>>,
}

impl Log {
    fn push(&self, line: impl Into<String>) {
        self.lines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line.into());
    }

    fn lines(&self) -> Vec<String> {
        self.lines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn clear(&self) {
        self.lines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

/// An audio engine that plays nothing, reports every copy as started, and writes down what it
/// was asked with what the playback state holds on disk at that moment.
struct FakeAudio {
    log: Arc<Log>,
    /// Where the reports of the copies go: the channel of the core, as in the application.
    sink: Arc<dyn EventSink>,
    storage: Storage,
}

impl FakeAudio {
    /// The line, with what is on disk when it is written.
    fn note(&self, what: &str) {
        let groups: Vec<String> = self
            .storage
            .load_playback_state()
            .map(|state| {
                state
                    .groups
                    .iter()
                    .map(|(uuid, progress)| format!("{uuid}@{}", progress.shuffle_index))
                    .collect()
            })
            .unwrap_or_default();
        self.log
            .push(format!("{what}; the state on disk: {groups:?}"));
    }
}

impl AudioBackend for FakeAudio {
    fn play_batch(
        &self,
        items: Vec<AudioLaunchItem>,
        devices: OutputTargets,
        looped: bool,
    ) -> Result<(), CoreError> {
        let slots = 1 + usize::from(devices.secondary.is_some());
        self.log.push(format!(
            "audio.play_batch {} copy(ies) on {slots} device(s), looped={looped}",
            items.len()
        ));
        // What the real engine reports once a copy is under way.
        for item in &items {
            self.sink.emit(AppEvent::Playback(PlaybackEvent::Started {
                instance_id: item.instance_id.clone(),
            }));
        }
        Ok(())
    }

    fn stop_instance(&self, _instance_id: &str) {
        self.note("audio.stop_instance");
    }

    fn stop_all(&self) {
        self.note("audio.stop_all");
    }

    fn set_loop(&self, looped: bool) {
        self.log.push(format!("audio.set_loop {looped}"));
    }

    fn update_device_volume(&self, _target: DeviceSlot, _volume: f32) {}

    fn seek(&self, _instance_id: &str, _position_ms: u64) {}

    fn list_output_devices(&self) -> Result<Vec<AudioDeviceInfo>, CoreError> {
        Ok(Vec::new())
    }
}

/// An input engine without a hook, which writes down what it was asked.
struct FakeInput {
    log: Arc<Log>,
}

impl InputBackend for FakeInput {
    fn hold_ptt(&self, keys: &[u32]) -> Result<String, CoreError> {
        self.log.push(format!("input.hold_ptt {keys:?}"));
        Ok("ptt-handle".to_owned())
    }

    fn release_ptt(&self, handle: &str) {
        self.log.push(format!("input.release_ptt {handle}"));
    }

    fn start_recording(&self) -> Result<KeyRecordingSession, CoreError> {
        self.log.push("input.start_recording");
        Ok(KeyRecordingSession {
            session_id: "session".into(),
        })
    }

    fn stop_recording(&self, _session_id: &str) {
        self.log.push("input.stop_recording");
    }

    fn stop_all_recording(&self) {
        self.log.push("input.stop_all_recording");
    }

    fn set_text_input_active(&self, _active: bool) {}
}

/// The hotkeys of the application, which write down what they were given, and report as
/// refused what a test set as the unavailable ones.
struct FakeControl {
    log: Arc<Log>,
    /// What `update` answers with: the keycodes of the assignments Windows refuses, as a
    /// test set them.
    unavailable: Mutex<Vec<Vec<u32>>>,
}

impl FakeControl {
    /// Says the registrations to refuse, until said otherwise.
    fn refuse(&self, keys: &[Vec<u32>]) {
        *self
            .unavailable
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = keys.to_vec();
    }

    /// What it refuses.
    fn refused(&self) -> Vec<Vec<u32>> {
        self.unavailable
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl InputControl for FakeControl {
    fn update(&self, settings: &SettingsData, soundboards: &[SoundboardData]) -> Vec<Vec<u32>> {
        self.log.push(format!(
            "control.update {} soundboard(s), keybinds={}",
            soundboards.len(),
            settings.action_is_on(ActionName::ToggleKeybinds)
        ));
        self.refused()
    }

    fn stop(&self) {
        self.log.push("control.stop");
    }
}

/// The window and the tray, which write down what reaches them.
#[derive(Default)]
struct RecordingUi {
    events: Mutex<Vec<(String, Value)>>,
    /// Whether the hotkeys were on, at every refresh of the tray.
    tray: Mutex<Vec<bool>>,
}

impl Ui for RecordingUi {
    fn emit(&self, name: &str, payload: Value) {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((name.to_owned(), payload));
    }

    fn refresh_tray(&self, settings: &SettingsData) {
        self.tray
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(settings.action_is_on(ActionName::ToggleKeybinds));
    }
}

impl RecordingUi {
    /// The events since the last look, their names and payloads.
    fn take(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The names of the events since the last look.
    fn names(&self) -> Vec<String> {
        self.take().into_iter().map(|(name, _)| name).collect()
    }

    fn tray_refreshes(&self) -> Vec<bool> {
        std::mem::take(&mut *self.tray.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

// =====================================================================================
// The harness
// =====================================================================================

/// The core with its engines around it, as the application makes it, without the threads: the
/// test is the thread of the core.
struct Harness {
    app: Arc<App>,
    core: Core,
    receiver: Receiver<Message>,
    ui: Arc<RecordingUi>,
    log: Arc<Log>,
    /// The hotkeys of the application, typed as the test set them.
    control: Arc<FakeControl>,
    storage: Storage,
    /// The profile is in a folder of its own, gone when the harness is.
    dir: TempDir,
}

impl Harness {
    /// A profile with the soundboards, the push to talk keys held for a sound, and every other
    /// setting as it is when the application starts.
    fn with(soundboards: Vec<SoundboardData>) -> Self {
        Self::with_backup_blocked(soundboards, false)
    }

    /// The same profile, with the saving of it blocked as it is when a copy before the migration
    /// could not be made.
    fn backup_blocked(soundboards: Vec<SoundboardData>) -> Self {
        Self::with_backup_blocked(soundboards, true)
    }

    fn with_backup_blocked(soundboards: Vec<SoundboardData>, backup_blocked: bool) -> Self {
        let settings = SettingsData {
            ptt_keys: vec![42],
            ..SettingsData::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        let log = Arc::new(Log::default());
        let (sender, receiver) = std::sync::mpsc::channel();
        let audio: Arc<dyn AudioBackend> = Arc::new(FakeAudio {
            log: Arc::clone(&log),
            sink: Arc::new(ChannelSink(sender.clone())),
            storage: storage.clone(),
        });
        let input: InputEngine = Arc::new(FakeInput {
            log: Arc::clone(&log),
        });
        let app = App::new(
            storage.clone(),
            settings,
            sender,
            audio,
            input,
            backup_blocked,
        );
        let control = Arc::new(FakeControl {
            log: Arc::clone(&log),
            unavailable: Mutex::new(Vec::new()),
        });
        let hotkeys: HotkeyControl = control.clone();
        let core = Core::new(&app, soundboards, PlaybackStateData::default(), hotkeys);
        let ui = Arc::new(RecordingUi::default());
        let mut harness = Self {
            app,
            core,
            receiver,
            ui,
            log,
            control,
            storage,
            dir,
        };
        // What the thread of the core starts with. The soundboard of the settings is announced
        // before there is a window to hear it.
        harness.run(|core| core.start());
        harness.ui.take();
        harness
    }

    /// A profile with one soundboard: two sounds, a group of two, and a sound.
    fn new() -> Self {
        Self::with(vec![board(
            "board",
            vec![
                sound("a"),
                sound("b"),
                group("g", GroupMode::Sequence, vec![sound("c"), sound("d")]),
                sound("e"),
            ],
        )])
    }

    /// Does what the thread of the core does with everything sent since, and saves the progress.
    fn settle(&mut self) {
        while let Ok(message) = self.receiver.try_recv() {
            handle_message(&mut self.core, &*self.ui, message);
            self.core.persist_progress();
        }
    }

    /// Has the core do the work, as a command does, and then catches up with what it raised.
    fn run<T>(&mut self, work: impl FnOnce(&mut Core) -> T) -> T {
        let answer = work(&mut self.core);
        self.settle();
        answer
    }

    /// Says the hotkey registrations to refuse, the way Windows refuses the keys another
    /// program holds, until said otherwise.
    fn refuse_hotkeys(&self, keys: &[&[u32]]) {
        self.control
            .refuse(&keys.iter().map(|keys| keys.to_vec()).collect::<Vec<_>>());
    }

    /// The keys of the playable the library holds under `uuid`.
    fn keys_of(&self, uuid: &str) -> Vec<u32> {
        tree::node(
            &self.core.soundboards,
            &tree::find(&self.core.soundboards, uuid).unwrap(),
        )
        .unwrap()
        .base()
        .keys
        .clone()
    }
}

/// Base data with the given name, which is its uuid as well.
fn base(name: &str) -> BaseData {
    BaseData {
        uuid: name.to_owned(),
        name: name.to_owned(),
        volume: 1.0,
        keys: Vec::new(),
    }
}

fn sound(name: &str) -> PlayableNode {
    PlayableNode::Sound(SoundData {
        base: base(name),
        path: PathBuf::from(format!("C:/audio/{name}.mp3")),
    })
}

fn group(name: &str, mode: GroupMode, children: Vec<PlayableNode>) -> PlayableNode {
    PlayableNode::Group(GroupData {
        base: base(name),
        children,
        mode,
        busy_policy: GroupBusyPolicy::App,
        progress: None,
    })
}

fn board(name: &str, children: Vec<PlayableNode>) -> SoundboardData {
    SoundboardData {
        base: base(name),
        linked_folder: None,
        children,
    }
}

/// The uuids of the direct children of a container, in their order.
fn names_of(playables: &[PlayableNode]) -> Vec<&str> {
    playables.iter().map(|playable| playable.uuid()).collect()
}

/// The children of the group with the uuid; none when it is no group.
fn children_of(core: &Core, uuid: &str) -> Vec<PlayableNode> {
    tree::children(
        &tree::container(&core.soundboards, uuid).unwrap(),
        &core.soundboards,
    )
    .unwrap_or_default()
    .to_vec()
}

/// The names of the events, for the assertions.
fn names_of_events(events: &[(String, Value)]) -> Vec<&str> {
    events.iter().map(|(name, _)| name.as_str()).collect()
}

/// Sound files on disk, and the sounds that point at them.
fn files(dir: &Path, names: &[&str]) -> Vec<SoundData> {
    std::fs::create_dir_all(dir).unwrap();
    names
        .iter()
        .map(|name| {
            let path = dir.join(format!("{name}.mp3"));
            std::fs::write(&path, b"not really audio").unwrap();
            SoundData {
                base: base(name),
                path,
            }
        })
        .collect()
}

/// A draft of the settings, as the window sends one.
fn draft(entries: &[(&str, Value)]) -> Map<String, Value> {
    entries
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.clone()))
        .collect()
}

/// Holds the file open the way another program does: readable, but it can be neither moved nor
/// replaced while the handle lives.
#[cfg(windows)]
fn hold_without_delete(path: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 0x1;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .unwrap()
}

// =====================================================================================
// Adding sounds
// =====================================================================================

/// A package of a soundboard holding the sounds of `names`, as a file with its extension and
/// the sound that stands for it in an import.
fn package_file(dir: &Path, name: &str, names: &[&str]) -> SoundData {
    let packed = board(
        name,
        files(dir, names)
            .into_iter()
            .map(PlayableNode::Sound)
            .collect(),
    );
    let path = dir.join(format!("{name}.mspkg"));
    package::export_package_to_file(&packed, &path).unwrap();
    SoundData {
        base: base(name),
        path,
    }
}

#[test]
fn valid_sound_paths_take_their_extensions_in_any_case() {
    let paths = crate::commands::library::valid_sound_paths(vec![
        r"C:\Sounds\Airhorn.MP3".to_owned(),
        r"C:\Sounds\drum.Wav".to_owned(),
        r"C:\Sounds\crash.OGG".to_owned(),
        r"C:\Sounds\panel.MSPKG".to_owned(),
        r"C:\Sounds\notes.txt".to_owned(),
        r"C:\Sounds\solo.FLAC".to_owned(),
        String::new(),
    ]);

    // The audio files and the packages are kept however their extensions are spelled; the
    // other files, and the empty path, are not.
    assert_eq!(
        paths,
        [
            r"C:\Sounds\Airhorn.MP3",
            r"C:\Sounds\drum.Wav",
            r"C:\Sounds\crash.OGG",
            r"C:\Sounds\panel.MSPKG",
        ]
    );
}

#[test]
fn a_package_alone_becomes_a_soundboard_of_its_own_and_none_is_made_for_it() {
    let mut h = Harness::new();
    let incoming = h.dir.path().join("incoming");
    let packed = package_file(&incoming, "Packed", &["airhorn"]);

    let result = h
        .run(|core| core.add_sounds(vec![packed], None, false, None))
        .unwrap();

    // The package is a soundboard already: no Quick Soundboard is put around it, and the
    // window is told of the package's soundboard.
    assert_eq!(h.core.soundboards.len(), 2);
    let unpacked = h.core.soundboards[1].clone();
    assert_eq!(unpacked.base.name, "Packed");
    assert_ne!(unpacked.base.uuid, "Packed");
    assert_eq!(names_of(&unpacked.children).len(), 1);
    assert_eq!(unpacked.children[0].base().name, "airhorn");
    assert_eq!(
        result,
        AddSoundsResult::Saved {
            container_uuid: unpacked.base.uuid,
            cleanup_failures: Vec::new(),
        }
    );
    assert_eq!(h.ui.names(), ["soundboardAdded"]);
    // The sound plays from the unpacked file, not from the one it was packed from.
    let sounds_dir = h.storage.sounds_location(&h.core.settings());
    assert_eq!(std::fs::read_dir(&sounds_dir).unwrap().count(), 1);
}

#[test]
fn a_package_and_a_sound_without_a_destination_give_a_soundboard_each() {
    let mut h = Harness::new();
    let incoming = h.dir.path().join("incoming");
    let packed = package_file(&incoming, "Packed", &["airhorn"]);
    let loose = files(&incoming, &["bruh"]).remove(0);

    let result = h
        .run(|core| core.add_sounds(vec![packed, loose], None, false, None))
        .unwrap();

    assert_eq!(h.core.soundboards.len(), 3);
    assert_eq!(h.core.soundboards[1].base.name, "Packed");
    let quick = h.core.soundboards[2].clone();
    assert_eq!(quick.base.name, "New Soundboard");
    assert_eq!(names_of(&quick.children), ["bruh"]);
    // The sounds went to a soundboard of their own: it is what the window is told of.
    assert_eq!(
        result,
        AddSoundsResult::Saved {
            container_uuid: quick.base.uuid.clone(),
            cleanup_failures: Vec::new(),
        }
    );
    // The package's soundboard, then the one made for the sound, then the sound in it.
    let events = h.ui.take();
    assert_eq!(
        names_of_events(&events),
        ["soundboardAdded", "soundboardAdded", "playablesAdded"]
    );
    assert_eq!(
        events[0].1["soundboard"]["uuid"],
        h.core.soundboards[1].base.uuid
    );
    assert_eq!(events[1].1["soundboard"]["uuid"], quick.base.uuid);
    assert_eq!(events[2].1["parentUuid"], quick.base.uuid);
    let saved = h.storage.load_soundboards().unwrap();
    assert_eq!(saved.soundboards.len(), 3);
}

#[test]
fn sounds_added_to_a_soundboard_are_announced_one_by_one_and_saved() {
    let mut h = Harness::new();
    let incoming = h.dir.path().join("incoming");
    let sounds = files(&incoming, &["airhorn", "bruh"]);

    let result = h
        .run(|core| core.add_sounds(sounds, Some("board".to_owned()), false, None))
        .unwrap();

    assert_eq!(
        result,
        AddSoundsResult::Saved {
            container_uuid: "board".to_owned(),
            cleanup_failures: Vec::new(),
        }
    );
    assert_eq!(
        names_of(&h.core.soundboards[0].children),
        ["a", "b", "g", "e", "airhorn", "bruh"]
    );

    // The window hears of each sound as it is put in. They go to the end, which is where there
    // is no index to give.
    let events = h.ui.take();
    assert_eq!(
        names_of_events(&events),
        ["playablesAdded", "playablesAdded"]
    );
    assert_eq!(events[0].1["parentUuid"], "board");
    assert!(events[0].1.get("index").is_none());
    assert_eq!(events[0].1["playables"][0]["playable"]["uuid"], "airhorn");
    assert_eq!(events[1].1["playables"][0]["playable"]["uuid"], "bruh");

    // Not asked to move, the sounds play where their files are: nothing is copied.
    assert!(incoming.join("airhorn.mp3").is_file());
    assert!(incoming.join("bruh.mp3").is_file());
    assert!(!h.storage.default_sounds_dir().exists());

    // The hotkeys read the new trees, and the soundboards are on disk.
    assert!(h
        .log
        .lines()
        .contains(&"control.update 1 soundboard(s), keybinds=true".to_owned()));
    let saved = h.storage.load_soundboards().unwrap();
    assert_eq!(names_of(&saved.soundboards[0].children).len(), 6);
}

#[test]
fn sounds_without_a_destination_get_a_soundboard_of_their_own() {
    let mut h = Harness::new();
    let sounds = files(&h.dir.path().join("incoming"), &["airhorn"]);

    let result = h
        .run(|core| core.add_sounds(sounds, None, true, None))
        .unwrap();

    assert_eq!(h.core.soundboards.len(), 2);
    let added = h.core.soundboards[1].clone();
    assert_eq!(added.base.name, "New Soundboard");
    assert_eq!(names_of(&added.children), ["airhorn"]);
    assert_eq!(
        result,
        AddSoundsResult::Saved {
            container_uuid: added.base.uuid,
            cleanup_failures: Vec::new(),
        }
    );
    // The soundboard is announced before what it holds.
    assert_eq!(h.ui.names(), ["soundboardAdded", "playablesAdded"]);
    // The file was moved, not copied.
    assert!(!h.dir.path().join("incoming/airhorn.mp3").exists());
}

#[test]
fn while_the_saving_is_blocked_no_sound_is_imported_and_nothing_of_the_profile_is_written() {
    let mut h = Harness::backup_blocked(vec![board("board", vec![])]);
    let settings_path = h.storage.settings_path();
    let soundboards_path = h.storage.soundboards_path();
    std::fs::create_dir_all(soundboards_path.parent().unwrap()).unwrap();
    std::fs::write(&soundboards_path, b"as the fork left it").unwrap();
    let sounds_dir = h.storage.sounds_location(&h.core.settings());
    std::fs::create_dir_all(&sounds_dir).unwrap();
    let sounds = files(&h.dir.path().join("incoming"), &["airhorn"]);

    // Before any file is looked up or touched.
    let result =
        h.run(|core| core.add_sounds(sounds, Some("not a container".to_owned()), true, None));

    assert!(
        result
            .as_ref()
            .is_err_and(|error| error.to_string().contains("pre-migration backup")),
        "{result:?}"
    );
    assert!(h.dir.path().join("incoming/airhorn.mp3").is_file());
    assert_eq!(std::fs::read_dir(&sounds_dir).unwrap().count(), 0);
    assert_eq!(h.core.soundboards.len(), 1);
    assert_eq!(
        std::fs::read(&soundboards_path).unwrap(),
        b"as the fork left it"
    );
    assert!(h.ui.take().is_empty());

    // The settings are not saved either, and stay as they were.
    let error = h
        .run(|core| core.save_settings(draft(&[("mainDeviceVolume", json!(0.5))])))
        .unwrap_err();
    assert!(error.to_string().contains("pre-migration backup"));
    assert!(!settings_path.exists());
    assert_eq!(h.app.settings().main_device_volume, 1.0);

    // Once the copies could be made, the import goes as it always does.
    let mut h = Harness::new();
    let sounds = files(&h.dir.path().join("incoming"), &["airhorn"]);
    h.run(|core| core.add_sounds(sounds, None, true, None))
        .unwrap();
    assert!(!h.dir.path().join("incoming/airhorn.mp3").exists());
    assert_eq!(names_of(&h.core.soundboards[1].children), ["airhorn"]);
    assert!(h.storage.soundboards_path().is_file());
}

#[test]
fn sounds_that_cannot_be_moved_are_reported_and_nothing_else_changes() {
    let mut h = Harness::new();
    // A file that is not there anymore, as one deleted in the meantime.
    let sounds = vec![SoundData {
        base: base("gone"),
        path: h.dir.path().join("incoming/gone.mp3"),
    }];

    let result = h
        .run(|core| core.add_sounds(sounds, Some("board".to_owned()), true, None))
        .unwrap();

    assert_eq!(result, AddSoundsResult::MoveFailed);
    assert_eq!(
        names_of(&h.core.soundboards[0].children),
        ["a", "b", "g", "e"]
    );
    let events = h.ui.take();
    assert_eq!(names_of_events(&events), ["soundsAddFailed"]);
    // One reason, naming the sound.
    assert_eq!(events[0].1.as_array().unwrap().len(), 1);
    assert!(events[0].1[0].as_str().unwrap().starts_with("gone: "));
}

#[test]
fn a_destination_deleted_during_the_import_saves_the_moved_sounds_all_the_same() {
    let mut h = Harness::new();
    let sounds = files(&h.dir.path().join("incoming"), &["airhorn"]);
    let destination = Some("g".to_owned());

    // The three steps of the command, one after the other, with the destination group deleted
    // while the files are moved.
    let location = h.core.prepare_add_sounds(destination.as_deref()).unwrap();
    let imported = crate::commands::library::import_files(sounds, &location, true);
    h.run(|core| core.delete_playable("g")).unwrap();
    assert!(h.core.get_playable("g").is_none());

    let result = h
        .run(|core| core.commit_add_sounds(imported, destination, None))
        .unwrap();

    // The file is gone from where it was: it must have somewhere to play from.
    assert!(!h.dir.path().join("incoming/airhorn.mp3").exists());
    assert_eq!(h.core.soundboards.len(), 2);
    let quick = h.core.soundboards[1].clone();
    assert_eq!(quick.base.name, "New Soundboard");
    assert_eq!(names_of(&quick.children), ["airhorn"]);
    assert_eq!(
        result,
        AddSoundsResult::Saved {
            container_uuid: quick.base.uuid.clone(),
            cleanup_failures: Vec::new(),
        }
    );
    // The soundboard is announced before what it holds, and the group only as removed.
    assert_eq!(
        h.ui.names(),
        ["playableRemoved", "soundboardAdded", "playablesAdded"]
    );
    // It is on disk as well, so nothing is orphaned by the next launch.
    let saved = h.storage.load_soundboards().unwrap();
    assert_eq!(saved.soundboards.len(), 2);
    assert_eq!(names_of(&saved.soundboards[1].children), ["airhorn"]);
    let PlayableNode::Sound(airhorn) = &saved.soundboards[1].children[0] else {
        panic!("the moved sound is a sound");
    };
    assert!(airhorn.path.is_file());
}

#[test]
fn a_soundboard_whose_uuid_is_in_the_library_already_is_refused() {
    let mut h = Harness::new();
    let extra = board("extra", vec![sound("airhorn")]);
    let uuid = extra.base.uuid.clone();

    h.run(|core| core.add_soundboard(extra.clone())).unwrap();
    assert_eq!(h.core.soundboards.len(), 2);
    h.ui.take();

    let error = h.run(|core| core.add_soundboard(extra)).unwrap_err();

    assert_eq!(error.code, "ipc.unknown");
    assert_eq!(
        h.core
            .soundboards
            .iter()
            .filter(|board| board.base.uuid == uuid)
            .count(),
        1
    );
    assert_eq!(h.core.soundboards.len(), 2);
    assert!(h.ui.names().is_empty());
    let saved = h.storage.load_soundboards().unwrap();
    assert_eq!(saved.soundboards.len(), 2);
}

#[test]
fn a_destination_that_does_not_exist_refuses_before_any_file_is_moved() {
    let mut h = Harness::new();
    let sounds = files(&h.dir.path().join("incoming"), &["airhorn"]);

    let error = h
        .run(|core| core.add_sounds(sounds, Some("nowhere".to_owned()), true, None))
        .unwrap_err();

    assert_eq!(error.code, error_code::LIBRARY_NOT_FOUND);
    assert!(h.dir.path().join("incoming/airhorn.mp3").is_file());
    assert!(h.ui.names().is_empty());
}

#[cfg(windows)]
#[test]
fn a_save_that_fails_is_told_with_what_was_added_all_the_same() {
    let mut h = Harness::new();
    let sounds = files(&h.dir.path().join("incoming"), &["airhorn"]);
    // The file is there to be held: the soundboards were saved.
    h.storage.save_soundboards(&h.core.soundboards).unwrap();
    let _held = hold_without_delete(&h.storage.soundboards_path());

    let result = h
        .run(|core| core.add_sounds(sounds, Some("board".to_owned()), false, None))
        .unwrap();

    // What was added stands in memory; the window is told that it is not on disk.
    assert_eq!(names_of(&h.core.soundboards[0].children).len(), 5);
    match result {
        AddSoundsResult::SaveFailed {
            container_uuid,
            error,
        } => {
            assert_eq!(container_uuid, "board");
            assert!(!error.is_empty());
        }
        other => panic!("expected a failed save, got {other:?}"),
    }
}

// =====================================================================================
// Moving, copying, grouping
// =====================================================================================

#[test]
fn a_moved_playable_leaves_its_place_and_is_announced_at_its_new_one() {
    let mut h = Harness::new();

    h.run(|core| {
        core.copy_or_move_playable("e", Some("g".to_owned()), true, 0)
            .unwrap()
    });

    assert_eq!(names_of(&h.core.soundboards[0].children), ["a", "b", "g"]);
    assert_eq!(names_of(&children_of(&h.core, "g")), ["e", "c", "d"]);

    // The group tells its progress: once as the engine sees the new trees, and once as the
    // fork's capture did. The soundboard has none to tell.
    let events = h.ui.take();
    assert_eq!(
        names_of_events(&events),
        [
            "playableRemoved",
            "playablesAdded",
            "groupProgressChanged",
            "groupProgressChanged"
        ]
    );
    assert_eq!(events[0].1["uuid"], "e");
    assert_eq!(events[1].1["parentUuid"], "g");
    assert_eq!(events[1].1["index"], 0);
    assert_eq!(events[1].1["playables"][0]["playable"]["uuid"], "e");
}

#[test]
fn a_copy_has_uuids_of_its_own_and_the_original_stays() {
    let mut h = Harness::new();

    h.run(|core| {
        core.copy_or_move_playable("g", Some("board".to_owned()), false, 0)
            .unwrap()
    });

    assert_eq!(names_of(&h.core.soundboards[0].children).len(), 5);
    let copy = children_of(&h.core, "board")[0].clone();
    assert!(copy.is_group());
    assert_ne!(copy.uuid(), "g");
    let children = children_of(&h.core, copy.uuid());
    let copied = names_of(&children);
    assert_eq!(copied.len(), 2);
    assert!(!copied.contains(&"c") && !copied.contains(&"d"));

    // Nothing was removed, and only the copy was announced.
    let events = h.ui.take();
    assert_eq!(names_of_events(&events), ["playablesAdded"]);
    assert_eq!(events[0].1["playables"][0]["playable"]["uuid"], copy.uuid());
}

#[test]
fn a_playable_dropped_on_the_soundboards_becomes_one_of_its_own() {
    let mut h = Harness::new();

    h.run(|core| core.copy_or_move_playable("g", None, true, 0).unwrap());

    assert_eq!(names_of(&h.core.soundboards[0].children), ["a", "b", "e"]);
    assert_eq!(h.core.soundboards.len(), 2);
    assert_eq!(h.core.soundboards[1].base.name, "g");
    assert_eq!(names_of(&h.core.soundboards[1].children), ["g"]);
    assert_eq!(h.ui.names(), ["playableRemoved", "soundboardAdded"]);
}

#[test]
fn nothing_is_added_by_hand_to_a_linked_soundboard() {
    let mut linked = board("linked", vec![]);
    linked.linked_folder = Some(PathBuf::from("C:/nowhere"));
    let mut h = Harness::with(vec![board("board", vec![sound("a")]), linked]);

    let error = h
        .run(|core| core.copy_or_move_playable("a", Some("linked".to_owned()), false, 0))
        .unwrap_err();

    assert!(error.to_string().contains("linked Soundboard"));
    assert!(h.core.soundboards[1].children.is_empty());
}

#[test]
fn a_group_is_created_random_at_the_place_of_its_main_playable_and_dissolves_in_order() {
    let mut h = Harness::new();

    h.run(|core| core.create_group("b", "e", false).unwrap());

    // The board: a, [b, e], g. The group takes the place of b, and e left the end.
    assert_eq!(names_of(&h.core.soundboards[0].children).len(), 3);
    let created = h.core.soundboards[0].children[1].clone();
    let PlayableNode::Group(data) = &created else {
        panic!("a group was expected");
    };
    assert_eq!(data.mode, GroupMode::Random);
    assert_eq!(data.base.name, "b");
    assert_eq!(names_of(&data.children), ["b", "e"]);

    let events = h.ui.take();
    assert_eq!(
        names_of_events(&events),
        ["playableRemoved", "playableRemoved", "playablesAdded"]
    );
    assert_eq!(events[0].1["uuid"], "e");
    assert_eq!(events[1].1["uuid"], "b");
    assert_eq!(events[2].1["index"], 1);

    h.run(|core| core.ungroup_group(created.uuid()).unwrap());

    assert_eq!(
        names_of(&h.core.soundboards[0].children),
        ["a", "b", "e", "g"]
    );
    let events = h.ui.take();
    assert_eq!(
        names_of_events(&events),
        ["playableRemoved", "playablesAdded"]
    );
    assert_eq!(events[1].1["index"], 1);
    assert_eq!(events[1].1["playables"].as_array().unwrap().len(), 2);
}

#[test]
fn a_soundboard_sorts_only_its_sounds_and_a_group_everything_it_holds() {
    let unsorted = vec![
        sound("c"),
        group("g", GroupMode::Sequence, vec![sound("b"), sound("a")]),
        sound("d"),
    ];
    let mut h = Harness::with(vec![board("board", unsorted)]);

    h.run(|core| core.sort_soundboard("board").unwrap());

    // The groups keep their places: the sounds fill the places of the sounds, in order.
    assert_eq!(names_of(&h.core.soundboards[0].children), ["c", "g", "d"]);
    assert_eq!(names_of(&children_of(&h.core, "g")), ["b", "a"]);
    let events = h.ui.take();
    assert_eq!(names_of_events(&events), ["containerSorted"]);
    assert_eq!(events[0].1["containerUuid"], "board");
    assert_eq!(events[0].1["itemsUuids"], json!(["c", "g", "d"]));

    h.run(|core| core.sort_soundboard("g").unwrap());

    assert_eq!(names_of(&children_of(&h.core, "g")), ["a", "b"]);
}

#[test]
fn an_empty_group_is_added_at_the_end_as_a_shuffle_group() {
    let mut h = Harness::new();

    let group = h.run(|core| core.create_empty_group("board", "Fresh", None).unwrap());

    let PlayableNode::Group(data) = &group else {
        panic!("a group was expected");
    };
    assert_eq!(data.mode, GroupMode::Shuffle);
    assert_eq!(data.base.name, "Fresh");
    assert_eq!(
        names_of(&h.core.soundboards[0].children),
        ["a", "b", "g", "e", group.uuid()]
    );
    let events = h.ui.take();
    assert_eq!(names_of_events(&events), ["playablesAdded"]);
    assert_eq!(events[0].1["index"], 4);
    assert_eq!(events[0].1["initialExpanded"], true);
}

// =====================================================================================
// Soundboards
// =====================================================================================

#[test]
fn the_current_soundboard_is_the_one_at_the_same_place_after_a_deletion() {
    let boards = vec![
        board("one", vec![]),
        board("two", vec![]),
        board("three", vec![]),
    ];
    let mut h = Harness::with(boards);

    h.run(|core| core.set_current_soundboard("two").unwrap());
    assert_eq!(h.app.settings().selected_soundboard, 1);
    h.ui.take();

    h.run(|core| core.delete_soundboard("two").unwrap());

    assert_eq!(h.core.soundboards.len(), 2);
    assert_eq!(h.app.settings().selected_soundboard, 1);
    assert_eq!(h.core.current_soundboard().unwrap().base.uuid, "three");
    assert_eq!(
        h.ui.names(),
        ["soundboardRemoved", "currentSoundboardChanged"]
    );
    assert_eq!(h.storage.load_settings().unwrap().selected_soundboard, 1);
}

#[test]
fn the_soundboard_that_is_current_stays_current_when_it_is_moved() {
    let boards = vec![
        board("one", vec![]),
        board("two", vec![]),
        board("three", vec![]),
    ];
    let mut h = Harness::with(boards);

    h.run(|core| core.set_current_soundboard("three").unwrap());
    h.ui.take();

    h.run(|core| core.move_soundboard("three", 0).unwrap());

    assert_eq!(h.core.current_soundboard().unwrap().base.uuid, "three");
    assert_eq!(h.app.settings().selected_soundboard, 0);
    assert_eq!(h.ui.names(), ["soundboardRemoved", "soundboardAdded"]);
}

#[test]
fn a_linked_soundboard_is_in_line_with_its_folder_and_watched() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("airhorn.mp3"), b"not really audio").unwrap();
    let mut linked = board("linked", vec![]);
    linked.linked_folder = Some(folder.path().to_path_buf());
    let mut h = Harness::with(vec![board("board", vec![]), linked]);

    // Every folder a soundboard is linked to has its watcher.
    assert_eq!(h.core.watchers.len(), 1);

    // The soundboard follows its folder once it is the current one.
    h.run(|core| core.set_current_soundboard("linked").unwrap());
    let names: Vec<String> = h.core.soundboards[1]
        .children
        .iter()
        .map(|child| child.base().name.clone())
        .collect();
    assert_eq!(names, ["airhorn"]);

    // Unlinked, its folder is no longer watched.
    let mut unlinked = h.core.soundboards[1].clone();
    unlinked.linked_folder = None;
    h.run(|core| core.edit_soundboard(unlinked).unwrap());
    assert!(h.core.watchers.is_empty());
}

// =====================================================================================
// Settings
// =====================================================================================

// =====================================================================================
// A library that cannot be saved
// =====================================================================================

/// Holds `Soundboards.json` so that it cannot be replaced, as another program would.
#[cfg(windows)]
fn hold_library(h: &Harness) -> std::fs::File {
    h.storage.save_soundboards(&h.core.soundboards).unwrap();
    hold_without_delete(&h.storage.soundboards_path())
}

#[cfg(windows)]
#[test]
fn an_edit_whose_save_fails_is_undone_and_told_to_no_one() {
    let mut h = Harness::new();
    let before = h.core.soundboards.clone();
    h.log.clear();
    let _held = hold_library(&h);

    let PlayableNode::Sound(mut edited) = sound("a") else {
        panic!("a sound was expected");
    };
    edited.base.name = "renamed".to_owned();
    let error = h
        .run(|core| core.edit_playable(&PlayableNode::Sound(edited)))
        .unwrap_err();
    assert_eq!(error.code, "library.saveFailed");

    // The soundboards are as they were: the window, the hotkeys and the engine heard nothing.
    assert_eq!(h.core.soundboards, before);
    assert_eq!(h.ui.names(), Vec::<String>::new());
    assert_eq!(
        names_of(&h.core.soundboards[0].children),
        ["a", "b", "g", "e"]
    );
    assert!(!h
        .log
        .lines()
        .iter()
        .any(|line| line.starts_with("control.update")));
    assert_eq!(h.storage.load_soundboards().unwrap().soundboards, before);

    // The same for a deletion.
    let error = h.run(|core| core.delete_playable("g")).unwrap_err();
    assert!(matches!(error, CoreError::Io(_)), "{error}");
    assert_eq!(h.core.soundboards, before);
    assert_eq!(h.ui.names(), Vec::<String>::new());

    // And for an edited soundboard, one linked to a folder: it is not watched either.
    let folder = tempfile::tempdir().unwrap();
    let mut linked = h.core.soundboards[0].clone();
    linked.base.name = "renamed board".to_owned();
    linked.linked_folder = Some(folder.path().to_path_buf());
    let error = h.run(|core| core.edit_soundboard(linked)).unwrap_err();
    assert_eq!(error.code, "library.saveFailed");
    assert_eq!(h.core.soundboards, before);
    assert_eq!(h.ui.names(), Vec::<String>::new());
    assert!(h.core.watchers.is_empty());

    // A move and a soundboard that goes are undone with the selection.
    let boards = vec![
        board("one", vec![]),
        board("two", vec![sound("a")]),
        board("three", vec![]),
    ];
    let mut h = Harness::with(boards);
    h.run(|core| core.set_current_soundboard("two").unwrap());
    h.ui.take();
    let before = h.core.soundboards.clone();
    let _held = hold_library(&h);
    let error = h.run(|core| core.move_soundboard("two", 0)).unwrap_err();
    assert!(matches!(error, CoreError::Io(_)), "{error}");
    assert_eq!(h.core.soundboards, before);
    assert_eq!(h.app.settings().selected_soundboard, 1);
    let error = h.run(|core| core.delete_soundboard("two")).unwrap_err();
    assert!(matches!(error, CoreError::Io(_)), "{error}");
    assert_eq!(h.core.soundboards, before);
    assert_eq!(h.app.settings().selected_soundboard, 1);
    assert_eq!(h.ui.names(), Vec::<String>::new());

    // Once the file can be written again, the same edit goes through.
    drop(_held);
    h.run(|core| core.move_soundboard("two", 0)).unwrap();
    assert_eq!(h.app.settings().selected_soundboard, 0);
    assert_eq!(h.ui.names(), ["soundboardRemoved", "soundboardAdded"]);
}

#[test]
fn a_settings_draft_replaces_what_it_names_and_a_wrong_shape_rejects_it_whole() {
    let mut h = Harness::new();

    h.run(|core| {
        core.save_settings(draft(&[
            ("mainDeviceVolume", json!(0.5)),
            ("pttKeys", json!([1, 2])),
            ("closeAction", json!("exit")),
            ("minimizeToTaskbar", json!(true)),
            ("startOnWindowsLogin", json!(true)),
            ("startMinimizedToTray", json!(true)),
            ("theme", json!("light")),
        ]))
        .unwrap()
    });

    // What the draft left out is as it was.
    let saved = h.storage.load_settings().unwrap();
    assert_eq!(saved.main_device_volume, 0.5);
    assert_eq!(saved.ptt_keys, [1, 2]);
    assert_eq!(saved.main_device, "default");
    assert_eq!(saved.close_action, CloseAction::Exit);
    assert!(saved.minimize_to_taskbar);
    assert!(saved.start_on_windows_login);
    assert!(saved.start_minimized_to_tray);
    assert_eq!(saved.theme, Theme::Light);
    assert_eq!(h.ui.names(), ["settingsChanged"]);

    let error = h
        .run(|core| {
            core.save_settings(draft(&[
                ("pttKeys", json!("not a list")),
                ("mainDeviceVolume", json!(0.9)),
                ("closeAction", json!("boom")),
                ("startOnWindowsLogin", json!("yes")),
                ("theme", json!("neon")),
            ]))
        })
        .unwrap_err();

    // Nothing of the draft was saved.
    assert_eq!(error.code, error_code::IPC_UNKNOWN);
    assert_eq!(h.app.settings().ptt_keys, [1, 2]);
    assert_eq!(h.app.settings().main_device_volume, 0.5);
    assert_eq!(h.app.settings().theme, Theme::Light);
    assert_eq!(h.storage.load_settings().unwrap().main_device_volume, 0.5);
    assert_eq!(
        h.storage.load_settings().unwrap().close_action,
        CloseAction::Exit
    );
    assert_eq!(h.storage.load_settings().unwrap().theme, Theme::Light);

    // `minimize`, the third answer a version before this one gave a close, is read from a
    // profile as the two flags; the window does not send it any more.
    let error = h
        .run(|core| {
            core.save_settings(draft(&[
                ("closeAction", json!("minimize")),
                ("mainDeviceVolume", json!(0.9)),
            ]))
        })
        .unwrap_err();
    assert!(
        error.message.contains("one of tray, exit"),
        "{}",
        error.message
    );
    assert_eq!(h.storage.load_settings().unwrap().main_device_volume, 0.5);
}

#[test]
fn the_secondary_device_is_set_cleared_or_left_alone_with_its_volume() {
    let mut h = Harness::new();

    // A device given is the secondary one.
    crate::commands::settings::set_secondary_device_of(&h.app, Some("dev".to_owned()), None);
    h.settle();
    assert_eq!(h.app.settings().secondary_device, "dev");
    assert_eq!(h.storage.load_settings().unwrap().secondary_device, "dev");

    // An empty device is no secondary device; a volume alone leaves the device as it was.
    crate::commands::settings::set_secondary_device_of(&h.app, Some("".to_owned()), None);
    h.settle();
    assert_eq!(h.app.settings().secondary_device, "");

    crate::commands::settings::set_secondary_device_of(&h.app, Some("dev".to_owned()), None);
    h.settle();
    crate::commands::settings::set_secondary_device_of(&h.app, None, Some(0.5));
    h.settle();
    let settings = h.app.settings();
    assert_eq!(settings.secondary_device, "dev");
    assert_eq!(settings.secondary_device_volume, 0.5);
    assert_eq!(
        h.ui.names(),
        vec!["settingsChanged"; 4],
        "each change is told to the window"
    );
}

/// The devices the settings name play from the next launch on, and not before: a save asks
/// nothing of the audio engine for them, and the launch after it goes where they say.
#[test]
fn the_devices_of_the_settings_play_from_the_next_launch_and_not_before() {
    let mut h = Harness::with(vec![board("board", vec![sound("a")])]);
    let launch =
        |slots: usize| format!("audio.play_batch 1 copy(ies) on {slots} device(s), looped=false");

    // A new profile: the system default, and no secondary device.
    h.run(|core| core.play("a", false));
    assert!(h.log.lines().contains(&launch(1)));

    // The window saves what its lists picked, by the id of each device.
    h.log.clear();
    h.run(|core| {
        core.save_settings(draft(&[
            ("mainDevice", json!("headphones")),
            ("secondaryDevice", json!("cable")),
        ]))
        .unwrap()
    });
    let saved = h.storage.load_settings().unwrap();
    assert_eq!(
        (saved.main_device.as_str(), saved.secondary_device.as_str()),
        ("headphones", "cable")
    );
    // Nothing is asked of the audio engine for the devices — the loop flag alone, as for any
    // change: what plays goes on where it started.
    assert_eq!(asked_of_audio(&h), ["audio.set_loop false"]);

    // The next launch goes to both.
    h.run(|core| core.play("a", false));
    assert!(h.log.lines().contains(&launch(2)));

    // The secondary output switched off from the window: the next launch goes to the main
    // device alone.
    h.log.clear();
    h.run(|core| {
        core.save_settings(draft(&[("secondaryDevice", json!(""))]))
            .unwrap()
    });
    assert_eq!(asked_of_audio(&h), ["audio.set_loop false"]);
    h.run(|core| core.play("a", false));
    assert!(h.log.lines().contains(&launch(1)));
}

/// What was asked of the audio engine, in order.
fn asked_of_audio(h: &Harness) -> Vec<String> {
    h.log
        .lines()
        .into_iter()
        .filter(|line| line.starts_with("audio."))
        .collect()
}

#[test]
fn the_zoom_is_saved_with_a_draft_and_refused_outside_the_range_of_the_window() {
    let mut h = Harness::new();

    h.run(|core| {
        core.save_settings(draft(&[("zoomFactor", json!(1.5))]))
            .unwrap()
    });
    assert_eq!(h.storage.load_settings().unwrap().zoom_factor, 1.5);

    // The whole draft is refused, the field of its own that is right included.
    for wrong in [json!(7), json!(0.01), json!("big"), json!(null)] {
        let error = h
            .run(|core| {
                core.save_settings(draft(&[
                    ("zoomFactor", wrong.clone()),
                    ("theme", json!("light")),
                ]))
            })
            .unwrap_err();
        assert_eq!(error.code, error_code::IPC_UNKNOWN, "{wrong}");
        assert!(
            error.message.contains("a zoom between 0.2 and 2"),
            "{}",
            error.message
        );
    }
    assert_eq!(h.app.settings().zoom_factor, 1.5);
    assert_eq!(h.app.settings().theme, Theme::Dark);
}

#[test]
fn a_handover_is_waited_for_by_its_own_request() {
    let h = Harness::new();
    let app = &h.app;
    let first = app.request_handover();
    let second = app.request_handover();
    assert_eq!((first, second), (1, 2));

    // Nothing answered yet: the wait ends with its timeout.
    assert!(!app.wait_for_handover(first, Duration::from_millis(1)));

    // The first request is answered: who asked for it goes on, who asked for the second waits.
    app.handed_over(first);
    assert!(app.wait_for_handover(first, Duration::from_secs(5)));
    assert!(!app.wait_for_handover(second, Duration::from_millis(1)));

    // The answer comes from another thread, as it does from the window: it wakes the wait.
    let answering = Arc::clone(app);
    let thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        answering.handed_over(second);
    });
    assert!(app.wait_for_handover(second, Duration::from_secs(5)));
    thread.join().unwrap();

    // An answer that comes again, or to a request nobody waits for any more, is no harm.
    app.handed_over(second);
    assert!(app.wait_for_handover(first, Duration::from_secs(5)));
    assert!(app.wait_for_handover(second, Duration::from_secs(5)));
}

// =====================================================================================
// The window that leaves, and the exit
// =====================================================================================

#[test]
fn the_close_and_the_minimize_go_by_their_own_lists_of_the_settings() {
    // The two lists the settings page offers are independent: of the ×, whether the
    // application stays in its tray or ends; of the "−", whether the window stays on the
    // taskbar or goes to the tray. All four combinations are there to be set.
    for (close, taskbar) in [
        (CloseAction::Tray, false),
        (CloseAction::Tray, true),
        (CloseAction::Exit, false),
        (CloseAction::Exit, true),
    ] {
        let settings = SettingsData {
            close_action: close,
            minimize_to_taskbar: taskbar,
            ..SettingsData::default()
        };
        // The × goes by its list alone, the "−" by its own: a close that keeps the
        // application no longer minimizes on the taskbar, and a minimize says nothing of
        // the close.
        assert_eq!(
            on_close(&settings),
            if close == CloseAction::Exit {
                OnClose::Exit
            } else {
                OnClose::Tray
            },
            "{settings:?}"
        );
        assert_eq!(
            on_minimize(&settings),
            if taskbar {
                OnMinimize::Taskbar
            } else {
                OnMinimize::Tray
            },
            "{settings:?}"
        );
    }
}

#[test]
fn a_window_that_leaves_for_the_tray_does_not_end_the_application() {
    let h = Harness::new();
    let app = &h.app;
    // The cross, with the tray chosen: the window is on its way out, and a close that comes
    // again meanwhile is not another leaving.
    assert!(app.begin_unload());
    assert!(!app.begin_unload());
    // Asked for while on its way, from the tray: made again once it is gone.
    app.request_reopen();

    // Gone. What it still recorded is ended, and the flag of the unloading is taken away with
    // it: from here on `is_unloading` says nothing of the way the window went.
    assert_eq!(window_gone(app), AfterWindowGone::Tray { reopen: true });
    assert!(h
        .log
        .lines()
        .contains(&"input.stop_all_recording".to_owned()));
    assert!(!app.is_unloading());
    assert!(!app.take_reopen(), "the ask went along with the answer");

    // The runtime asks to end the process the moment its last window is destroyed, right after
    // `Destroyed`. That is the window's leaving and nothing else: not let through, and nothing
    // stopped — the application stays, in its tray.
    assert_eq!(exit_requested(app, None), ExitVerdict::Prevent);
    assert!(!app.is_shutting_down());
    assert!(!h.log.lines().contains(&"control.stop".to_owned()));
    // Asked for again right after, it is not the leaving any more: an exit to stop for.
    assert_eq!(exit_requested(app, None), ExitVerdict::Stop);

    // "Close" of the tray with no window open — what `shutdown::coordinate` begins with. Once:
    // a second ask changes nothing, and ends nothing before the stop is over.
    assert!(app.begin_shutdown());
    assert!(!app.begin_shutdown());
    assert_eq!(window_gone(app), AfterWindowGone::Stopping);
    // A request without a code that comes while it stops is not let through either.
    assert_eq!(exit_requested(app, None), ExitVerdict::Prevent);
    // Stopped: the application ends the process itself, and that is let through.
    assert_eq!(exit_requested(app, Some(0)), ExitVerdict::Release);
}

#[test]
fn a_window_gone_for_good_ends_the_application_and_the_exit_waits_for_the_stop() {
    let h = Harness::new();
    let app = &h.app;
    // Destroyed with no unloading under way, as a close of the system takes a window: the
    // application ends with it.
    assert_eq!(window_gone(app), AfterWindowGone::Exit);

    // The exit asked for after it stops the engines first, whoever asks: the runtime, for its
    // last window, or the application's own `exit`.
    assert_eq!(exit_requested(app, None), ExitVerdict::Stop);
    assert_eq!(exit_requested(app, Some(0)), ExitVerdict::Stop);

    // The stop began (`shutdown::coordinate`), and is not done yet. A request that comes
    // meanwhile is not let through: the process ends once the engines are stopped, and not
    // before.
    assert!(app.begin_shutdown());
    assert_eq!(exit_requested(app, None), ExitVerdict::Prevent);
    assert_eq!(window_gone(app), AfterWindowGone::Stopping);
    // Stopped: let through.
    assert_eq!(exit_requested(app, Some(0)), ExitVerdict::Release);
}

#[test]
fn the_window_is_made_once_however_many_ask_for_it_at_once() {
    let h = Harness::new();
    let app = &h.app;
    // The tray, a second copy of the application, and the way back from the tray can ask while
    // the window is being made: the one makes it, the others find it made.
    assert!(app.begin_create());
    assert!(!app.begin_create());
    app.end_create();
    assert!(app.begin_create());
}

#[test]
fn a_profile_of_an_older_version_opens_with_the_two_flags_of_the_close() {
    for (saved, close, taskbar) in [
        // Before the close had an answer of its own: `minToTray` sets closeAction while
        // `minimizeToTaskbar` defaults to true when omitted.
        (r#"{ "minToTray": true }"#, CloseAction::Tray, true),
        (r#"{ "minToTray": false }"#, CloseAction::Exit, true),
        // The third answer of a version before this one: both flags on.
        (r#"{ "closeAction": "minimize" }"#, CloseAction::Tray, true),
        // With the tray, the saved flag of the taskbar says what becomes of the window.
        (
            r#"{ "closeAction": "tray", "minimizeToTaskbar": true }"#,
            CloseAction::Tray,
            true,
        ),
        (
            r#"{ "closeAction": "tray", "minimizeToTaskbar": false }"#,
            CloseAction::Tray,
            false,
        ),
        // With the end, the flag is kept for the "−" button and for the tray chosen again.
        (
            r#"{ "closeAction": "exit", "minimizeToTaskbar": false }"#,
            CloseAction::Exit,
            false,
        ),
        (
            r#"{ "closeAction": "exit", "minimizeToTaskbar": true }"#,
            CloseAction::Exit,
            true,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        std::fs::create_dir_all(storage.dir()).unwrap();
        std::fs::write(storage.settings_path(), saved).unwrap();

        let profile = load_profile(&storage);

        assert!(
            profile.problems.is_empty(),
            "{saved}: {:?}",
            profile.problems
        );
        assert_eq!(profile.settings.close_action, close, "{saved}");
        assert_eq!(profile.settings.minimize_to_taskbar, taskbar, "{saved}");
        // A profile that says nothing of starting with Windows starts neither way.
        assert!(!profile.settings.start_on_windows_login, "{saved}");
        assert!(!profile.settings.start_minimized_to_tray, "{saved}");

        // Saved as the two flags, which come back the same after a restart.
        storage.save_settings(&profile.settings).unwrap();
        let again = load_profile(&storage).settings;
        assert_eq!(
            (again.close_action, again.minimize_to_taskbar),
            (close, taskbar),
            "{saved}"
        );
        assert!(!again.start_on_windows_login, "{saved}");
        assert!(!again.start_minimized_to_tray, "{saved}");
    }
}

#[test]
fn the_ways_of_starting_with_windows_survive_a_restart_through_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path());
    std::fs::create_dir_all(storage.dir()).unwrap();
    std::fs::write(
        storage.settings_path(),
        r#"{ "startOnWindowsLogin": true, "startMinimizedToTray": true }"#,
    )
    .unwrap();

    let profile = load_profile(&storage);
    assert!(profile.problems.is_empty(), "{:?}", profile.problems);
    assert!(profile.settings.start_on_windows_login);
    assert!(profile.settings.start_minimized_to_tray);

    // Saved again, and the next start finds them as they were.
    storage.save_settings(&profile.settings).unwrap();
    let again = load_profile(&storage).settings;
    assert!(again.start_on_windows_login);
    assert!(again.start_minimized_to_tray);
}

#[test]
fn settings_changed_elsewhere_are_brought_to_the_engines_and_saved_when_asked_to() {
    let mut h = Harness::new();
    h.log.clear();
    h.ui.take();

    h.app
        .change_settings(true, |settings| settings.main_device_volume = 0.25);
    h.settle();

    assert_eq!(h.storage.load_settings().unwrap().main_device_volume, 0.25);
    assert_eq!(h.ui.names(), ["settingsChanged"]);

    h.app
        .change_settings(false, |settings| settings.main_device_volume = 0.75);
    h.settle();

    // The engines read the new settings; the file has the saved value.
    assert_eq!(h.app.settings().main_device_volume, 0.75);
    assert_eq!(h.storage.load_settings().unwrap().main_device_volume, 0.25);
    assert_eq!(
        h.log
            .lines()
            .iter()
            .filter(|line| *line == "control.update 1 soundboard(s), keybinds=true")
            .count(),
        2
    );
}

#[test]
fn a_toggle_is_saved_and_the_window_and_the_tray_hear_of_it() {
    let mut h = Harness::new();

    h.run(|core| {
        core.run_quick_action(ActionName::ToggleSoundLooping, false)
            .unwrap()
    });

    assert!(h
        .app
        .settings()
        .action_is_on(ActionName::ToggleSoundLooping));
    assert!(h
        .storage
        .load_settings()
        .unwrap()
        .action_is_on(ActionName::ToggleSoundLooping));
    // The settings are told first: the toggle follows them.
    assert_eq!(h.ui.names(), ["settingsChanged", "loopSoundsChanged"]);
    assert_eq!(h.ui.tray_refreshes(), [true]);
    assert!(h.log.lines().contains(&"audio.set_loop true".to_owned()));

    // And once more, it is off again.
    h.run(|core| {
        core.run_quick_action(ActionName::ToggleSoundLooping, false)
            .unwrap()
    });
    assert!(!h
        .app
        .settings()
        .action_is_on(ActionName::ToggleSoundLooping));
}

#[cfg(windows)]
#[test]
fn a_change_whose_save_fails_is_undone_without_a_toggle_that_came_in_the_meantime() {
    let mut h = Harness::new();
    h.ui.take();
    // The file is there to be held: the settings were saved.
    h.storage.save_settings(&h.core.settings()).unwrap();
    let _held = hold_without_delete(&h.storage.settings_path());
    let before = h.app.settings();

    // While the core writes the file, the hook of a hotkey toggles, as `hotkeys.rs` does.
    let toggled = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let app = Arc::clone(&h.app);
    let flipped = Arc::clone(&toggled);
    h.core.before_settings_save = Some(Box::new(move || {
        app.change_settings(true, |settings| {
            let on = !settings.action_is_on(ActionName::ToggleSoundLooping);
            settings
                .quick_action_states
                .insert(ActionName::ToggleSoundLooping, on);
            flipped.store(on, std::sync::atomic::Ordering::SeqCst);
        });
    }));
    let error = h
        .run(|core| {
            core.set_settings(true, |settings| {
                settings.main_device_volume = 0.25;
                settings.zoom_factor = 2.0;
            })
        })
        .unwrap_err();
    h.core.before_settings_save = None;

    // The change is not on disk, and is undone in memory.
    assert!(matches!(error, CoreError::Io(_)), "{error}");
    assert_eq!(h.storage.load_settings().unwrap().main_device_volume, 1.0);
    assert_eq!(h.app.settings().main_device_volume, 1.0);
    assert_eq!(h.app.settings().zoom_factor, 1.0);
    // The toggle of the hotkey, which the change did not touch, stands.
    assert_ne!(
        h.app
            .settings()
            .action_is_on(ActionName::ToggleSoundLooping),
        before.action_is_on(ActionName::ToggleSoundLooping),
        "the toggle of the hotkey stands"
    );
    assert_eq!(h.app.settings().quick_action_states, {
        let mut states = before.quick_action_states.clone();
        states.insert(
            ActionName::ToggleSoundLooping,
            toggled.load(std::sync::atomic::Ordering::SeqCst),
        );
        states
    });
    // The toggle reaches the engines; the change that failed told nothing.
    assert_eq!(h.ui.names(), ["settingsChanged"]);
}

#[test]
fn undo_change_rolls_back_every_field_the_settings_serialize() {
    // Every field holds a value the file keeps, also the ones left out of it when they are
    // at their default: both ways of starting with Windows, the uuid of the soundboard, and
    // a zoom off 100%.
    let before = SettingsData {
        close_action: CloseAction::Exit,
        minimize_to_taskbar: false,
        start_on_windows_login: true,
        start_minimized_to_tray: true,
        main_device: "main-before".to_owned(),
        secondary_device: "secondary-before".to_owned(),
        main_device_volume: 0.25,
        secondary_device_volume: 0.5,
        selected_soundboard: 2,
        selected_soundboard_uuid: Some("board-before".to_owned()),
        latest_log_viewed: 3,
        show_sound_drag_tutorial: true,
        sounds_location: PathBuf::from("sounds-before"),
        ptt_keys: vec![17, 42],
        process_keys_on_release: true,
        quick_action_keys: BTreeMap::from([(ActionName::StopSounds, vec![7])]),
        quick_action_states: BTreeMap::from([(ActionName::ToggleKeybinds, true)]),
        locale: Locale::Ru,
        theme: Theme::Light,
        zoom_factor: 1.5,
        updates: UpdateSettings {
            startup_check_enabled: false,
            periodic_check_enabled: true,
            check_interval_days: 3,
        },
    };
    // Every field named: a field the settings gain that this literal misses is a compile
    // error here, and the field goes into `undo_change` with it.
    let after = SettingsData {
        close_action: CloseAction::Tray,
        minimize_to_taskbar: true,
        start_on_windows_login: false,
        start_minimized_to_tray: false,
        main_device: "main-after".to_owned(),
        secondary_device: "secondary-after".to_owned(),
        main_device_volume: 0.75,
        secondary_device_volume: 0.125,
        selected_soundboard: 0,
        selected_soundboard_uuid: Some("board-after".to_owned()),
        latest_log_viewed: 4,
        show_sound_drag_tutorial: false,
        sounds_location: PathBuf::from("sounds-after"),
        ptt_keys: vec![1],
        process_keys_on_release: false,
        quick_action_keys: BTreeMap::from([(ActionName::PlayRandomSound, vec![9])]),
        quick_action_states: BTreeMap::from([(ActionName::ToggleKeybinds, false)]),
        locale: Locale::En,
        theme: Theme::Dark,
        zoom_factor: 2.5,
        updates: UpdateSettings {
            startup_check_enabled: true,
            periodic_check_enabled: false,
            check_interval_days: 7,
        },
    };

    let before_json = serde_json::to_value(&before).unwrap();
    let after_json = serde_json::to_value(&after).unwrap();
    // The change moved every key the settings serialize: one that stood still would be left
    // by the undo, and the test would not see it missed.
    for (key, value) in before_json.as_object().unwrap() {
        assert_ne!(
            after_json.get(key),
            Some(value),
            "the change did not move {key}"
        );
    }

    // What the change moved goes back: the settings that come out of the undo are the ones
    // that went into the change, every key of them.
    let rolled = {
        let mut settings = after.clone();
        undo_change(&mut settings, &before, &after);
        settings
    };
    let rolled_json = serde_json::to_value(&rolled).unwrap();
    assert_eq!(
        rolled_json.as_object().unwrap().keys().collect::<Vec<_>>(),
        before_json.as_object().unwrap().keys().collect::<Vec<_>>(),
        "the undo left a key of the settings behind"
    );
    assert_eq!(rolled_json, before_json);
}

#[test]
fn a_toggle_flipped_by_a_hotkey_reaches_the_window_and_the_tray() {
    let mut h = Harness::new();
    h.ui.take();

    // What the bridge of the hotkeys does, on the thread of the hook.
    h.app.change_settings(true, |settings| {
        settings
            .quick_action_states
            .insert(ActionName::ToggleKeybinds, false);
    });
    h.app.send(Message::Event(Box::new(toggle_event(
        ActionName::ToggleKeybinds,
        false,
    ))));
    h.settle();

    assert!(!h.app.settings().action_is_on(ActionName::ToggleKeybinds));
    // The settings were saved before the toggle was raised, and are told once the core
    // has read them: the toggle is heard first.
    assert_eq!(h.ui.names(), ["keybindsStateChanged", "settingsChanged"]);
    // The tray is told twice, with the hotkeys off.
    assert_eq!(h.ui.tray_refreshes(), [false, false]);
}

// =====================================================================================
// The core thread
// =====================================================================================

#[test]
fn what_other_threads_post_is_run_on_the_core() {
    let mut h = Harness::new();
    h.ui.take();

    h.app
        .post(|core| core.add_soundboard(new_soundboard("Posted")).unwrap());
    h.settle();

    assert_eq!(h.core.soundboards.len(), 2);
    assert_eq!(h.core.soundboards[1].base.name, "Posted");
    assert_eq!(h.ui.names(), ["soundboardAdded"]);
}

#[test]
fn a_window_made_again_is_told_what_plays() {
    let mut h = Harness::new();

    h.run(|core| core.play("a", false));

    let content = h.run(|core| core.initial_content(Vec::new()));
    assert_eq!(content.playing_instances.len(), 1);
    assert_eq!(content.playing_instances[0].uuid, "a");
    let instance_id = InstanceId(content.playing_instances[0].instance_id.clone());

    // The copy ends: the next window is not told of it.
    h.app.send(Message::Event(Box::new(AppEvent::Playback(
        PlaybackEvent::Ended {
            instance_id: instance_id.clone(),
        },
    ))));
    h.settle();

    assert!(h
        .run(|core| core.initial_content(Vec::new()))
        .playing_instances
        .is_empty());
    assert!(h.ui.names().contains(&"stop".to_owned()));

    // And a sound stopped by hand is not listed either.
    h.run(|core| core.play("b", false));
    assert_eq!(
        h.run(|core| core.initial_content(Vec::new()))
            .playing_instances
            .len(),
        1
    );
    h.run(|core| core.stop("b"));
    assert!(h
        .run(|core| core.initial_content(Vec::new()))
        .playing_instances
        .is_empty());
    let _ = instance_id;
}

#[test]
fn the_snapshot_names_the_soundboard_its_items_are_of() {
    let boards = vec![
        board("one", vec![sound("a")]),
        board("two", vec![sound("b")]),
    ];
    let mut h = Harness::with(boards);

    // The first one, as the settings select it.
    let content = h.run(|core| core.initial_content(Vec::new()));
    assert_eq!(content.current_soundboard_uuid.as_deref(), Some("one"));
    assert_eq!(content.initial_playables[0].data.uuid(), "a");

    // Changed from elsewhere: the snapshot follows, items and name together.
    h.run(|core| core.set_current_soundboard("two").unwrap());
    let content = h.run(|core| core.initial_content(Vec::new()));
    assert_eq!(content.current_soundboard_uuid.as_deref(), Some("two"));
    assert_eq!(content.initial_playables[0].data.uuid(), "b");
}

#[test]
fn the_exit_commits_what_plays_writes_it_down_stops_and_lets_the_keys_go() {
    let boards = vec![board(
        "board",
        vec![group("g", GroupMode::Shuffle, vec![sound("c"), sound("d")])],
    )];
    let mut h = Harness::with(boards);

    h.run(|core| core.play("g", false));

    // A copy plays, and the push to talk keys are held for it.
    assert!(h
        .log
        .lines()
        .iter()
        .any(|line| line.starts_with("audio.play_batch 1 copy")));
    assert!(h.log.lines().contains(&"input.hold_ptt [42]".to_owned()));
    assert_eq!(
        h.run(|core| core.initial_content(Vec::new()))
            .playing_instances
            .len(),
        1
    );

    // The launch is not over, so nothing of it is on disk yet.
    let before = h.storage.load_playback_state().unwrap();
    assert!(before
        .groups
        .get("g")
        .is_none_or(|progress| progress.shuffle_index == 0));

    h.log.clear();
    h.core.shutdown();

    // When the first sound is stopped, the launch is already written down: it counts, though
    // it never ended. Then the keys are let go, and the hook is stopped last.
    let lines = h.log.lines();
    let first_stop = lines
        .iter()
        .position(|line| line.starts_with("audio.stop_all"))
        .unwrap_or_else(|| panic!("nothing was stopped: {lines:?}"));
    assert!(lines[first_stop].contains("\"g@1\""), "{lines:?}");
    let release = lines
        .iter()
        .position(|line| line == "input.release_ptt ptt-handle")
        .unwrap_or_else(|| panic!("the keys stayed down: {lines:?}"));
    assert!(first_stop < release, "{lines:?}");
    assert_eq!(lines.last().unwrap(), "control.stop");
    assert_eq!(
        h.storage.load_playback_state().unwrap().groups["g"].shuffle_index,
        1
    );
}

// =====================================================================================
// The profile
// =====================================================================================

#[test]
fn a_damaged_file_costs_what_it_held_and_is_left_with_a_copy_next_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path());
    std::fs::create_dir_all(storage.dir()).unwrap();
    std::fs::write(storage.settings_path(), b"{ not json").unwrap();

    let profile = load_profile(&storage);

    assert_eq!(profile.problems.len(), 1);
    let problem = &profile.problems[0];
    assert_eq!(problem.file, storage.settings_path());
    let ProblemKind::Unreadable {
        backup: Some(backup),
    } = &problem.kind
    else {
        panic!("the file was not backed up: {:?}", problem.kind);
    };
    assert_eq!(backup.file_name().unwrap(), "settings.json.corrupt-1.bak");
    assert_eq!(std::fs::read(backup).unwrap(), b"{ not json");
    assert_eq!(
        std::fs::read(storage.settings_path()).unwrap(),
        b"{ not json"
    );

    // The application starts with what a new profile has.
    assert_eq!(profile.settings.main_device_volume, 1.0);
    assert_eq!(profile.soundboards.len(), 1);
    assert_eq!(profile.soundboards[0].base.name, "Default");
}

#[test]
fn a_problem_is_told_in_the_language_with_what_became_of_the_file() {
    let file = PathBuf::from("C:/profile/Soundboards.json");
    let mut problem = Problem {
        file: file.clone(),
        error: "unexpected token".to_owned(),
        kind: ProblemKind::Unreadable {
            backup: Some(PathBuf::from("C:/profile/Soundboards.json.corrupt-1.bak")),
        },
    };

    let english = crate::problem_text(&problem, Locale::En);
    assert!(english.contains("could not read"), "{english}");
    assert!(english.contains(&file.display().to_string()));
    assert!(english.contains("unexpected token"));
    assert!(english.contains("A copy of it is saved as"), "{english}");

    let russian = crate::problem_text(&problem, Locale::Ru);
    assert!(russian.contains("не удалось прочитать"), "{russian}");
    assert!(russian.contains("Его копия сохранена как"), "{russian}");

    // What could not be written back is tried again: there is no copy to tell of.
    problem.kind = ProblemKind::Unwritten;
    let english = crate::problem_text(&problem, Locale::En);
    assert!(
        english.contains("tried again on the next start"),
        "{english}"
    );
    assert!(!english.contains("copy of it"));
    assert!(crate::problem_text(&problem, Locale::Ru).contains("при следующем запуске"));
}

#[test]
fn a_profile_of_the_fork_is_copied_once_before_the_migration_sees_it() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path());
    std::fs::create_dir_all(storage.dir()).unwrap();
    std::fs::write(storage.settings_path(), b"{}").unwrap();
    // A soundboard of the fork, without the uuids the migration assigns.
    let legacy = br#"{"soundboards":[{"name":"Old","sounds":[]}]}"#;
    std::fs::write(storage.soundboards_path(), legacy).unwrap();
    // A profile the fork was playing: the progress of a group is there.
    let playback_state = br#"{"groups":{"a-group":{"mode":"sequential"}}}"#;
    std::fs::write(storage.playback_state_path(), playback_state).unwrap();
    let settings_bak = storage
        .settings_path()
        .with_file_name("settings.json.pre-migration.bak");
    let soundboards_bak = storage
        .soundboards_path()
        .with_file_name("soundboards.json.pre-migration.bak");
    let playback_state_bak = storage
        .playback_state_path()
        .with_file_name("playbackState.json.pre-migration.bak");
    let marker = storage.soundboards_path().with_file_name(".rust-migrated");

    let profile = load_profile(&storage);

    // The migration ran, and the copies are of what the fork left.
    assert!(
        matches!(&profile.problems[..], []),
        "{:?}",
        profile.problems
    );
    assert_ne!(std::fs::read(storage.soundboards_path()).unwrap(), legacy);
    assert_eq!(std::fs::read(&settings_bak).unwrap(), b"{}");
    assert_eq!(std::fs::read(&soundboards_bak).unwrap(), legacy);
    assert_eq!(std::fs::read(&playback_state_bak).unwrap(), playback_state);
    assert!(marker.exists());

    // The next start, with the files changed meanwhile: the copies stay as made.
    std::fs::write(&settings_bak, b"first copy").unwrap();
    std::fs::write(storage.playback_state_path(), b"{}").unwrap();
    std::fs::remove_file(&playback_state_bak).unwrap();
    load_profile(&storage);
    assert_eq!(std::fs::read(&settings_bak).unwrap(), b"first copy");
    assert_eq!(std::fs::read(&soundboards_bak).unwrap(), legacy);
    assert!(!playback_state_bak.exists());

    // A profile without any file has nothing to copy; the marker is put down all the same.
    let fresh = Storage::new(dir.path().join("fresh"));
    std::fs::create_dir_all(fresh.dir()).unwrap();
    load_profile(&fresh);
    assert!(!fresh.dir().join("settings.json.pre-migration.bak").exists());
    assert!(fresh
        .soundboards_path()
        .with_file_name(".rust-migrated")
        .exists());
}

#[test]
fn a_backup_that_cannot_be_made_keeps_the_profile_as_it_is_until_it_can() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path());
    std::fs::create_dir_all(storage.dir()).unwrap();
    std::fs::write(storage.settings_path(), b"{}").unwrap();
    // A soundboard of the fork, without the uuids the migration assigns.
    let legacy = br#"{"soundboards":[{"name":"Old","sounds":[]}]}"#;
    std::fs::write(storage.soundboards_path(), legacy).unwrap();
    std::fs::write(storage.playback_state_path(), b"{}").unwrap();
    let soundboards_bak = storage
        .soundboards_path()
        .with_file_name("soundboards.json.pre-migration.bak");
    let marker = storage.soundboards_path().with_file_name(".rust-migrated");
    // In the way of the copy: a folder of that name.
    std::fs::create_dir(&soundboards_bak).unwrap();

    let profile = load_profile(&storage);

    assert_eq!(
        std::fs::read(storage.soundboards_path()).unwrap(),
        legacy,
        "the migration is not written over an unbacked-up file"
    );
    assert!(!marker.exists());
    assert!(profile.backup_blocked);
    assert!(
        matches!(
            &profile.problems[..],
            [Problem {
                file,
                kind: ProblemKind::BackupFailed { backup },
                ..
            }] if file == &storage.soundboards_path() && backup == &soundboards_bak
        ),
        "{:?}",
        profile.problems
    );
    // The soundboards are usable all the same, with the uuids the migration gave them.
    assert_eq!(profile.soundboards[0].base.name, "Old");
    assert!(!profile.soundboards[0].base.uuid.is_empty());

    // The path is cleared: the next start copies, migrates, and saves again.
    std::fs::remove_dir(&soundboards_bak).unwrap();
    let profile = load_profile(&storage);

    assert!(soundboards_bak.is_file());
    assert_eq!(std::fs::read(&soundboards_bak).unwrap(), legacy);
    assert_ne!(std::fs::read(storage.soundboards_path()).unwrap(), legacy);
    assert!(marker.exists());
    assert!(
        matches!(&profile.problems[..], []),
        "{:?}",
        profile.problems
    );
    assert!(!profile.backup_blocked);
}

#[test]
fn a_backup_that_differs_from_the_file_is_kept_and_the_copy_is_made_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path());
    std::fs::create_dir_all(storage.dir()).unwrap();
    std::fs::write(storage.settings_path(), b"{}").unwrap();
    let legacy = br#"{"soundboards":[{"name":"Old","sounds":[]}]}"#;
    std::fs::write(storage.soundboards_path(), legacy).unwrap();
    std::fs::write(storage.playback_state_path(), b"{}").unwrap();
    let soundboards_bak = storage
        .soundboards_path()
        .with_file_name("soundboards.json.pre-migration.bak");
    let numbered_bak = storage
        .soundboards_path()
        .with_file_name("soundboards.json.pre-migration-1.bak");
    let marker = storage.soundboards_path().with_file_name(".rust-migrated");
    // As long as the file, but not what the file holds: what an interrupted copy left.
    let zeros = vec![0u8; legacy.len()];
    std::fs::write(&soundboards_bak, &zeros).unwrap();

    let profile = load_profile(&storage);

    assert!(!profile.backup_blocked);
    assert!(
        matches!(&profile.problems[..], []),
        "{:?}",
        profile.problems
    );
    assert_eq!(std::fs::read(&soundboards_bak).unwrap(), zeros);
    assert_eq!(std::fs::read(&numbered_bak).unwrap(), legacy);
    assert_ne!(std::fs::read(storage.soundboards_path()).unwrap(), legacy);
    assert!(marker.exists());

    // The next start changes none of the copies.
    load_profile(&storage);
    assert_eq!(std::fs::read(&soundboards_bak).unwrap(), zeros);
    assert_eq!(std::fs::read(&numbered_bak).unwrap(), legacy);
    assert!(!storage
        .soundboards_path()
        .with_file_name("soundboards.json.pre-migration-2.bak")
        .exists());
}

#[test]
fn a_backup_that_holds_what_the_file_holds_is_taken_for_the_copy() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path());
    std::fs::create_dir_all(storage.dir()).unwrap();
    std::fs::write(storage.settings_path(), b"{}").unwrap();
    let legacy = br#"{"soundboards":[{"name":"Old","sounds":[]}]}"#;
    std::fs::write(storage.soundboards_path(), legacy).unwrap();
    std::fs::write(storage.playback_state_path(), b"{}").unwrap();
    let soundboards_bak = storage
        .soundboards_path()
        .with_file_name("soundboards.json.pre-migration.bak");
    let marker = storage.soundboards_path().with_file_name(".rust-migrated");
    std::fs::write(&soundboards_bak, legacy).unwrap();

    let profile = load_profile(&storage);

    assert!(!profile.backup_blocked);
    assert!(
        matches!(&profile.problems[..], []),
        "{:?}",
        profile.problems
    );
    assert_eq!(std::fs::read(&soundboards_bak).unwrap(), legacy);
    assert!(!storage
        .soundboards_path()
        .with_file_name("soundboards.json.pre-migration-1.bak")
        .exists());
    assert_ne!(std::fs::read(storage.soundboards_path()).unwrap(), legacy);
    assert!(marker.exists());
}

#[test]
fn devices_of_the_settings_that_are_not_on_the_machine_are_one_problem() {
    let settings_path = PathBuf::from("C:/profile/Settings.json");
    let devices = vec![
        AudioDeviceInfo {
            id: "0a0b.0c0d".to_owned(),
            name: "Speakers".to_owned(),
            is_default: true,
        },
        AudioDeviceInfo {
            id: "0.0.1".to_owned(),
            name: "Helmets".to_owned(),
            is_default: false,
        },
    ];
    let mut settings = SettingsData::default();
    assert!(check_audio_devices(&settings_path, &settings, &devices).is_none());

    // The hex ids of an Electron profile match no device of the Rust port.
    settings.main_device = "8f3ca1b2c4d6e8f0a1b2c4d6e8f0a1b2".to_owned();
    settings.secondary_device = "a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6".to_owned();
    let problem = check_audio_devices(&settings_path, &settings, &devices).unwrap();
    assert_eq!(problem.file, settings_path);
    assert_eq!(
        problem.kind,
        ProblemKind::AudioDevicesUnmatched {
            missing_main: true,
            missing_secondary: true,
        }
    );
    assert!(problem.error.contains(&settings.main_device));
    assert!(problem.error.contains(&settings.secondary_device));

    let english = crate::problem_text(&problem, Locale::En);
    assert!(english.contains("main and the secondary"), "{english}");
    assert!(english.contains("system default"), "{english}");
    assert!(english.contains("secondary output is skipped"), "{english}");
    assert!(english.contains("in Settings"), "{english}");
    assert!(
        !english.contains(&settings_path.display().to_string()),
        "{english}"
    );

    let russian = crate::problem_text(&problem, Locale::Ru);
    assert!(russian.contains("основное и второе"), "{russian}");
    assert!(russian.contains("системный по умолчанию"), "{russian}");
    assert!(russian.contains("в настройках"), "{russian}");

    // Only the secondary one is gone: the main one is not said to fall back.
    settings.main_device = "0.0.1".to_owned();
    let problem = check_audio_devices(&settings_path, &settings, &devices).unwrap();
    assert_eq!(
        problem.kind,
        ProblemKind::AudioDevicesUnmatched {
            missing_main: false,
            missing_secondary: true,
        }
    );
    let english = crate::problem_text(&problem, Locale::En);
    assert!(english.contains("the secondary one"), "{english}");
    assert!(!english.contains("system default"), "{english}");
    let russian = crate::problem_text(&problem, Locale::Ru);
    assert!(russian.contains("второе"), "{russian}");
    assert!(!russian.contains("системный по умолчанию"), "{russian}");

    // Only the main one is gone.
    settings.main_device = "8f3ca1b2c4d6e8f0a1b2c4d6e8f0a1b2".to_owned();
    settings.secondary_device = String::new();
    let problem = check_audio_devices(&settings_path, &settings, &devices).unwrap();
    assert_eq!(
        problem.kind,
        ProblemKind::AudioDevicesUnmatched {
            missing_main: true,
            missing_secondary: false,
        }
    );
    let russian = crate::problem_text(&problem, Locale::Ru);
    assert!(russian.contains("основное"), "{russian}");
    assert!(!russian.contains("Второй вывод"), "{russian}");

    // `default` is every machine's.
    settings.main_device = "default".to_owned();
    assert!(check_audio_devices(&settings_path, &settings, &devices).is_none());
}

#[test]
fn a_command_error_is_the_envelope_of_the_window() {
    let not_found = CommandError::from(CoreError::NotFound("playable x".to_owned()));
    assert_eq!(not_found.code, error_code::LIBRARY_NOT_FOUND);
    assert!(!not_found.retryable);

    let other = CommandError::from(CoreError::Io(std::io::Error::other("disk full")));
    assert_eq!(other.code, error_code::IPC_UNKNOWN);
}

// Append as a child of src-tauri/src/tests.rs in an isolated checkout.
#[cfg(windows)]
mod mechanism_regression {
    use super::*;
    use std::fs;

    fn blocked() -> Harness {
        let h = Harness::backup_blocked(vec![
            board("one", vec![sound("z"), sound("a")]),
            board("two", vec![]),
        ]);
        h.storage.save_soundboards(&h.core.soundboards).unwrap();
        h.storage.save_settings(&h.core.settings()).unwrap();
        h.ui.take();
        h
    }

    #[test]
    fn blocked_import_preserves_source() {
        let mut h = blocked();
        let sounds = files(&h.dir.path().join("incoming"), &["transit"]);
        let path = sounds[0].path.clone();
        assert_rejected(&mut h, "blocked import", |c| {
            c.add_sounds(sounds, Some("one".into()), true, None).is_ok()
        });
        assert!(path.is_file());
    }
    #[test]
    fn blocked_empty_group() {
        assert_rejected(&mut blocked(), "blocked create", |c| {
            c.create_empty_group("one", "New", None).is_ok()
        });
    }
    #[test]
    fn blocked_sort() {
        assert_rejected(&mut blocked(), "blocked sort", |c| {
            c.sort_soundboard("one").is_ok()
        });
    }
    #[test]
    fn blocked_delete() {
        assert_rejected(&mut blocked(), "blocked delete", |c| {
            c.delete_playable("a").is_ok()
        });
    }
    #[test]
    fn blocked_explicit_settings_save() {
        let mut h = blocked();
        let old = h.core.settings().ptt_keys;
        let answer =
            h.run(|c| c.save_settings(json!({"pttKeys":[59]}).as_object().unwrap().clone()));
        assert!(
            answer.is_err()
                && h.core.settings().ptt_keys == old
                && h.storage.load_settings().unwrap().ptt_keys == old
        );
    }

    #[test]
    fn concurrent_toggles_preserve_other_key() {
        let mut h = fixture();
        let lock = hold_without_delete(&h.storage.settings_path());
        let app = Arc::clone(&h.app);
        let old = h
            .app
            .settings()
            .action_is_on(ActionName::ToggleSoundLooping);
        h.core.before_settings_save = Some(Box::new(move || {
            app.change_settings(true, |s| {
                s.quick_action_states
                    .insert(ActionName::ToggleSoundLooping, !old);
            });
        }));
        let answer = h.run(|c| {
            c.set_settings(true, |s| {
                let on = s.action_is_on(ActionName::ToggleKeybinds);
                s.quick_action_states
                    .insert(ActionName::ToggleKeybinds, !on);
            })
        });
        drop(lock);
        assert!(answer.is_err());
        assert_ne!(
            h.app
                .settings()
                .action_is_on(ActionName::ToggleSoundLooping),
            old
        );
    }

    #[test]
    fn repeated_import_message_has_unique_uuids() {
        let mut h = fixture();
        let input = files(&h.dir.path().join("incoming"), &["duplicate"]);
        for _ in 0..2 {
            let _ = h.run(|c| c.add_sounds(input.clone(), Some("one".into()), false, None));
        }
        let count = names_of(&h.core.soundboards[0].children)
            .iter()
            .filter(|id| **id == "duplicate")
            .count();
        assert_eq!(count, 1, "same source UUID sent twice");
    }

    #[test]
    fn unrelated_change_does_not_confirm_a_failed_sort() {
        let mut h = fixture();
        let lock = hold_without_delete(&h.storage.soundboards_path());
        assert!(h.run(|c| c.sort_soundboard("one")).is_err());
        drop(lock);
        h.run(|c| c.add_soundboard(board("extra", vec![]))).unwrap();
        let restored = h.storage.load_soundboards().unwrap();
        assert_eq!(names_of(&restored.soundboards[0].children), ["z", "a", "g"]);
    }

    #[test]
    fn group_with_earlier_sibling_of_parent_is_atomic() {
        let mut h = fixture();
        let before = h.core.soundboards.clone();
        let answer = h.run(|c| c.create_group("child", "a", false));
        if answer.is_err() {
            assert_eq!(before, h.core.soundboards);
        } else {
            assert!(h.core.get_playable("child").is_some() && h.core.get_playable("a").is_some());
            assert_eq!(
                h.core.soundboards,
                h.storage.load_soundboards().unwrap().soundboards
            );
        }
    }

    #[test]
    fn linked_folder_change_does_not_lose_durable_node_on_invalid_input() {
        let mut h = fixture();
        let mut linked = board("linked", vec![]);
        let folder = h.dir.path().join("linked");
        fs::create_dir_all(&folder).unwrap();
        linked.linked_folder = Some(folder);
        h.run(|c| c.add_soundboard(linked)).unwrap();
        h.ui.take();
        assert_rejected(&mut h, "move to linked", |c| {
            c.copy_or_move_playable("a", Some("linked".into()), true, 0)
                .is_ok()
        });
    }

    fn fixture() -> Harness {
        let h = Harness::with(vec![
            board(
                "one",
                vec![
                    sound("z"),
                    sound("a"),
                    group(
                        "g",
                        GroupMode::Sequence,
                        vec![sound("child"), group("inner", GroupMode::Sequence, vec![])],
                    ),
                ],
            ),
            board("two", vec![]),
            board("three", vec![]),
        ]);
        h.storage.save_soundboards(&h.core.soundboards).unwrap();
        h.storage.save_settings(&h.core.settings()).unwrap();
        h.ui.take();
        h
    }

    fn assert_rejected(h: &mut Harness, name: &str, op: impl FnOnce(&mut Core) -> bool) {
        let before = h.core.soundboards.clone();
        let selection = h.core.current_soundboard().unwrap().base.uuid.clone();
        let file = h.storage.soundboards_path();
        let bytes = fs::read(&file).unwrap();
        let ok = h.run(op);
        let events = h.ui.names();
        let unchanged = h.core.soundboards == before;
        let disk_ok = fs::read(&file).unwrap() == bytes;
        let selected = h.core.current_soundboard().map(|b| b.base.uuid.clone());
        assert!(!ok && unchanged && disk_ok && events.is_empty() && selected.as_ref()==Some(&selection),
            "{name}: ok={ok} memory_unchanged={unchanged} disk_unchanged={disk_ok} ui={events:?} selected={selected:?}");
    }
    macro_rules! locked {
        ($name:ident, $op:expr) => {
            #[test]
            fn $name() {
                let mut h = fixture();
                let _lock = hold_without_delete(&h.storage.soundboards_path());
                assert_rejected(&mut h, stringify!($name), $op);
            }
        };
    }
    locked!(locked_create_empty, |c| c
        .create_empty_group("one", "New", None)
        .is_ok());
    locked!(locked_sort, |c| c.sort_soundboard("one").is_ok());
    locked!(locked_delete, |c| c.delete_playable("a").is_ok());
    locked!(locked_group, |c| c.create_group("a", "z", false).is_ok());
    locked!(locked_ungroup, |c| c.ungroup_group("g").is_ok());
    locked!(locked_copy, |c| c
        .copy_or_move_playable("z", Some("g".into()), false, 0)
        .is_ok());
    locked!(locked_move, |c| c
        .copy_or_move_playable("z", Some("g".into()), true, 0)
        .is_ok());
    locked!(locked_add_board, |c| c
        .add_soundboard(board("new", vec![]))
        .is_ok());
    locked!(locked_delete_board, |c| c
        .delete_soundboard("three")
        .is_ok());
    locked!(locked_move_board, |c| c.move_soundboard("three", 0).is_ok());
    locked!(locked_edit, |c| {
        let mut item = sound("a");
        if let PlayableNode::Sound(s) = &mut item {
            s.base.keys = vec![59];
        }
        c.edit_playable(&item).is_ok()
    });
    #[test]
    fn reject_wrong_node_kind() {
        assert_rejected(&mut fixture(), "ungroup sound", |c| {
            c.ungroup_group("a").is_ok()
        });
    }
    #[test]
    fn reject_move_into_self() {
        assert_rejected(&mut fixture(), "self", |c| {
            c.copy_or_move_playable("g", Some("g".into()), true, 0)
                .is_ok()
        });
    }
    #[test]
    fn reject_move_into_descendant() {
        assert_rejected(&mut fixture(), "descendant", |c| {
            c.copy_or_move_playable("g", Some("inner".into()), true, 0)
                .is_ok()
        });
    }
    #[test]
    fn reject_group_with_ancestor() {
        assert_rejected(&mut fixture(), "ancestor", |c| {
            c.create_group("child", "g", false).is_ok()
        });
    }
    #[test]
    fn rejected_change_cannot_leak_into_later_save() {
        let mut h = fixture();
        assert!(h.run(|c| c.ungroup_group("a")).is_err());
        h.run(|c| c.add_soundboard(board("extra", vec![]))).unwrap();
        let restored = h.storage.load_soundboards().unwrap();
        assert!(names_of(&restored.soundboards[0].children).contains(&"a"));
    }
    #[test]
    fn selected_identity_after_deleting_preceding_board() {
        let mut h = fixture();
        h.run(|c| c.set_current_soundboard("two")).unwrap();
        h.run(|c| c.delete_soundboard("one")).unwrap();
        let saved = h.storage.load_soundboards().unwrap();
        let idx = h.storage.load_settings().unwrap().selected_soundboard;
        let active = h.core.current_soundboard().unwrap().base.uuid.as_str();
        assert_eq!(
            (active, saved.soundboards[idx].base.uuid.as_str()),
            ("two", "two")
        );
    }
    #[test]
    fn reorder_second_file_failure_is_not_silent() {
        let mut h = fixture();
        let _lock = hold_without_delete(&h.storage.settings_path());
        let res = h.run(|c| c.move_soundboard("three", 0));
        let saved = h.storage.load_soundboards().unwrap();
        let idx = h.storage.load_settings().unwrap().selected_soundboard;
        assert!(
            res.is_err()
                || saved.soundboards[idx].base.uuid
                    == h.core.current_soundboard().unwrap().base.uuid,
            "success despite different active boards in memory and on restart"
        );
    }
    #[test]
    fn group_retry_does_not_duplicate() {
        let mut h = fixture();
        let lock = hold_without_delete(&h.storage.soundboards_path());
        assert!(h
            .run(|c| c.create_empty_group("one", "Retry", None))
            .is_err());
        drop(lock);
        h.run(|c| c.create_empty_group("one", "Retry", None))
            .unwrap();
        let saved = h.storage.load_soundboards().unwrap();
        assert_eq!(
            saved.soundboards[0]
                .children
                .iter()
                .filter(|n| n.base().name == "Retry")
                .count(),
            1
        );
    }
    #[test]
    fn import_retries_only_persistence() {
        let mut h = fixture();
        let incoming = files(&h.dir.path().join("incoming"), &["newfile"]);
        let lock = hold_without_delete(&h.storage.soundboards_path());
        let res = h
            .run(|c| c.add_sounds(incoming, Some("one".into()), true, None))
            .unwrap();
        assert!(matches!(res, AddSoundsResult::SaveFailed { .. }));
        drop(lock);
        h.run(|c| c.save_soundboards()).unwrap();
        let saved = h.storage.load_soundboards().unwrap();
        assert_eq!(
            saved.soundboards[0]
                .children
                .iter()
                .filter(|n| n.base().name == "newfile")
                .count(),
            1
        );
    }
    #[test]
    fn retry_after_invalid_backup_path() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path());
        fs::create_dir_all(storage.dir()).unwrap();
        let source = storage.soundboards_path();
        let data = br#"{"soundboards":[{"name":"Old","sounds":[]}]}"#;
        fs::write(&source, data).unwrap();
        let bak = source.with_file_name("soundboards.json.pre-migration.bak");
        fs::create_dir(&bak).unwrap();
        let p = load_profile(&storage);
        assert!(p.backup_blocked && !storage.dir().join(".rust-migrated").exists());
        assert_eq!(fs::read(&source).unwrap(), data);
        fs::rename(&bak, storage.dir().join("conflict")).unwrap();
        assert!(!load_profile(&storage).backup_blocked);
        assert_eq!(fs::read(&bak).unwrap(), data);
    }
    #[test]
    fn wrong_backup_same_length() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path());
        fs::create_dir_all(storage.dir()).unwrap();
        let source = storage.soundboards_path();
        let data = br#"{"soundboards":[{"name":"Old","sounds":[]}]}"#;
        fs::write(&source, data).unwrap();
        let bak = source.with_file_name("soundboards.json.pre-migration.bak");
        fs::write(&bak, vec![0; data.len()]).unwrap();
        let p = load_profile(&storage);
        let protected = fs::read_dir(storage.dir())
            .unwrap()
            .flatten()
            .any(|e| e.path() != source && fs::read(e.path()).is_ok_and(|bytes| bytes == data));
        assert!(
            protected
                || (p.backup_blocked
                    && fs::read(&source).unwrap() == data
                    && !storage.dir().join(".rust-migrated").exists())
        );
    }
    #[test]
    fn interrupted_import_has_recovery_path() {
        let h = fixture();
        let incoming = files(&h.dir.path().join("incoming"), &["transit"]);
        let location = h.core.prepare_add_sounds(Some("one")).unwrap();
        let _pending = crate::commands::library::import_files(incoming, &location, true);
        // Model termination after file work and before commit. Only durable state counts.
        let restored = load_profile(&h.storage);
        let present = restored
            .soundboards
            .iter()
            .any(|b| b.children.iter().any(|n| n.base().name == "transit"));
        assert!(
            present || h.dir.path().join("incoming/transit.mp3").is_file(),
            "neither source nor a recovered library entry after restart; moved file exists={}",
            location.join("transit.mp3").is_file()
        );
    }
}

// =====================================================================================
// Removing the originals of an import, once it is saved
// =====================================================================================

/// The import of one file, with the staged import in hand: the test commits it, so that it can
/// change the files in between, the way another program would.
#[cfg(windows)]
mod source_cleanup {

    use super::*;
    use crate::commands::library::{import_files, Imported, SourceCleanupFailure};
    use ms_library::importer;
    use std::fs;

    struct Staged {
        core: Harness,
        staged: Imported,
        source: PathBuf,
        destination: PathBuf,
    }

    fn stage(name: &str) -> Staged {
        let core = Harness::new();
        let sounds = files(&core.dir.path().join("incoming"), &[name]);
        let source = sounds[0].path.clone();
        let location = core.core.prepare_add_sounds(Some("board")).unwrap();
        let staged = import_files(sounds, &location, true);
        assert_eq!(staged.pending_deletes.len(), 1, "one original waits");
        assert_eq!(staged.pending_deletes[0].sound_uuid, name);
        let destination = staged.pending_deletes[0].destination.clone();
        Staged {
            core,
            staged,
            source,
            destination,
        }
    }

    fn commit(staged: Staged) -> (Harness, AddSoundsResult) {
        let Staged {
            mut core, staged, ..
        } = staged;
        let result = core.run(|c| c.commit_add_sounds(staged, Some("board".into()), None));
        (core, result.unwrap())
    }

    fn failures_of(result: &AddSoundsResult) -> &[SourceCleanupFailure] {
        let AddSoundsResult::Saved {
            cleanup_failures, ..
        } = result
        else {
            panic!("the library was saved: {result:?}")
        };
        cleanup_failures
    }

    /// An import whose first save failed, and whose file work was done: the original waits.
    fn unsaved() -> (Harness, PathBuf, std::fs::File) {
        let mut h = Harness::new();
        h.storage.save_soundboards(&h.core.soundboards).unwrap();
        let lock = hold_without_delete(&h.storage.soundboards_path());
        let sounds = files(&h.dir.path().join("incoming"), &["check"]);
        let src = sounds[0].path.clone();
        let answer = h
            .run(|c| c.add_sounds(sounds, Some("board".into()), true, None))
            .unwrap();
        assert!(matches!(answer, AddSoundsResult::SaveFailed { .. }));
        (h, src, lock)
    }

    #[test]
    fn a_saved_import_removes_its_original_through_the_hard_link() {
        let staged = stage("check");
        assert!(
            staged.staged.pending_deletes[0].was_hardlinked,
            "the file stays on its volume: a hard link"
        );
        let (h, result) = commit(staged);

        assert!(failures_of(&result).is_empty(), "{result:?}");
        assert!(!h.dir.path().join("incoming/check.mp3").exists());
        let location = h.storage.sounds_location(&h.core.settings());
        assert_eq!(
            fs::read(location.join("check.mp3")).unwrap(),
            b"not really audio"
        );
        // On disk, not only in memory.
        let saved = h.storage.load_soundboards().unwrap().soundboards;
        let place = tree::find(&saved, "check").unwrap();
        assert_eq!(tree::node(&saved, &place).unwrap().base().name, "check");
    }

    /// The file came from another device: it was copied, so the two are two files with the
    /// same bytes. The staged import is rebuilt as a copy leaves it.
    fn make_copy(staged: &mut Staged, destination_contents: &[u8]) {
        let entry = &mut staged.staged.pending_deletes[0];
        fs::remove_file(&staged.destination).unwrap();
        fs::write(&staged.destination, destination_contents).unwrap();
        entry.was_hardlinked = false;
        entry.dest_identity =
            importer::FileIdentity::of(&fs::File::open(&staged.destination).unwrap()).ok();
        assert_ne!(
            entry.source_identity, entry.dest_identity,
            "a copy is another file"
        );
    }

    #[test]
    fn a_copied_import_removes_its_original_once_the_bytes_match() {
        let mut staged = stage("check");
        let contents = fs::read(&staged.source).unwrap();
        make_copy(&mut staged, &contents);

        let (h, result) = commit(staged);

        assert!(failures_of(&result).is_empty(), "{result:?}");
        assert!(!h.dir.path().join("incoming/check.mp3").exists());
    }

    #[test]
    fn a_copied_import_whose_copy_differs_keeps_its_original() {
        let mut staged = stage("check");
        make_copy(&mut staged, b"not really audio, but other bytes");

        let (h, result) = commit(staged);

        assert!(
            h.dir.path().join("incoming/check.mp3").is_file(),
            "{result:?}"
        );
        let failures = failures_of(&result);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].sound_uuid, "check");
        assert!(failures[0].source_path.ends_with("check.mp3"));
        assert_eq!(failures[0].reason, "source and destination contents differ");
    }

    #[test]
    fn replacement_at_destination_does_not_cost_original() {
        let staged = stage("check");
        let src = staged.source.clone();
        fs::remove_file(&staged.destination).unwrap();
        fs::write(&staged.destination, b"different contents").unwrap();
        let (h, result) = commit(staged);

        assert!(
            src.is_file(),
            "source gone after destination replacement: {result:?}"
        );
        assert_eq!(
            failures_of(&result)[0].reason,
            "destination file was replaced"
        );
        assert_eq!(h.core.soundboards[0].children.len(), 5, "the import stands");
    }

    #[test]
    fn same_size_same_timestamp_replacement_survives() {
        let staged = stage("check");
        let src = staged.source.clone();
        let meta = fs::metadata(&src).unwrap();
        fs::remove_file(&src).unwrap();
        fs::write(&src, vec![1u8; meta.len() as usize]).unwrap();
        fs::File::options()
            .write(true)
            .open(&src)
            .unwrap()
            .set_modified(meta.modified().unwrap())
            .unwrap();
        assert_eq!(
            fs::metadata(&src).unwrap().modified().unwrap(),
            meta.modified().unwrap()
        );
        let (h, result) = commit(staged);

        assert!(src.is_file(), "new source file gone: {result:?}");
        assert_eq!(
            failures_of(&result)[0].reason,
            "source file changed after import"
        );
        assert_eq!(fs::read(&src).unwrap(), vec![1u8; meta.len() as usize]);
        // The sound is in the library all the same: the file the import put there is intact.
        assert!(tree::find(&h.core.soundboards, "check").is_some());
    }

    #[test]
    fn retry_after_removing_import_does_not_delete_source() {
        let (mut h, src, lock) = unsaved();
        drop(lock);
        h.run(|c| c.delete_playable("check")).unwrap();
        h.run(|c| c.save_soundboards()).unwrap();
        assert!(
            src.is_file(),
            "retry removed source of an entry no longer in library"
        );
    }

    /// The same retry with the import still in the library: now the original goes.
    #[test]
    fn the_save_that_succeeds_afterwards_removes_the_originals_that_were_waiting() {
        let (mut h, src, lock) = unsaved();
        assert!(src.is_file(), "the original waits for the save");
        drop(lock);
        h.ui.take();

        h.run(|c| c.save_soundboards()).unwrap();

        assert!(
            !src.exists(),
            "the library holds the sound, so the original goes"
        );
        assert!(h.ui.names().is_empty(), "nothing to report");
    }

    /// A retry whose original is held by another program: the save stands, and the window
    /// hears which file stayed.
    #[test]
    fn an_original_that_cannot_be_removed_on_a_retry_is_reported() {
        let (mut h, src, lock) = unsaved();
        drop(lock);
        h.ui.take();
        // The original is open the way a media player has it, without delete sharing.
        let held = hold_without_delete(&src);

        h.run(|c| c.save_soundboards()).unwrap();

        assert!(src.is_file(), "a file another program holds stays");
        assert!(h.ui.names().contains(&"soundsAddFailed".to_owned()));
        assert!(tree::find(&h.core.soundboards, "check").is_some());
        drop(held);
    }

    #[test]
    fn shutdown_keeps_the_originals_of_an_import_that_still_cannot_be_saved() {
        let (mut h, src, lock) = unsaved();

        h.run(|c| c.shutdown());

        assert!(
            src.is_file(),
            "the import is not on disk, so its original is not the application's to remove"
        );
        drop(lock);
        let on_disk = h.storage.load_soundboards().unwrap().soundboards;
        assert!(
            tree::find(&on_disk, "check").is_none(),
            "Soundboards.json was not saved with the import"
        );
    }

    /// The file can be saved again by the time the application quits: the import makes it to
    /// the disk, and only then does its original go.
    #[test]
    fn shutdown_removes_the_originals_of_the_import_it_saves() {
        let (mut h, src, lock) = unsaved();
        drop(lock);

        h.run(|c| c.shutdown());

        assert!(!src.exists(), "the import was saved on the way out");
        let on_disk = h.storage.load_soundboards().unwrap().soundboards;
        assert!(tree::find(&on_disk, "check").is_some());
    }

    /// A batch of three moved files, two of which another program touched before the save:
    /// the batch is saved all the same, one original goes, and each that stayed is reported.
    #[test]
    fn a_batch_of_moved_files_reports_each_original_that_stayed() {
        let mut h = Harness::new();
        let sounds = files(
            &h.dir.path().join("incoming"),
            &["good", "swapped", "replaced"],
        );
        let paths: Vec<PathBuf> = sounds.iter().map(|sound| sound.path.clone()).collect();
        let location = h.core.prepare_add_sounds(Some("board")).unwrap();
        let staged = import_files(sounds, &location, true);

        // One original is replaced by a file of the same size and date, one imported file
        // by other contents.
        let meta = fs::metadata(&paths[1]).unwrap();
        fs::remove_file(&paths[1]).unwrap();
        fs::write(&paths[1], vec![2u8; meta.len() as usize]).unwrap();
        fs::File::options()
            .write(true)
            .open(&paths[1])
            .unwrap()
            .set_modified(meta.modified().unwrap())
            .unwrap();
        let destination = staged.pending_deletes[2].destination.clone();
        fs::remove_file(&destination).unwrap();
        fs::write(&destination, b"another program wrote this").unwrap();

        let result = h
            .run(|c| c.commit_add_sounds(staged, Some("board".into()), None))
            .unwrap();

        assert!(
            !paths[0].exists(),
            "the import of the untouched file is complete"
        );
        assert!(paths[1].is_file() && paths[2].is_file());
        let mut reported: Vec<(String, String)> = failures_of(&result)
            .iter()
            .map(|failure| (failure.source_path.clone(), failure.reason.clone()))
            .collect();
        reported.sort();
        let text = |index: usize| paths[index].to_string_lossy().into_owned();
        assert_eq!(
            reported,
            [
                (text(2), "destination file was replaced".to_owned()),
                (text(1), "source file changed after import".to_owned()),
            ]
        );
        // The library holds all three sounds.
        assert_eq!(
            names_of(&h.core.soundboards[0].children),
            ["a", "b", "g", "e", "good", "swapped", "replaced"]
        );
    }

    #[test]
    fn retry_when_destination_replaced_keeps_source_and_reports_conflict() {
        let (mut h, src, lock) = unsaved();
        drop(lock);
        h.ui.take();
        let dest = h
            .storage
            .sounds_location(&h.core.settings())
            .join("check.mp3");
        fs::remove_file(&dest).unwrap();
        fs::write(&dest, b"replaced").unwrap();

        h.run(|c| c.save_soundboards()).unwrap();

        assert!(
            src.is_file(),
            "original must stay when destination was replaced"
        );
        assert_eq!(fs::read(&src).unwrap(), b"not really audio");
        assert_eq!(fs::read(&dest).unwrap(), b"replaced");
        assert!(h.ui.names().contains(&"soundsAddFailed".to_owned()));
        let on_disk = h.storage.load_soundboards().unwrap().soundboards;
        assert!(tree::find(&on_disk, "check").is_some());
    }

    #[test]
    fn shutdown_when_destination_replaced_keeps_source() {
        let (mut h, src, lock) = unsaved();
        drop(lock);
        let dest = h
            .storage
            .sounds_location(&h.core.settings())
            .join("check.mp3");
        fs::remove_file(&dest).unwrap();
        fs::write(&dest, b"replaced").unwrap();

        h.run(|c| c.shutdown());

        assert!(
            src.is_file(),
            "original must stay on shutdown when destination was replaced"
        );
        assert_eq!(fs::read(&src).unwrap(), b"not really audio");
        assert_eq!(fs::read(&dest).unwrap(), b"replaced");
        let on_disk = h.storage.load_soundboards().unwrap().soundboards;
        assert!(tree::find(&on_disk, "check").is_some());
    }

    #[cfg(windows)]
    #[test]
    fn retry_and_shutdown_when_source_open_for_write_keep_source() {
        let (mut h, src, lock) = unsaved();
        drop(lock);
        h.ui.take();
        let writer = fs::OpenOptions::new().write(true).open(&src).unwrap();

        h.run(|c| c.save_soundboards()).unwrap();

        assert!(src.is_file(), "original must stay when open for write");
        assert!(h.ui.names().contains(&"soundsAddFailed".to_owned()));
        drop(writer);

        let (mut h2, src2, lock2) = unsaved();
        drop(lock2);
        let writer2 = fs::OpenOptions::new().write(true).open(&src2).unwrap();
        h2.run(|c| c.shutdown());
        assert!(
            src2.is_file(),
            "original must stay on shutdown when open for write"
        );
        drop(writer2);
    }
}

// =====================================================================================
// Imports by operation id, and the selection after a move or a deletion of a soundboard
// =====================================================================================

mod operation_ids {
    use std::fs::File;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::time::Duration;

    use super::*;

    /// A harness whose core is on a thread of its own, as it is in the application: commands
    /// can be run against it, more than one at a time.
    struct Threaded {
        app: Arc<App>,
        dir: TempDir,
    }

    impl Threaded {
        fn new(h: Harness) -> Self {
            let Harness {
                app,
                core,
                receiver,
                ui,
                log: _,
                storage: _,
                dir,
                ..
            } = h;
            std::thread::spawn(move || crate::event_loop::run(core, receiver, ui));
            Self { app, dir }
        }

        fn get<T: Send + 'static>(&self, work: impl FnOnce(&mut Core) -> T + Send + 'static) -> T {
            self.app.request(work).unwrap()
        }

        /// How many sounds of the name are in the library, and how many audio files there are
        /// anywhere in the profile: a copy that is not moved stays where it is, so a second
        /// staging of it would be the second file.
        fn imports_of(&self, name: &'static str) -> (usize, usize) {
            fn audio_files(dir: &Path, name: &str) -> usize {
                std::fs::read_dir(dir)
                    .map(|entries| {
                        entries
                            .filter_map(Result::ok)
                            .filter(|entry| {
                                entry.file_name().to_string_lossy().starts_with(name)
                                    && entry.path().extension().is_some_and(|ext| ext == "mp3")
                            })
                            .count()
                    })
                    .unwrap_or(0)
            }
            let files = audio_files(&self.dir.path().join("incoming"), name);
            let staged =
                self.get(|core| audio_files(&core.storage.sounds_location(&core.settings()), name));
            let count = self.get(move |core| {
                core.soundboards[0]
                    .children
                    .iter()
                    .filter(|node| node.uuid() == name)
                    .count()
            });
            (count, files + staged)
        }
    }

    async fn add_with_id(
        app: Arc<App>,
        sounds: Vec<SoundData>,
        id: &str,
    ) -> Result<AddSoundsResult, CommandError> {
        crate::commands::library::add_sounds_on(
            &app,
            sounds,
            Some("board".to_owned()),
            false,
            None,
            Some(id.to_owned()),
        )
        .await
    }

    fn add_now(
        app: &Arc<App>,
        sounds: Vec<SoundData>,
        id: &str,
    ) -> Result<AddSoundsResult, CommandError> {
        tauri::async_runtime::block_on(add_with_id(Arc::clone(app), sounds, id))
    }

    /// Holds the core at the reservation of the next import until [`Reservation::release`]: the
    /// import is under way, and no file was touched.
    struct Reservation {
        entered: Receiver<()>,
        release: Sender<()>,
    }

    fn hold_next_reservation(th: &Threaded) -> Reservation {
        let (entered, entered_rx) = channel();
        let (release, release_rx) = channel::<()>();
        th.get(|core| {
            core.after_import_reserved = Some(Box::new(move || {
                let _ = entered.send(());
                let _ = release_rx.recv();
            }))
        });
        Reservation {
            entered: entered_rx,
            release,
        }
    }

    #[test]
    fn an_operation_id_that_arrives_twice_imports_once() {
        let th = Threaded::new(Harness::new());
        let sounds = files(&th.dir.path().join("incoming"), &["twice"]);
        let again = sounds.clone();
        let held = hold_next_reservation(&th);

        let first = tauri::async_runtime::spawn(add_with_id(th.app.clone(), sounds, "op-twice"));
        held.entered.recv().unwrap();
        // The same request arrives again while the first is under way.
        let second = tauri::async_runtime::spawn(add_with_id(th.app.clone(), again, "op-twice"));
        std::thread::sleep(Duration::from_millis(300));
        held.release.send(()).unwrap();

        let first = tauri::async_runtime::block_on(first).unwrap().unwrap();
        let second = tauri::async_runtime::block_on(second).unwrap();
        assert_eq!(
            first,
            AddSoundsResult::Saved {
                container_uuid: "board".to_owned(),
                cleanup_failures: Vec::new(),
            }
        );
        match second {
            Err(error) => assert!(error.message.contains("already in progress"), "{error}"),
            other => panic!("the second request was not refused: {other:?}"),
        }
        assert_eq!(th.imports_of("twice"), (1, 1));
        th.get(|core| core.after_import_reserved = None);

        // A request that comes again once the import completed gets its result, and imports
        // nothing again.
        let sounds = files(&th.dir.path().join("incoming"), &["twice"]);
        assert_eq!(add_now(&th.app, sounds, "op-twice").unwrap(), first);
        assert_eq!(th.imports_of("twice"), (1, 1));
    }

    #[test]
    fn an_operation_id_reused_for_another_import_is_refused() {
        let th = Threaded::new(Harness::new());
        let alpha = files(&th.dir.path().join("incoming"), &["alpha"]);
        let beta = files(&th.dir.path().join("incoming"), &["beta"]);
        let held = hold_next_reservation(&th);

        let first = tauri::async_runtime::spawn(add_with_id(th.app.clone(), alpha, "op-reused"));
        held.entered.recv().unwrap();
        let other =
            tauri::async_runtime::spawn(add_with_id(th.app.clone(), beta.clone(), "op-reused"));
        std::thread::sleep(Duration::from_millis(300));
        held.release.send(()).unwrap();

        let first = tauri::async_runtime::block_on(first).unwrap().unwrap();
        let error = tauri::async_runtime::block_on(other).unwrap().unwrap_err();
        assert!(
            error.message.contains("different import payload"),
            "{error}"
        );
        th.get(|core| core.after_import_reserved = None);

        // Under way or completed: the id is the first import's.
        let error = add_now(&th.app, beta, "op-reused").unwrap_err();
        assert!(
            error.message.contains("different import payload"),
            "{error}"
        );
        let alpha = files(&th.dir.path().join("incoming"), &["alpha"]);
        assert_eq!(add_now(&th.app, alpha, "op-reused").unwrap(), first);
        assert_eq!(th.imports_of("alpha"), (1, 1));
        // The refused import left its file where it was, and nothing where sounds play from.
        assert_eq!(th.imports_of("beta"), (0, 1));
    }

    /// Reopens a persisted profile directory into a fresh `App` + `Core` thread, simulating a
    /// full process restart.
    fn reopen_app(dir_path: &Path) -> Arc<App> {
        let storage = Storage::new(dir_path);
        let settings = storage.load_settings().unwrap();
        let soundboards = storage.load_soundboards().unwrap().soundboards;
        let playback_state = storage.load_playback_state().unwrap();
        let log = Arc::new(Log::default());
        let (sender, receiver) = std::sync::mpsc::channel();
        let audio: Arc<dyn AudioBackend> = Arc::new(FakeAudio {
            log: Arc::clone(&log),
            sink: Arc::new(ChannelSink(sender.clone())),
            storage: storage.clone(),
        });
        let input: InputEngine = Arc::new(FakeInput {
            log: Arc::clone(&log),
        });
        let app = App::new(storage, settings, sender, audio, input, false);
        let control: HotkeyControl = Arc::new(FakeControl {
            log,
            unavailable: Mutex::new(Vec::new()),
        });
        let mut core = Core::new(&app, soundboards, playback_state, control);
        core.start();
        let ui = Arc::new(RecordingUi::default());
        std::thread::spawn(move || crate::event_loop::run(core, receiver, ui));
        app
    }

    fn count_mp3s(dir: &Path, prefix: &str) -> usize {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| {
                        entry.file_name().to_string_lossy().starts_with(prefix)
                            && entry.path().extension().is_some_and(|ext| ext == "mp3")
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    fn add_with_move(
        app: &Arc<App>,
        sounds: Vec<SoundData>,
        move_file: bool,
        id: &str,
    ) -> Result<AddSoundsResult, CommandError> {
        tauri::async_runtime::block_on(crate::commands::library::add_sounds_on(
            app,
            sounds,
            Some("board".to_owned()),
            move_file,
            None,
            Some(id.to_owned()),
        ))
    }

    fn assert_single_import_state(dir: &Path, name: &str, move_file: bool) {
        let storage = Storage::new(dir);
        let saved = storage.load_soundboards().unwrap().soundboards;
        let matches: Vec<_> = saved[0]
            .children
            .iter()
            .filter(|n| n.uuid() == name)
            .collect();
        assert_eq!(matches.len(), 1, "exactly one sound in Soundboards.json");

        let incoming_count = count_mp3s(&dir.join("incoming"), name);
        let sounds_dir = storage.sounds_location(&storage.load_settings().unwrap());
        let staged_count = count_mp3s(&sounds_dir, name);
        if move_file {
            assert_eq!(incoming_count, 0, "original removed after recovery");
            assert_eq!(staged_count, 1, "no extra copy created on retry");
            assert_eq!(
                std::fs::read(sounds_dir.join(format!("{name}.mp3"))).unwrap(),
                b"not really audio"
            );
        } else {
            assert_eq!(incoming_count, 1);
            assert_eq!(staged_count, 0);
            assert_eq!(
                std::fs::read(dir.join("incoming").join(format!("{name}.mp3"))).unwrap(),
                b"not really audio"
            );
        }
    }

    fn run_restart_before_file_creation(move_file: bool) {
        let th = Threaded::new(Harness::new());
        th.get(|core| {
            core.storage.save_soundboards(&core.soundboards).unwrap();
            core.storage.save_settings(&core.settings()).unwrap();
            core.after_import_reserved = Some(Box::new(|| {
                panic!("simulated process kill after Pending intent before file creation");
            }));
        });
        let name = if move_file { "pend_mv" } else { "pend_cp" };
        let sounds = files(&th.dir.path().join("incoming"), &[name]);
        let err = add_with_move(&th.app, sounds.clone(), move_file, "op-pending").unwrap_err();
        assert!(
            err.message.contains("core of the application is gone"),
            "{err}"
        );

        let app2 = reopen_app(th.dir.path());
        let pending = app2.request(|core| core.unfinished_imports_view()).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].operation_id, "op-pending");
        assert!(!pending[0].staged);
        assert_eq!(pending[0].move_file, move_file);

        let result = add_with_move(&app2, sounds, move_file, "op-pending").unwrap();
        assert_eq!(
            result,
            AddSoundsResult::Saved {
                container_uuid: "board".to_owned(),
                cleanup_failures: Vec::new(),
            }
        );
        assert!(app2
            .request(|core| core.unfinished_imports_view())
            .unwrap()
            .is_empty());
        assert_single_import_state(th.dir.path(), name, move_file);
    }

    #[test]
    fn restart_before_file_creation_recovers_move_true() {
        run_restart_before_file_creation(true);
    }

    #[test]
    fn restart_before_file_creation_recovers_move_false() {
        run_restart_before_file_creation(false);
    }

    fn run_restart_after_staging_before_commit(move_file: bool) {
        let th = Threaded::new(Harness::new());
        th.get(|core| {
            core.storage.save_soundboards(&core.soundboards).unwrap();
            core.storage.save_settings(&core.settings()).unwrap();
            core.after_import_staged = Some(Box::new(|| {
                panic!("simulated process kill after staging before commit");
            }));
        });
        let name = if move_file { "staged_mv" } else { "staged_cp" };
        let sounds = files(&th.dir.path().join("incoming"), &[name]);
        let err = add_with_move(&th.app, sounds.clone(), move_file, "op-staged").unwrap_err();
        assert!(
            err.message.contains("core of the application is gone"),
            "{err}"
        );

        // First restart: crash again before commit to verify recovery survives a second restart.
        let app2 = reopen_app(th.dir.path());
        let unfinished = app2
            .request(|core| core.initial_content(Vec::new()).unfinished_imports)
            .unwrap();
        assert_eq!(unfinished.len(), 1);
        assert_eq!(unfinished[0].operation_id, "op-staged");
        assert!(unfinished[0].staged);
        app2.request(|core| {
            core.after_import_reserved = Some(Box::new(|| {
                panic!("simulated second crash before commit");
            }));
        })
        .unwrap();
        let err2 = add_with_move(&app2, sounds.clone(), move_file, "op-staged").unwrap_err();
        assert!(
            err2.message.contains("core of the application is gone"),
            "{err2}"
        );

        // Second restart: recover with the original operationId from startup snapshot.
        let app3 = reopen_app(th.dir.path());
        let unfinished2 = app3
            .request(|core| core.initial_content(Vec::new()).unfinished_imports)
            .unwrap();
        assert_eq!(unfinished2.len(), 1);
        assert_eq!(unfinished2[0].operation_id, "op-staged");
        assert!(unfinished2[0].staged);

        let result = add_with_move(&app3, sounds, move_file, "op-staged").unwrap();
        assert_eq!(
            result,
            AddSoundsResult::Saved {
                container_uuid: "board".to_owned(),
                cleanup_failures: Vec::new(),
            }
        );
        assert!(app3
            .request(|core| core.unfinished_imports_view())
            .unwrap()
            .is_empty());
        assert_single_import_state(th.dir.path(), name, move_file);
    }

    #[test]
    fn restart_after_staging_before_commit_recovers_move_true() {
        run_restart_after_staging_before_commit(true);
    }

    #[test]
    fn restart_after_staging_before_commit_recovers_move_false() {
        run_restart_after_staging_before_commit(false);
    }

    fn run_restart_after_library_save_before_response(move_file: bool) {
        let th = Threaded::new(Harness::new());
        th.get(|core| {
            core.storage.save_soundboards(&core.soundboards).unwrap();
            core.storage.save_settings(&core.settings()).unwrap();
            core.after_library_saved = Some(Box::new(|| {
                panic!("simulated process kill after Soundboards.json save before response");
            }));
        });
        let name = if move_file { "saved_mv" } else { "saved_cp" };
        let sounds = files(&th.dir.path().join("incoming"), &[name]);
        let err = add_with_move(&th.app, sounds.clone(), move_file, "op-saved").unwrap_err();
        assert!(
            err.message.contains("core of the application is gone"),
            "{err}"
        );

        let app2 = reopen_app(th.dir.path());
        let result = add_with_move(&app2, sounds, move_file, "op-saved").unwrap();
        assert_eq!(
            result,
            AddSoundsResult::Saved {
                container_uuid: "board".to_owned(),
                cleanup_failures: Vec::new(),
            }
        );
        assert!(app2
            .request(|core| core.unfinished_imports_view())
            .unwrap()
            .is_empty());
        assert_single_import_state(th.dir.path(), name, move_file);
    }

    #[test]
    fn restart_after_library_save_before_response_recovers_move_true() {
        run_restart_after_library_save_before_response(true);
    }

    #[test]
    fn restart_after_library_save_before_response_recovers_move_false() {
        run_restart_after_library_save_before_response(false);
    }

    fn run_new_dialog_id_conflicts_then_cancel_allows_reimport(move_file: bool) {
        let th = Threaded::new(Harness::new());
        th.get(|core| {
            core.storage.save_soundboards(&core.soundboards).unwrap();
            core.storage.save_settings(&core.settings()).unwrap();
            core.after_import_staged = Some(Box::new(|| {
                panic!("simulated process kill after staging before commit");
            }));
        });
        let name = if move_file { "newid_mv" } else { "newid_cp" };
        let sounds = files(&th.dir.path().join("incoming"), &[name]);
        let _ = add_with_move(&th.app, sounds.clone(), move_file, "op-staged").unwrap_err();

        // New dialog instance arrives with a DIFFERENT operationId: must refuse BEFORE creating
        // any extra file on disk.
        let app2 = reopen_app(th.dir.path());
        let conflict =
            add_with_move(&app2, sounds.clone(), move_file, "new-window-id").unwrap_err();
        assert!(
            conflict.message.contains("conflict with unfinished import")
                && conflict.message.contains("op-staged"),
            "expected explicit unfinished conflict: {conflict}"
        );

        let storage = Storage::new(th.dir.path());
        let sounds_dir = storage.sounds_location(&storage.load_settings().unwrap());
        if move_file {
            assert_eq!(
                count_mp3s(&sounds_dir, name),
                1,
                "conflict must not create a second file"
            );
        } else {
            assert_eq!(count_mp3s(&sounds_dir, name), 0);
        }

        // After cancelling the unfinished import, an intentional new import with a new ID succeeds
        // cleanly with one file.
        app2.request(|core| core.cancel_unfinished_import("op-staged"))
            .unwrap()
            .unwrap();
        let result = add_with_move(&app2, sounds, move_file, "new-window-id").unwrap();
        assert_eq!(
            result,
            AddSoundsResult::Saved {
                container_uuid: "board".to_owned(),
                cleanup_failures: Vec::new(),
            }
        );
        assert_single_import_state(th.dir.path(), name, move_file);
    }

    #[test]
    fn retry_with_new_operation_id_after_unfinished_staging_conflicts_move_true() {
        run_new_dialog_id_conflicts_then_cancel_allows_reimport(true);
    }

    #[test]
    fn retry_with_new_operation_id_after_unfinished_staging_conflicts_move_false() {
        run_new_dialog_id_conflicts_then_cancel_allows_reimport(false);
    }

    fn run_blocked_journal_aborts_before_creating_files(move_file: bool) {
        let th = Threaded::new(Harness::new());
        th.get(|core| {
            core.storage.save_soundboards(&core.soundboards).unwrap();
            core.storage.save_settings(&core.settings()).unwrap();
        });
        let name = if move_file { "blk_mv" } else { "blk_cp" };
        let sounds = files(&th.dir.path().join("incoming"), &[name]);

        // Block ImportOperations.json with a directory before the first attempt.
        let journal = Storage::new(th.dir.path()).import_operations_path();
        std::fs::create_dir(&journal).unwrap();
        let err = add_with_move(&th.app, sounds.clone(), move_file, "op-blocked").unwrap_err();
        assert_eq!(err.code, error_code::LIBRARY_SAVE_FAILED, "{err}");

        // No file was created in Sounds/ and the original is untouched.
        let storage = Storage::new(th.dir.path());
        let sounds_dir = storage.sounds_location(&storage.load_settings().unwrap());
        assert_eq!(count_mp3s(&sounds_dir, name), 0);
        assert_eq!(count_mp3s(&th.dir.path().join("incoming"), name), 1);

        // Restore journal access, reopen Core, and retry the exact same operationId.
        std::fs::remove_dir(&journal).unwrap();
        let app2 = reopen_app(th.dir.path());
        let result = add_with_move(&app2, sounds, move_file, "op-blocked").unwrap();
        assert_eq!(
            result,
            AddSoundsResult::Saved {
                container_uuid: "board".to_owned(),
                cleanup_failures: Vec::new(),
            }
        );
        assert_single_import_state(th.dir.path(), name, move_file);
    }

    #[test]
    fn blocked_journal_aborts_before_creating_files_move_true() {
        run_blocked_journal_aborts_before_creating_files(true);
    }

    #[test]
    fn blocked_journal_aborts_before_creating_files_move_false() {
        run_blocked_journal_aborts_before_creating_files(false);
    }

    #[test]
    fn unfinished_import_is_not_evicted_by_64_completed_imports() {
        let th = Threaded::new(Harness::new());
        th.get(|core| {
            core.storage.save_soundboards(&core.soundboards).unwrap();
            core.storage.save_settings(&core.settings()).unwrap();
            core.after_import_staged = Some(Box::new(|| {
                panic!("simulated crash leaving one unfinished import");
            }));
        });
        let unfinished_sounds = files(&th.dir.path().join("incoming"), &["keep_unfinished"]);
        let _ =
            add_with_move(&th.app, unfinished_sounds.clone(), true, "op-unfinished").unwrap_err();

        let app2 = reopen_app(th.dir.path());
        for i in 1..=65 {
            let tag = Box::leak(format!("done_fill_{i}").into_boxed_str());
            let fill = files(&th.dir.path().join("incoming"), &[tag]);
            let res = add_with_move(&app2, fill, false, &format!("op-done-{i}")).unwrap();
            assert!(matches!(res, AddSoundsResult::Saved { .. }));
        }

        // The unfinished import is still tracked after 65 completed imports.
        let unfinished = app2.request(|core| core.unfinished_imports_view()).unwrap();
        assert_eq!(unfinished.len(), 1);
        assert_eq!(unfinished[0].operation_id, "op-unfinished");

        let res = add_with_move(&app2, unfinished_sounds, true, "op-unfinished").unwrap();
        assert_eq!(
            res,
            AddSoundsResult::Saved {
                container_uuid: "board".to_owned(),
                cleanup_failures: Vec::new(),
            }
        );
        assert_single_import_state(th.dir.path(), "keep_unfinished", true);
    }

    #[test]
    fn retry_after_operation_id_eviction_refuses_without_creating_extra_file() {
        let th = Threaded::new(Harness::new());
        let first_sounds = files(&th.dir.path().join("incoming"), &["evict_target"]);
        let first_res = add_with_move(&th.app, first_sounds.clone(), true, "op-evict-0").unwrap();
        assert!(matches!(first_res, AddSoundsResult::Saved { .. }));

        // Evict `op-evict-0` by performing 64 more imports.
        for i in 1..=64 {
            let tag = Box::leak(format!("evict_fill_{i}").into_boxed_str());
            let fill = files(&th.dir.path().join("incoming"), &[tag]);
            let res = add_with_move(&th.app, fill, false, &format!("op-evict-{i}")).unwrap();
            assert!(matches!(res, AddSoundsResult::Saved { .. }));
        }

        // Even if the source file appeared again, retrying the evicted operationId with the same
        // sound UUID must return an explicit conflict without creating `evict_target (1).mp3`.
        let retry_sounds = files(&th.dir.path().join("incoming"), &["evict_target"]);
        let err = add_with_move(&th.app, retry_sounds, true, "op-evict-0").unwrap_err();
        assert!(
            err.message.contains("duplicate sound uuid"),
            "expected explicit conflict, got: {err}"
        );
        let sounds_dir = th.get(|core| core.storage.sounds_location(&core.settings()));
        assert_eq!(
            count_mp3s(&sounds_dir, "evict_target"),
            1,
            "no extra physical file created after eviction"
        );
    }

    /// A profile of three soundboards, the first one current, on the disk.
    fn selection_fixture() -> Harness {
        let h = Harness::with(vec![
            board("one", vec![sound("a")]),
            board("two", vec![]),
            board("three", vec![]),
        ]);
        h.storage.save_soundboards(&h.core.soundboards).unwrap();
        h.storage.save_settings(&h.core.settings()).unwrap();
        h.ui.take();
        h
    }

    type Change = fn(&mut Core, &str) -> Result<(), CoreError>;

    /// Moving `three` to the front, and deleting `one`: each changes what is selected.
    const CHANGES: [(&str, &str, Change); 2] = [
        ("move", "three", |core, uuid| core.move_soundboard(uuid, 0)),
        ("delete", "one", |core, uuid| core.delete_soundboard(uuid)),
    ];

    #[cfg(windows)]
    #[test]
    fn a_selection_that_cannot_be_saved_puts_the_soundboards_back() {
        for (name, uuid, change) in CHANGES {
            let mut h = selection_fixture();
            let before = h.core.soundboards.clone();
            let file = h.storage.soundboards_path();
            let bytes = std::fs::read(&file).unwrap();
            let settings = h.storage.load_settings().unwrap();
            let _held = hold_without_delete(&h.storage.settings_path());

            let error = h.run(|core| change(core, uuid)).unwrap_err();

            assert!(matches!(error, CoreError::Io(_)), "{name}: {error}");
            assert_eq!(h.core.soundboards, before, "{name}: memory");
            assert_eq!(std::fs::read(&file).unwrap(), bytes, "{name}: disk");
            assert_eq!(h.storage.load_settings().unwrap(), settings, "{name}");
        }
    }

    /// Holds `Settings.json`, and `Soundboards.json` from the moment the settings are to be
    /// saved: the save of the settings fails, and so does the putting back of the soundboards.
    #[cfg(windows)]
    fn fail_both_writes(h: &mut Harness) -> (File, Arc<Mutex<Vec<File>>>) {
        let settings = hold_without_delete(&h.storage.settings_path());
        let file = h.storage.soundboards_path();
        let held = Arc::new(Mutex::new(Vec::new()));
        let to_hold = Arc::clone(&held);
        h.core.before_settings_save = Some(Box::new(move || {
            to_hold
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(hold_without_delete(&file));
        }));
        (settings, held)
    }

    #[cfg(windows)]
    #[test]
    fn a_rollback_that_fails_is_not_hidden() {
        for (name, uuid, change) in CHANGES {
            let mut h = selection_fixture();
            let before = h.core.soundboards.clone();
            let settings = h.storage.load_settings().unwrap();
            let (_settings, _held) = fail_both_writes(&mut h);

            let error = h.run(|core| change(core, uuid)).unwrap_err();

            let CoreError::Other(text) = &error else {
                panic!("{name}: {error}")
            };
            assert!(
                text.contains("settings could not be saved")
                    && text.contains("soundboards could not be put back"),
                "{name}: {text}"
            );
            // What the core holds is what is on the disk: the change, without the selection.
            let disk = h.storage.load_soundboards_no_write().unwrap().soundboards;
            assert_ne!(disk, before, "{name}: the change was not written");
            assert_eq!(h.core.soundboards, disk, "{name}: memory apart from disk");
            assert_eq!(h.storage.load_settings().unwrap(), settings, "{name}");
        }
    }

    /// What the profile is when the application went down between the two writes: the
    /// soundboards on the disk are the changed ones, and the settings are the old ones.
    #[cfg(windows)]
    #[test]
    fn the_selection_is_a_soundboard_after_a_crash_between_the_writes() {
        for (name, uuid, change) in CHANGES {
            let mut h = selection_fixture();
            let (_settings, _held) = fail_both_writes(&mut h);
            assert!(h.run(|core| change(core, uuid)).is_err(), "{name}");
            let profile = load_profile(&h.storage);
            let index = profile
                .settings
                .selected_soundboard_index(&profile.soundboards);
            assert!(index < profile.soundboards.len(), "{name}: {index}");
        }

        // The last soundboard deleted: the file is empty, and nothing is selected.
        let h = Harness::with(vec![board("one", vec![sound("a")])]);
        h.storage.save_soundboards(&h.core.soundboards).unwrap();
        h.storage.save_settings(&h.core.settings()).unwrap();
        h.storage.save_soundboards(&[]).unwrap();
        let profile = load_profile(&h.storage);
        assert!(
            profile.soundboards.is_empty(),
            "{:?}",
            profile.soundboards.len()
        );
    }
}

// =====================================================================================
// Recording without a hook
// =====================================================================================

#[test]
fn window_recording_needs_no_native_keyboard_events() {
    let input = DeadInput;
    assert!(input.hold_ptt(&[29]).is_err());
    let first = input.start_recording().unwrap();
    let next = input.start_recording().unwrap();
    assert_ne!(first, next);
    input.stop_recording(&first.session_id);
    input.stop_all_recording();
}

// =====================================================================================
// The transfer of the sounds
// =====================================================================================

/// Every sound of the library with its file, in no particular order.
fn sound_paths(core: &Core) -> Vec<PathBuf> {
    fn walk(node: &PlayableNode, paths: &mut Vec<PathBuf>) {
        match node {
            PlayableNode::Sound(sound) => paths.push(sound.path.clone()),
            PlayableNode::Group(group) => {
                for child in &group.children {
                    walk(child, paths);
                }
            }
        }
    }
    let mut paths = Vec::new();
    for board in &core.soundboards {
        for child in &board.children {
            walk(child, &mut paths);
        }
    }
    paths
}

/// The progress of a transfer, said into nothing: the tests have no window to read it.
fn quiet_progress(_phase: crate::storage_transfer::TransferPhase, _completed: u64, _total: u64) {}

/// The transfer of the sounds, as the command makes it: the plan from the folders, the copy,
/// and the profile saved through the core in between. What the persist of the command asks
/// of the core thread over a channel, the test asks of it the same way, on itself.
fn transfer(h: &mut Harness, source: &Path, target: &Path, new_setting: Option<String>) {
    let plan =
        crate::storage_transfer::build_transfer_plan(source, target, h.storage.dir()).unwrap();
    let source = source.to_path_buf();
    let target = target.to_path_buf();
    crate::storage_transfer::execute_transfer(plan, &mut quiet_progress, || {
        h.run(move |core| core.commit_sounds_transfer(&source, &target, new_setting.clone()))
            .map_err(|error| error.to_string())
    })
    .expect("the transfer goes through");
    h.settle();
}

#[test]
fn a_transfer_moves_the_sounds_and_the_paths_follow() {
    let old = tempfile::tempdir().unwrap();
    let new = tempfile::tempdir().unwrap();
    // Two sounds inside the folder that moves, and one the user pointed at themselves.
    let moved = files(old.path(), &["a", "b"]);
    let kept = SoundData {
        base: base("kept"),
        path: PathBuf::from("C:/audio/kept.mp3"),
    };
    let mut h = Harness::with(vec![board(
        "board",
        vec![
            PlayableNode::Sound(moved[0].clone()),
            group(
                "g",
                GroupMode::Sequence,
                vec![
                    PlayableNode::Sound(moved[1].clone()),
                    PlayableNode::Sound(kept),
                ],
            ),
        ],
    )]);
    h.app
        .edit_settings(|settings| settings.sounds_location = old.path().to_path_buf());

    let target = new.path().join("Sounds");
    let old_paths = sound_paths(&h.core);
    transfer(
        &mut h,
        old.path(),
        &target,
        Some(target.to_string_lossy().into_owned()),
    );

    // The files moved, and the folder they were in went with them.
    assert!(target.join("a.mp3").is_file());
    assert!(target.join("b.mp3").is_file());
    assert!(
        !old.path().join("a.mp3").exists(),
        "the source is cleaned out"
    );
    // The paths of the sounds inside the folder follow it; the one outside stays.
    let new_paths = sound_paths(&h.core);
    assert!(new_paths.contains(&target.join("a.mp3")));
    assert!(new_paths.contains(&target.join("b.mp3")));
    assert!(new_paths.contains(&PathBuf::from("C:/audio/kept.mp3")));
    assert_eq!(new_paths.len(), old_paths.len(), "nothing is added or lost");
    // What the core holds is what both files of the profile say.
    let settings = h.storage.load_settings().unwrap();
    assert_eq!(settings.sounds_location, target);
    let saved = h.storage.load_soundboards().unwrap().soundboards;
    assert!(saved.iter().any(|board| board.children.iter().any(
        |child| matches!(child, PlayableNode::Sound(sound) if sound.path == target.join("a.mp3"))
    )));
}

#[test]
fn a_reset_moves_the_sounds_back_to_the_standard_folder() {
    let custom = tempfile::tempdir().unwrap();
    // The profile is where the harness keeps it; the sounds are somewhere else entirely.
    let moved = files(custom.path(), &["a"]);
    let mut h = Harness::with(vec![board(
        "board",
        vec![PlayableNode::Sound(moved[0].clone())],
    )]);
    h.app
        .edit_settings(|settings| settings.sounds_location = custom.path().to_path_buf());

    let standard = h.storage.default_sounds_dir().to_path_buf();
    assert_ne!(
        standard,
        custom.path(),
        "the standard folder is the profile's own"
    );
    transfer(&mut h, custom.path(), &standard, None);

    assert!(standard.join("a.mp3").is_file());
    assert_eq!(
        sound_paths(&h.core),
        vec![standard.join("a.mp3")],
        "the paths follow the sounds home"
    );
    // The settings name no folder any more: the standard one is what an empty setting is.
    let settings = h.storage.load_settings().unwrap();
    assert!(settings.sounds_location.as_os_str().is_empty());
}

#[test]
fn a_conflicting_target_refuses_and_touches_nothing() {
    let old = tempfile::tempdir().unwrap();
    let new = tempfile::tempdir().unwrap();
    let moved = files(old.path(), &["a"]);
    let h = Harness::with(vec![board(
        "board",
        vec![PlayableNode::Sound(moved[0].clone())],
    )]);
    h.app
        .edit_settings(|settings| settings.sounds_location = old.path().to_path_buf());

    let target = new.path().join("Sounds");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("a.mp3"), b"theirs").unwrap();

    let plan = crate::storage_transfer::build_transfer_plan(old.path(), &target, h.storage.dir());
    assert!(
        matches!(
            plan,
            Err(crate::storage_transfer::TransferError::ManualTransferRequired)
        ),
        "two filled folders are not merged by itself"
    );
    // Nothing moved, nothing renamed, nothing saved.
    assert_eq!(std::fs::read(target.join("a.mp3")).unwrap(), b"theirs");
    assert!(old.path().join("a.mp3").is_file());
    assert_eq!(
        sound_paths(&h.core),
        vec![old.path().join("a.mp3")],
        "the library is as it was"
    );
    // Nothing of the settings was touched: what the memory holds is what it held, and the
    // plan was refused before anything was asked of the profile.
    assert_eq!(h.core.settings().sounds_location, old.path());
}

#[test]
fn a_refused_save_of_the_profile_rolls_the_transfer_back() {
    let old = tempfile::tempdir().unwrap();
    let new = tempfile::tempdir().unwrap();
    let moved = files(old.path(), &["a"]);
    let mut h = Harness::with(vec![board(
        "board",
        vec![PlayableNode::Sound(moved[0].clone())],
    )]);
    h.app
        .edit_settings(|settings| settings.sounds_location = old.path().to_path_buf());
    // The saving of the profile is blocked, as it is when the copy before the migration
    // failed: the soundboards are saved first, and it is their save that refuses.
    h.core.backup_blocked = true;

    let target = new.path().join("Sounds");
    let plan =
        crate::storage_transfer::build_transfer_plan(old.path(), &target, h.storage.dir()).unwrap();
    let source = old.path().to_path_buf();
    let target_for_save = target.clone();
    let error = crate::storage_transfer::execute_transfer(plan, &mut quiet_progress, || {
        h.run(move |core| core.commit_sounds_transfer(&source, &target_for_save, None))
            .map_err(|error| error.to_string())
    })
    .expect_err("the save is blocked, and the transfer says so");
    h.settle();

    // The copy is taken back: what was created is gone, what was there stays, and the
    // library is where it started, ready to be asked again.
    assert!(error.to_string().contains("backup"), "unexpected: {error}");
    assert!(!target.exists(), "the copy went away with the refusal");
    assert!(old.path().join("a.mp3").is_file());
    assert_eq!(sound_paths(&h.core), vec![old.path().join("a.mp3")]);
    // Nothing of the settings was touched either: what the memory held is what it holds.
    assert_eq!(h.core.settings().sounds_location, old.path());
}

// =====================================================================================
// The hotkeys: what a combination is taken by, what Windows refuses, and the retry
// =====================================================================================

/// A playable whose keys are `keys`, for the tests of the hotkeys.
fn keyed(name: &str, keys: &[u32]) -> PlayableNode {
    let mut node = sound(name);
    node.base_mut().keys = keys.to_vec();
    node
}

#[test]
fn a_combination_another_sound_holds_refuses_the_edit_and_names_the_owner() {
    let mut h = Harness::with(vec![board(
        "board",
        vec![keyed("holder", &[29, 37]), sound("b")],
    )]);
    h.storage.save_soundboards(&h.core.soundboards).unwrap();
    let mut edited = h.core.soundboards[0].children[1].clone();
    edited.base_mut().keys = vec![29, 37];

    let error = h.run(|core| core.edit_playable(&edited)).unwrap_err();

    assert_eq!(error.code, error_code::HOTKEY_CONFLICT);
    assert!(!error.retryable);
    // The owner is named, with the section it sits in.
    assert!(error.message.contains("holder"), "{}", error.message);
    assert!(error.message.contains("board"), "{}", error.message);
    // Nothing was written, and the window hears nothing of an edit that did not happen.
    assert_eq!(h.keys_of("b"), Vec::<u32>::new());
    let saved = h.storage.load_soundboards().unwrap().soundboards;
    assert_eq!(saved[0].children[1].base().keys, Vec::<u32>::new());
    assert!(!h.ui.names().iter().any(|name| name == "playableChanged"));
}

#[test]
fn a_sound_is_refused_whatever_codes_hold_its_chord() {
    // The holder keeps the numpad End an older version saved it under; the edit brings the
    // dedicated End key. One virtual-key code to the registration, so one assignment only.
    let mut h = Harness::with(vec![board(
        "board",
        vec![keyed("end", &[61007]), sound("b")],
    )]);
    let mut edited = h.core.soundboards[0].children[1].clone();
    edited.base_mut().keys = vec![207];

    let error = h.run(|core| core.edit_playable(&edited)).unwrap_err();

    assert_eq!(error.code, error_code::HOTKEY_CONFLICT);
    assert!(error.message.contains("end"), "{}", error.message);
    assert_eq!(h.keys_of("b"), Vec::<u32>::new());

    // The other way round too: what the new recording saves blocks the old code.
    let mut holder = h.core.soundboards[0].children[0].clone();
    holder.base_mut().keys = vec![207];
    h.run(|core| core.edit_playable(&holder)).unwrap();
    let mut edited = h.core.soundboards[0].children[1].clone();
    edited.base_mut().keys = vec![61007];
    let error = h.run(|core| core.edit_playable(&edited)).unwrap_err();
    assert_eq!(error.code, error_code::HOTKEY_CONFLICT);
}

#[test]
fn a_sound_may_keep_its_own_combination() {
    let mut h = Harness::with(vec![board(
        "board",
        vec![keyed("a", &[29, 37]), sound("b")],
    )]);
    let mut edited = h.core.soundboards[0].children[0].clone();
    edited.base_mut().name = "renamed".to_owned();

    h.run(|core| core.edit_playable(&edited)).unwrap();

    // The combination was its own claim, and nobody else holds it: the rename went
    // through, the keys with it.
    assert_eq!(h.keys_of("a"), [29, 37]);
    assert_eq!(h.core.soundboards[0].children[0].base().name, "renamed");
}

#[test]
fn a_group_is_refused_the_combination_its_own_sound_holds() {
    let mut h = Harness::with(vec![board(
        "board",
        vec![group(
            "g",
            GroupMode::Sequence,
            vec![keyed("c", &[29, 37]), sound("d")],
        )],
    )]);
    let mut edited = h.core.soundboards[0].children[0].clone();
    edited.base_mut().keys = vec![29, 37];

    let error = h.run(|core| core.edit_playable(&edited)).unwrap_err();

    // What sits inside the claim is not part of it: the sound of the group holds the
    // combination, and the sound is named.
    assert_eq!(error.code, error_code::HOTKEY_CONFLICT);
    assert!(error.message.contains("c"), "{}", error.message);
}

#[test]
fn a_combination_a_quick_action_holds_refuses_the_sound() {
    let mut h = Harness::with(vec![board("board", vec![sound("a"), sound("b")])]);
    h.run(|core| {
        core.edit_settings(|settings| {
            settings
                .quick_action_keys
                .insert(ActionName::StopSounds, vec![29, 57]);
        });
    });
    let mut edited = h.core.soundboards[0].children[0].clone();
    edited.base_mut().keys = vec![29, 57];

    let error = h.run(|core| core.edit_playable(&edited)).unwrap_err();

    assert_eq!(error.code, error_code::HOTKEY_CONFLICT);
    assert!(error.message.contains("stopSounds"), "{}", error.message);
    // Nothing moved: the sound is as it was, and the action keeps its keys.
    assert_eq!(h.keys_of("a"), Vec::<u32>::new());
    assert_eq!(
        h.core
            .settings()
            .quick_action_keys
            .get(&ActionName::StopSounds),
        Some(&vec![29, 57])
    );
}

#[test]
fn a_quick_action_windows_refuses_is_taken_back_without_a_write() {
    let mut h = Harness::with(vec![board("board", vec![sound("a"), sound("b")])]);
    h.refuse_hotkeys(&[&[29, 41]]);

    let error = h
        .run(|core| {
            core.save_settings(draft(&[(
                "quickActionKeys",
                json!({"stopSounds": [29, 41]}),
            )]))
        })
        .unwrap_err();

    assert_eq!(error.code, error_code::HOTKEY_UNAVAILABLE);
    assert!(error.retryable, "asking again may make it");
    // The registration was tried before anything was written: the settings are as they
    // were, in memory and on the disk.
    assert!(!h
        .core
        .settings()
        .quick_action_keys
        .contains_key(&ActionName::StopSounds));
    let saved = h.storage.load_settings().unwrap();
    assert!(!saved
        .quick_action_keys
        .contains_key(&ActionName::StopSounds));
    // The refusal is what the window is told of as unavailable.
    assert_eq!(h.core.unavailable_hotkeys(), [vec![29, 41]]);
}

#[test]
fn retry_hotkeys_asks_again_and_says_what_still_refuses() {
    let mut h = Harness::new();
    h.refuse_hotkeys(&[&[29, 42]]);

    h.run(|core| {
        let refused = core.retry_hotkeys();
        assert_eq!(refused, [vec![29, 42]]);
        assert_eq!(core.unavailable_hotkeys(), [vec![29, 42]]);
    });

    // The program that held the keys let go of them: nothing is unavailable any more.
    h.refuse_hotkeys(&[]);
    h.run(|core| assert!(core.retry_hotkeys().is_empty()));
    assert!(h.core.unavailable_hotkeys().is_empty());
}

#[test]
fn the_end_of_a_recording_asks_for_the_registrations_again() {
    let mut h = Harness::new();
    h.refuse_hotkeys(&[&[79]]);
    h.log.clear();

    // What a recorder that gave its session up, and a window that lost the focus, both
    // ask for: the restore of the registrations, and what Windows refused said from the
    // core thread.
    crate::commands::input::refresh_registrations(&h.app);
    h.settle();

    assert!(
        h.log
            .lines()
            .iter()
            .any(|line| line.starts_with("control.update")),
        "the registrations were asked for"
    );
    assert_eq!(h.core.unavailable_hotkeys(), [vec![79]]);
}

#[path = "hotkey_profile_tests.rs"]
mod hotkey_profile_tests;
