//! The state of the application: what every thread shares, and what the core thread owns
//! alone.
//!
//! The settings are shared: every thread reads them from one place, and a change is a copy in
//! memory under a lock that is never held longer. The soundboards, the playback engine and the
//! profile belong to the core thread ([`Core`]): nothing else touches them, everything asks the
//! thread through a [`Message`], and the engines' own events come back to it on the same
//! channel.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};
use std::time::Duration;

use ms_core::models::{
    ActionName, GroupData, KeyRecordingArgs, KeyRecordingSession, PlayableNode, PlaybackStateData,
    SettingsData, SoundData, SoundboardData,
};
use ms_core::playback::{
    AudioDeviceInfo, AudioLaunchItem, DeviceSlot, OutputTargets, PlaybackEvent,
};
use ms_core::ports::{AppEvent, AudioBackend, CoreError, EventSink, InputBackend};
use ms_library::storage::{new_soundboard, Storage};
use ms_library::watcher::{sync_linked_folder, FolderChange, FolderWatcher, DEBOUNCE};
use ms_playback::PlaybackEngine;
use serde::{Deserialize, Serialize};

use crate::events::{ChannelSink, Message};
use crate::ipc::CommandError;
use crate::{tree, tree::Place};

/// What a soundboard is called when nothing was saved yet.
const DEFAULT_SOUNDBOARD_NAME: &str = "Default";

/// What Tauri manages: the one handle every thread reaches the application through.
pub struct AppState(pub Arc<App>);

/// The application as every thread sees it.
pub struct App {
    storage: Storage,
    settings: Arc<RwLock<SettingsData>>,
    /// The saved geometry of the main window, kept apart from the settings (`windowState.json`).
    window_state: RwLock<crate::window::geometry::WindowStateData>,
    core: Sender<Message>,
    audio: Arc<dyn AudioBackend>,
    /// Behind a lock: the input engine is started after the application exists, since its
    /// hotkeys report to it.
    input: RwLock<InputEngine>,
    /// Set once the application is on its way out.
    shutting_down: AtomicBool,
    /// The main window is being destroyed, to leave the room to the tray.
    unloading: AtomicBool,
    /// The window was asked for while it was being unloaded.
    reopen: AtomicBool,
    /// The main window left for the tray, and the exit the runtime asks for when its last
    /// window is destroyed did not come yet. Said where that is still known — when the window
    /// is gone — since [`App::is_unloading`] says nothing any more by then.
    tray_exit: AtomicBool,
    /// The main window is being made, so that a second ask for it while that goes on does not
    /// make another one.
    creating: AtomicBool,
    /// The files of the profile could not all be copied before the migration saw them: none of
    /// them is saved, so that what is on disk stays as the fork left it.
    backup_blocked: bool,
    /// The requests made of the window to hand over what it still holds
    /// ([`App::request_handover`]): the last number handed out.
    handover_requests: AtomicU64,
    /// The request the window answered last ([`App::handed_over`]), and what wakes the ones
    /// who wait for an answer.
    handed_over: Mutex<u64>,
    handover_done: Condvar,
}

impl App {
    /// The application on a profile that is already read, with its engines.
    pub fn new(
        storage: Storage,
        settings: SettingsData,
        core: Sender<Message>,
        audio: Arc<dyn AudioBackend>,
        input: InputEngine,
        backup_blocked: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            storage,
            settings: Arc::new(RwLock::new(settings)),
            window_state: RwLock::new(crate::window::geometry::WindowStateData::default()),
            core,
            audio,
            input: RwLock::new(input),
            shutting_down: AtomicBool::new(false),
            unloading: AtomicBool::new(false),
            reopen: AtomicBool::new(false),
            tray_exit: AtomicBool::new(false),
            creating: AtomicBool::new(false),
            backup_blocked,
            handover_requests: AtomicU64::new(0),
            handed_over: Mutex::new(0),
            handover_done: Condvar::new(),
        })
    }

    /// Whether nothing of the profile is saved: a file of it could not be copied before the
    /// migration, and what is on disk is left as it is.
    pub fn backup_blocked(&self) -> bool {
        self.backup_blocked
    }

    /// The channel to the core thread, for the sink the engines are given.
    pub fn channel(&self) -> Sender<Message> {
        self.core.clone()
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }

    pub fn audio(&self) -> &Arc<dyn AudioBackend> {
        &self.audio
    }

    /// The input engine, which the playback engine holds as `dyn`.
    pub fn input(&self) -> InputEngine {
        Arc::clone(&self.input.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The input engine once its hook is started; until then there is none.
    pub fn set_input(&self, input: InputEngine) {
        *self.input.write().unwrap_or_else(PoisonError::into_inner) = input;
    }

    /// The settings as they are.
    pub fn settings(&self) -> SettingsData {
        self.settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The geometry of the main window as it was last remembered.
    pub fn window_state(&self) -> crate::window::geometry::WindowStateData {
        self.window_state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Replaces the geometry of the main window, for what was read at startup.
    pub fn set_window_state(&self, state: crate::window::geometry::WindowStateData) {
        *self
            .window_state
            .write()
            .unwrap_or_else(PoisonError::into_inner) = state;
    }

    /// Changes the geometry of the main window without telling the core thread: no engine goes
    /// by it. It is written to `windowState.json` before the window leaves for the tray and at
    /// exit.
    pub fn edit_window_state(
        &self,
        change: impl FnOnce(&mut crate::window::geometry::WindowStateData),
    ) {
        change(
            &mut self
                .window_state
                .write()
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// Saves the geometry of the main window, atomically. Nothing is written while the profile
    /// is [`backup_blocked`](App::backup_blocked): the error of that is returned instead.
    pub fn save_window_state(&self) -> Result<(), CoreError> {
        if self.backup_blocked {
            return Err(backup_blocked_error());
        }
        crate::window::geometry::save(&self.storage, &self.window_state())
    }

    /// Changes the settings without telling the core thread: for what no engine goes by.
    pub fn edit_settings(&self, change: impl FnOnce(&mut SettingsData)) {
        change(
            &mut self
                .settings
                .write()
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// Changes the settings and has the core thread bring the engines in line, tell the window,
    /// and save them when `save` is. Returns what the settings are now.
    pub fn change_settings(
        &self,
        save: bool,
        change: impl FnOnce(&mut SettingsData),
    ) -> SettingsData {
        self.edit_settings(change);
        let settings = self.settings();
        self.send(Message::SettingsChanged { save });
        settings
    }

    pub fn send(&self, message: Message) {
        let _ = self.core.send(message);
    }

    /// Puts work on the core thread without waiting for it.
    pub fn post(&self, work: impl FnOnce(&mut Core) + Send + 'static) {
        crate::events::post(&self.core, work);
    }

    /// Has the core thread run `work` and waits for its answer. `Err` when there is no core
    /// thread anymore: the application is exiting.
    pub fn request<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Core) -> T + Send + 'static,
    ) -> Result<T, CommandError> {
        let (answer, received) = std::sync::mpsc::sync_channel(1);
        self.post(move |core| {
            let _ = answer.send(work(core));
        });
        received
            .recv()
            .map_err(|_| CommandError::unknown("the core of the application is gone"))
    }

    /// Says the application is exiting; `false` when that was said before.
    pub fn begin_shutdown(&self) -> bool {
        !self.shutting_down.swap(true, Ordering::SeqCst)
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::SeqCst)
    }

    /// Says the window is being unloaded to the tray; `false` when it already is.
    pub fn begin_unload(&self) -> bool {
        !self.unloading.swap(true, Ordering::SeqCst)
    }

    /// The window is gone. `true` when it was unloaded to the tray, and not closed for good.
    pub fn end_unload(&self) -> bool {
        self.unloading.swap(false, Ordering::SeqCst)
    }

    pub fn is_unloading(&self) -> bool {
        self.unloading.load(Ordering::SeqCst)
    }

    pub fn request_reopen(&self) {
        self.reopen.store(true, Ordering::SeqCst);
    }

    pub fn take_reopen(&self) -> bool {
        self.reopen.swap(false, Ordering::SeqCst)
    }

    /// The main window is gone to the tray: the exit the runtime asks for next, for its last
    /// window being destroyed, is that leaving.
    pub fn expect_tray_exit(&self) {
        self.tray_exit.store(true, Ordering::SeqCst);
    }

    /// Whether the exit asked for is the window's leaving for the tray. `true` once: the ask
    /// that comes after is one to end the application on.
    pub fn take_tray_exit(&self) -> bool {
        self.tray_exit.swap(false, Ordering::SeqCst)
    }

    /// Says the main window is being made; `false` when it already is, and the one asking is
    /// to wait for it instead.
    pub fn begin_create(&self) -> bool {
        !self.creating.swap(true, Ordering::SeqCst)
    }

    /// The main window was made, or could not be: another ask for it makes one again.
    pub fn end_create(&self) {
        self.creating.store(false, Ordering::SeqCst);
    }

    /// Whether the main window is being made. Its first size and move events are no geometry of
    /// the user to remember: the saved geometry is being put back then.
    pub fn is_creating(&self) -> bool {
        self.creating.load(Ordering::SeqCst)
    }

    /// Numbers a request to the window to hand over what it still holds before it goes away
    /// (`window::flush`): the request goes out under its number, and the window answers with
    /// the same.
    pub fn request_handover(&self) -> u64 {
        self.handover_requests.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// The window handed over what it held, as `request` asked of it (`flush_completed`).
    pub fn handed_over(&self, request: u64) {
        {
            let mut answered = self
                .handed_over
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *answered = (*answered).max(request);
        }
        self.handover_done.notify_all();
    }

    /// Waits until the window answered `request`, for at most `timeout`. `false` when it did
    /// not in time: a window that has nothing to answer with is not waited for for good.
    pub fn wait_for_handover(&self, request: u64, timeout: Duration) -> bool {
        let answered = self
            .handed_over
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (answered, _) = self
            .handover_done
            .wait_timeout_while(answered, timeout, |answered| *answered < request)
            .unwrap_or_else(PoisonError::into_inner);
        *answered >= request
    }
}

/// The input engine behind the port, as the playback engine holds it.
pub type InputEngine = Arc<dyn InputBackend>;

/// What the application asks of the input engine beyond [`InputBackend`].
pub trait InputControl: Send + Sync {
    /// Hands the settings and the soundboards to the hotkey dispatcher, and says whether
    /// hotkeys fire on release.
    fn update(&self, settings: &SettingsData, soundboards: &[SoundboardData]);

    /// Stops the keyboard hook and waits for its threads. Keys pressed from here on set
    /// nothing off.
    fn stop(&self);
}

/// What the application asks of the input engine beyond the port: the settings and the soundboards
/// of the hotkeys, and the stop of the hook at exit.
pub type HotkeyControl = Arc<dyn InputControl>;

/// A copy that plays, as the window names it (`PlayingInstance`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayingCopy {
    pub uuid: String,
    pub instance_id: String,
}

/// The event of a quick action that toggles, for what the state is now.
pub(crate) fn toggle_event(action: ActionName, on: bool) -> AppEvent {
    match action {
        ActionName::ToggleKeybinds => AppEvent::KeybindsStateChanged(on),
        ActionName::ToggleSoundOverlap => AppEvent::OverlapSoundsStateChanged(on),
        ActionName::ToggleSoundLooping => AppEvent::LoopSoundsChanged(on),
        other => AppEvent::PlayError(format!("{other:?} is not a toggle")),
    }
}

/// Puts back what a change of the settings moved, from what they were before it to what they
/// are after it. What is the same in both was not the change's to move and is left as it is.
pub(crate) fn undo_change(
    settings: &mut SettingsData,
    before: &SettingsData,
    after: &SettingsData,
) {
    macro_rules! undo {
        ($($field:ident),* $(,)?) => {$(
            if after.$field != before.$field {
                settings.$field = before.$field.clone();
            }
        )*};
    }
    undo!(
        close_action,
        minimize_to_taskbar,
        start_on_windows_login,
        start_minimized_to_tray,
        main_device,
        secondary_device,
        main_device_volume,
        secondary_device_volume,
        selected_soundboard,
        selected_soundboard_uuid,
        latest_log_viewed,
        show_sound_drag_tutorial,
        sounds_location,
        ptt_keys,
        process_keys_on_release,
        locale,
        theme,
        zoom_factor,
        updates,
    );
    // The quick actions go by key: only the ones this change moved are put back, and what a
    // hotkey toggled for another action meanwhile stays.
    for action in ActionName::ALL {
        if after.quick_action_states.get(&action) != before.quick_action_states.get(&action) {
            undo_key(
                &mut settings.quick_action_states,
                action,
                before.quick_action_states.get(&action),
            );
        }
        if after.quick_action_keys.get(&action) != before.quick_action_keys.get(&action) {
            undo_key(
                &mut settings.quick_action_keys,
                action,
                before.quick_action_keys.get(&action),
            );
        }
    }
}

/// Puts back what a quick action had in `before`: the value, or nothing when it had none.
fn undo_key<V: Clone>(
    settings: &mut BTreeMap<ActionName, V>,
    action: ActionName,
    before: Option<&V>,
) {
    match before {
        Some(value) => {
            settings.insert(action, value.clone());
        }
        None => {
            settings.remove(&action);
        }
    }
}

/// A soundboard's linked folder under watch.
pub(crate) struct LinkedWatcher {
    folder: PathBuf,
    _watcher: FolderWatcher,
}

/// The error of a save that is not made: a file of the profile could not be copied before the
/// migration, and what is on disk is left as it is. See [`App::backup_blocked`].
pub(crate) fn backup_blocked_error() -> CoreError {
    CoreError::Io(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "profile saving is disabled because the pre-migration backup failed",
    ))
}

/// What the core thread owns: the soundboards, the playback engine, and the profile.
pub struct Core {
    pub(crate) settings: Arc<RwLock<SettingsData>>,
    pub(crate) sender: Sender<Message>,
    pub(crate) storage: Storage,
    pub(crate) soundboards: Vec<SoundboardData>,
    pub(crate) engine: PlaybackEngine,
    pub(crate) audio: Arc<dyn AudioBackend>,
    pub(crate) control: HotkeyControl,
    engine_sink: Arc<dyn EventSink>,
    /// The copies that play, as the window needs them named when it is created again.
    pub(crate) playing: Vec<PlayingCopy>,
    pub(crate) watchers: Vec<LinkedWatcher>,
    /// Whether the playback progress moved on and is not on disk yet.
    progress_dirty: bool,
    /// See [`App::backup_blocked`]: while it is, no file of the profile is written.
    pub(crate) backup_blocked: bool,
    /// The originals of moved files of imports that are not on disk yet: they go with the
    /// save that succeeds, so that a source is never lost with the library change.
    pub(crate) pending_source_deletes: Vec<ms_library::importer::PendingSourceDelete>,
    /// The imports that are under way, by operation id: a request that comes again with the
    /// same id while the first is not done is refused, and imports nothing twice.
    pub(crate) in_flight_imports: HashMap<String, ImportFingerprint>,
    /// The persisted import journal: unfinished operations (never evicted) and completed results
    /// (bounded by `MAX_REMEMBERED_IMPORTS`), stored in `ImportOperations.json`.
    pub(crate) import_journal: PersistedImportJournal,
    /// What a test has another thread do while the settings are being saved.
    #[cfg(test)]
    pub(crate) before_settings_save: Option<Box<dyn Fn() + Send>>,
    /// What a test has the core do once an import is reserved by its operation id, before any
    /// file is touched.
    #[cfg(test)]
    pub(crate) after_import_reserved: Option<Box<dyn Fn() + Send>>,
    /// What a test has the core do once an import is staged on disk, before it is committed.
    #[cfg(test)]
    pub(crate) after_import_staged: Option<Box<dyn Fn() + Send>>,
    /// What a test has the core do right after `Soundboards.json` is written during an import,
    /// before source cleanup or returning the result.
    #[cfg(test)]
    pub(crate) after_library_saved: Option<Box<dyn Fn() + Send>>,
}

/// How many completed imports are remembered by their operation id.
const MAX_REMEMBERED_IMPORTS: usize = 64;

/// What an import consists of, for its operation id: an id that comes again must come with
/// the same import, or it is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportFingerprint {
    /// The uuid and the file of every sound, in order.
    sounds: Vec<(String, PathBuf)>,
    destination_id: Option<String>,
    move_file: bool,
    start_index: Option<usize>,
}

/// The state of an unfinished import in `ImportOperations.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum UnfinishedImportState {
    /// Durably recorded before any file is created or moved.
    Pending,
    /// Durably recorded after staging finished, before commit completed.
    Staged {
        imported: crate::commands::library::Imported,
    },
}

/// An import operation that has not completed or been cancelled. Stored separately from
/// `completed` so it is never evicted by `MAX_REMEMBERED_IMPORTS`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnfinishedImport {
    pub(crate) operation_id: String,
    pub(crate) fingerprint: ImportFingerprint,
    pub(crate) playables: Vec<SoundData>,
    pub(crate) destination_id: Option<String>,
    pub(crate) move_file: bool,
    pub(crate) start_index: Option<usize>,
    pub(crate) state: UnfinishedImportState,
}

/// A completed import result remembered for idempotent retries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompletedImport {
    pub(crate) operation_id: String,
    pub(crate) fingerprint: ImportFingerprint,
    pub(crate) result: crate::commands::library::AddSoundsResult,
}

/// The persisted contents of `ImportOperations.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PersistedImportJournal {
    #[serde(default)]
    pub(crate) unfinished: Vec<UnfinishedImport>,
    #[serde(default)]
    pub(crate) completed: Vec<CompletedImport>,
}

/// What the UI receives for each unfinished import detected at startup (`IUnfinishedImport`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnfinishedImportView {
    pub operation_id: String,
    pub playables: Vec<SoundData>,
    pub destination_id: Option<String>,
    pub move_file: bool,
    pub start_index: Option<usize>,
    pub staged: bool,
}

/// What [`Core::begin_import`] tells `add_sounds_on` to do.
pub(crate) enum ImportAction {
    Proceed(PathBuf),
    AlreadyCompleted(crate::commands::library::AddSoundsResult),
    RecoverStaged(crate::commands::library::Imported),
}

impl ImportFingerprint {
    pub(crate) fn new(
        playables: &[SoundData],
        destination_id: Option<&str>,
        move_file: bool,
        start_index: Option<usize>,
    ) -> Self {
        Self {
            sounds: playables
                .iter()
                .map(|sound| (sound.base.uuid.clone(), sound.path.clone()))
                .collect(),
            destination_id: destination_id.map(str::to_owned),
            move_file,
            start_index,
        }
    }
}

impl Core {
    pub fn new(
        app: &App,
        soundboards: Vec<SoundboardData>,
        playback_state: PlaybackStateData,
        control: HotkeyControl,
    ) -> Self {
        let engine_sink: Arc<dyn EventSink> = Arc::new(ChannelSink(app.channel()));
        let engine = PlaybackEngine::restore(
            Arc::clone(app.audio()),
            app.input(),
            engine_sink.clone(),
            playback_state,
        );
        let import_journal = app
            .storage()
            .load_import_operations::<PersistedImportJournal>()
            .unwrap_or_else(|error| {
                log::warn!("ImportOperations.json could not be read: {error}");
                PersistedImportJournal::default()
            });
        Self {
            settings: Arc::clone(&app.settings),
            sender: app.channel(),
            storage: app.storage().clone(),
            soundboards,
            engine,
            audio: Arc::clone(app.audio()),
            control,
            engine_sink,
            playing: Vec::new(),
            watchers: Vec::new(),
            progress_dirty: false,
            backup_blocked: app.backup_blocked(),
            pending_source_deletes: Vec::new(),
            in_flight_imports: HashMap::new(),
            import_journal,
            #[cfg(test)]
            before_settings_save: None,
            #[cfg(test)]
            after_import_reserved: None,
            #[cfg(test)]
            after_import_staged: None,
            #[cfg(test)]
            after_library_saved: None,
        }
    }

    pub fn settings(&self) -> SettingsData {
        self.settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The index of the current soundboard, by its uuid where the settings have one: a move or
    /// a deletion of another soundboard does not make the index point at another one. The first
    /// one when the settings point past the list.
    pub fn current_index(&self) -> usize {
        self.settings().selected_soundboard_index(&self.soundboards)
    }

    pub fn current_soundboard(&self) -> Option<&SoundboardData> {
        self.soundboards.get(self.current_index())
    }

    /// Raises an event: it reaches the window through the event loop, in its turn.
    pub(crate) fn emit(&self, event: AppEvent) {
        self.engine_sink.emit(event);
    }

    /// The soundboard as the window receives it, with the progress of its groups as the
    /// engine holds it.
    pub(crate) fn board_data(&self, index: usize) -> Option<SoundboardData> {
        let board = self.soundboards.get(index)?;
        let mut board = board.clone();
        board.children = board
            .children
            .iter()
            .map(|child| self.with_progress(child))
            .collect();
        Some(board)
    }

    /// The playable as the window receives it: a group with the progress the engine holds,
    /// which is the source of truth.
    pub(crate) fn with_progress(&self, playable: &PlayableNode) -> PlayableNode {
        match playable {
            PlayableNode::Sound(_) => playable.clone(),
            PlayableNode::Group(group) => PlayableNode::Group(GroupData {
                progress: self.engine.progress_view(&group.base.uuid),
                children: group
                    .children
                    .iter()
                    .map(|child| self.with_progress(child))
                    .collect(),
                ..group.clone()
            }),
        }
    }

    /// Whether a copy of the playable, or of anything nested in it, plays.
    pub(crate) fn is_playing(&self, playable: &PlayableNode) -> bool {
        match playable {
            PlayableNode::Sound(sound) => {
                self.engine.get_playing_instance_count(&sound.base.uuid) > 0
            }
            PlayableNode::Group(group) => group.children.iter().any(|child| self.is_playing(child)),
        }
    }

    /// The items of a container as the window receives them (`IPlayableArgs`).
    pub(crate) fn items_of(&self, place: &Place) -> Vec<PlayableView> {
        let linked = self
            .soundboards
            .get(place.board)
            .is_some_and(|board| board.linked_folder.is_some());
        let Some(children) = tree::children(place, &self.soundboards) else {
            return Vec::new();
        };
        children
            .iter()
            .map(|playable| PlayableView {
                data: self.with_progress(playable),
                is_playing: self.is_playing(playable),
                is_in_linked_soundboard: linked,
            })
            .collect()
    }

    /// What the core thread does with an event before it goes to the window: the reports of
    /// the audio engine are the playback engine's to deal with, and what plays is written down.
    pub(crate) fn take_note_of(&mut self, event: &AppEvent) {
        match event {
            AppEvent::Playback(report) => {
                self.engine.handle_event(report);
                if let PlaybackEvent::Ended { instance_id }
                | PlaybackEvent::Failed { instance_id, .. } = report
                {
                    self.playing
                        .retain(|copy| copy.instance_id != instance_id.0);
                }
            }
            AppEvent::Play(args) => {
                self.playing
                    .extend(args.data.sounds.iter().map(|sound| PlayingCopy {
                        uuid: sound.uuid.0.clone(),
                        instance_id: sound.instance_id.0.clone(),
                    }))
            }
            AppEvent::Stop(uuid) => self.playing.retain(|copy| copy.uuid != uuid.0),
            _ => {}
        }
    }

    /// Persists `import_journal` atomically. Returns an error when the journal cannot be written
    /// so callers can abort before touching any audio files.
    fn save_import_journal(&self) -> Result<(), CommandError> {
        if self.backup_blocked {
            return Err(CommandError::library_save_failed(backup_blocked_error()));
        }
        self.storage
            .save_import_operations(&self.import_journal)
            .map_err(CommandError::library_save_failed)
    }

    /// Unfinished imports detected in the journal (excluding those currently running in-flight),
    /// returned to the UI at startup so the user can consciously resume or cancel them.
    pub fn unfinished_imports_view(&self) -> Vec<UnfinishedImportView> {
        self.import_journal
            .unfinished
            .iter()
            .filter(|op| !self.in_flight_imports.contains_key(&op.operation_id))
            .map(|op| UnfinishedImportView {
                operation_id: op.operation_id.clone(),
                playables: op.playables.clone(),
                destination_id: op.destination_id.clone(),
                move_file: op.move_file,
                start_index: op.start_index,
                staged: matches!(op.state, UnfinishedImportState::Staged { .. }),
            })
            .collect()
    }

    /// Explicitly cancels an unfinished import, removing it from the journal. Only removes a
    /// staged destination file when the sound is not in the library, the original still matches
    /// its recorded identity, and the destination still matches `dest_identity`.
    pub fn cancel_unfinished_import(&mut self, operation_id: &str) -> Result<(), CommandError> {
        if self.in_flight_imports.contains_key(operation_id) {
            return Err(CommandError::unknown(
                "import with this operationId is currently in progress",
            ));
        }
        let Some(index) = self
            .import_journal
            .unfinished
            .iter()
            .position(|op| op.operation_id == operation_id)
        else {
            return Ok(());
        };
        let removed = self.import_journal.unfinished.remove(index);
        if let Err(error) = self.save_import_journal() {
            self.import_journal.unfinished.insert(index, removed);
            return Err(error);
        }
        if let UnfinishedImportState::Staged { imported } = &removed.state {
            if !self.staged_already_committed(imported) {
                for entry in &imported.pending_deletes {
                    if let Err(error) = ms_library::importer::rollback_staged_destination(entry) {
                        log::warn!(
                            "Staged destination \"{}\" was kept on cancel: {error}",
                            entry.destination.display()
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// Checks whether any sound in `self.soundboards` currently references `path`.
    fn library_references_path(&self, path: &Path) -> bool {
        fn node_references(node: &PlayableNode, key: &Path) -> bool {
            match node {
                PlayableNode::Sound(sound) => ms_library::paths::path_key(&sound.path) == key,
                PlayableNode::Group(group) => group
                    .children
                    .iter()
                    .any(|child| node_references(child, key)),
            }
        }
        let key = ms_library::paths::path_key(path);
        self.soundboards.iter().any(|board| {
            board
                .children
                .iter()
                .any(|child| node_references(child, &key))
        })
    }

    /// Checks whether a previously staged import was already committed to `self.soundboards`.
    fn staged_already_committed(&self, imported: &crate::commands::library::Imported) -> bool {
        if imported.sounds.is_empty() && imported.unpacked.is_empty() {
            return false;
        }
        let sounds_present = imported
            .sounds
            .iter()
            .all(|sound| tree::find(&self.soundboards, &sound.base.uuid).is_some());
        let boards_present = imported.unpacked.iter().all(|board| {
            self.soundboards
                .iter()
                .any(|existing| existing.base.uuid == board.base.uuid)
        });
        sounds_present && boards_present
    }

    /// Verifies that every staged destination file still exists and matches its recorded identity,
    /// confirming that this import owns the staged files before recovering from a crash.
    fn verify_staged_files(
        imported: &crate::commands::library::Imported,
    ) -> Result<(), CommandError> {
        for entry in &imported.pending_deletes {
            let expected = entry.dest_identity.ok_or_else(|| {
                CommandError::unknown("staged destination identity unavailable for recovery")
            })?;
            let file = std::fs::File::open(&entry.destination).map_err(|error| {
                CommandError::unknown(format!("staged import file missing on retry: {error}"))
            })?;
            let actual = ms_library::importer::FileIdentity::of(&file).map_err(|error| {
                CommandError::unknown(format!("staged destination identity unavailable: {error}"))
            })?;
            if actual != expected {
                return Err(CommandError::unknown(
                    "staged import destination changed before retry",
                ));
            }
        }
        Ok(())
    }

    /// Checks whether a new import request overlaps with an unfinished operation of a different
    /// `operationId` (matching sound UUID, or matching source path when both move files).
    fn find_overlapping_unfinished(
        &self,
        operation_id: Option<&str>,
        playables: &[SoundData],
        move_file: bool,
    ) -> Option<&UnfinishedImport> {
        for unfinished in &self.import_journal.unfinished {
            if operation_id == Some(unfinished.operation_id.as_str()) {
                continue;
            }
            let uuid_overlap = playables.iter().any(|sound| {
                unfinished
                    .fingerprint
                    .sounds
                    .iter()
                    .any(|(uuid, _)| uuid == &sound.base.uuid)
            });
            let move_path_overlap = move_file
                && unfinished.move_file
                && playables.iter().any(|sound| {
                    let key = ms_library::paths::path_key(&sound.path);
                    unfinished
                        .fingerprint
                        .sounds
                        .iter()
                        .any(|(_, path)| ms_library::paths::path_key(path) == key)
                });
            if uuid_overlap || move_path_overlap {
                return Some(unfinished);
            }
        }
        None
    }

    /// Reserves an import by its operation id and durably records `Pending` intent before any
    /// file is touched.
    pub(crate) fn begin_import(
        &mut self,
        operation_id: Option<&str>,
        fingerprint: &ImportFingerprint,
        playables: &[SoundData],
        destination_id: Option<&str>,
        move_file: bool,
        start_index: Option<usize>,
    ) -> Result<ImportAction, CommandError> {
        if let Some(id) = operation_id {
            if let Some(under_way) = self.in_flight_imports.get(id) {
                return Err(if under_way == fingerprint {
                    CommandError::unknown("import with this operationId is already in progress")
                } else {
                    CommandError::unknown("operationId reused with different import payload")
                });
            }
            if let Some(completed) = self
                .import_journal
                .completed
                .iter()
                .rev()
                .find(|op| op.operation_id == id)
            {
                return if &completed.fingerprint == fingerprint {
                    Ok(ImportAction::AlreadyCompleted(completed.result.clone()))
                } else {
                    Err(CommandError::unknown(
                        "operationId reused with different import payload",
                    ))
                };
            }
            if let Some(index) = self
                .import_journal
                .unfinished
                .iter()
                .rposition(|op| op.operation_id == id)
            {
                if &self.import_journal.unfinished[index].fingerprint != fingerprint {
                    return Err(CommandError::unknown(
                        "operationId reused with different import payload",
                    ));
                }
                match self.import_journal.unfinished[index].state.clone() {
                    UnfinishedImportState::Pending => {
                        let location = self.prepare_add_sounds(destination_id)?;
                        if move_file {
                            // If a crash happened mid-staging before `Staged` was written, a file
                            // with the target name may already exist without confirmed ownership.
                            for sound in playables {
                                if let Some(name) = sound.path.file_name() {
                                    let candidate = location.join(name);
                                    if ms_library::paths::path_key(&sound.path)
                                        != ms_library::paths::path_key(&candidate)
                                        && candidate.exists()
                                        && !self.library_references_path(&candidate)
                                    {
                                        return Err(CommandError::unknown(format!(
                                            "unfinished import \"{id}\" was interrupted during file staging; cancel it or inspect \"{}\" before retrying",
                                            candidate.display()
                                        )));
                                    }
                                }
                            }
                        }
                        self.in_flight_imports
                            .insert(id.to_owned(), fingerprint.clone());
                        #[cfg(test)]
                        if let Some(hook) = &self.after_import_reserved {
                            hook();
                        }
                        return Ok(ImportAction::Proceed(location));
                    }
                    UnfinishedImportState::Staged { imported } => {
                        if self.staged_already_committed(&imported) {
                            let dest_id =
                                self.import_journal.unfinished[index].destination_id.clone();
                            let container_uuid =
                                if imported.sounds.is_empty() && !imported.unpacked.is_empty() {
                                    imported
                                        .unpacked
                                        .last()
                                        .map(|b| b.base.uuid.clone())
                                        .unwrap_or_default()
                                } else {
                                    imported
                                        .sounds
                                        .first()
                                        .and_then(|sound| {
                                            tree::find(&self.soundboards, &sound.base.uuid)
                                        })
                                        .and_then(|place| {
                                            place.parent().and_then(|parent| {
                                                crate::commands::library::container_uuid(
                                                    &self.soundboards,
                                                    &parent,
                                                )
                                            })
                                        })
                                        .or(dest_id)
                                        .unwrap_or_default()
                                };
                            let cleanup_failures = self.delete_sources(&imported.pending_deletes);
                            let result = crate::commands::library::AddSoundsResult::Saved {
                                container_uuid,
                                cleanup_failures,
                            };
                            self.import_journal.unfinished.remove(index);
                            self.push_completed_import(CompletedImport {
                                operation_id: id.to_owned(),
                                fingerprint: fingerprint.clone(),
                                result: result.clone(),
                            });
                            if let Err(error) = self.save_import_journal() {
                                log::warn!(
                                    "ImportOperations.json could not be updated after recovery: {error}"
                                );
                            }
                            return Ok(ImportAction::AlreadyCompleted(result));
                        }
                        Self::verify_staged_files(&imported)?;
                        self.in_flight_imports
                            .insert(id.to_owned(), fingerprint.clone());
                        #[cfg(test)]
                        if let Some(hook) = &self.after_import_reserved {
                            hook();
                        }
                        return Ok(ImportAction::RecoverStaged(imported));
                    }
                }
            }
        }

        // Refuse a new operation that overlaps an unfinished one before creating any new file.
        if let Some(conflict) = self.find_overlapping_unfinished(operation_id, playables, move_file)
        {
            return Err(CommandError::unknown(format!(
                "conflict with unfinished import \"{}\": resume or cancel it first",
                conflict.operation_id
            )));
        }

        // Even when an operationId was evicted (or omitted), reject duplicate UUIDs before
        // staging any file on disk so no orphaned copy is created.
        for sound in playables {
            if tree::find(&self.soundboards, &sound.base.uuid).is_some() {
                return Err(CommandError::unknown(format!(
                    "duplicate sound uuid: {}",
                    sound.base.uuid
                )));
            }
        }

        let location = self.prepare_add_sounds(destination_id)?;

        if let Some(id) = operation_id {
            // Durably record `Pending` intent before touching any audio file on disk.
            self.import_journal.unfinished.push(UnfinishedImport {
                operation_id: id.to_owned(),
                fingerprint: fingerprint.clone(),
                playables: playables.to_vec(),
                destination_id: destination_id.map(str::to_owned),
                move_file,
                start_index,
                state: UnfinishedImportState::Pending,
            });
            if let Err(error) = self.save_import_journal() {
                self.import_journal
                    .unfinished
                    .retain(|op| op.operation_id != id);
                return Err(error);
            }
            self.in_flight_imports
                .insert(id.to_owned(), fingerprint.clone());
            #[cfg(test)]
            if let Some(hook) = &self.after_import_reserved {
                hook();
            }
        }
        Ok(ImportAction::Proceed(location))
    }

    fn push_completed_import(&mut self, entry: CompletedImport) {
        self.import_journal
            .completed
            .retain(|op| op.operation_id != entry.operation_id);
        if self.import_journal.completed.len() >= MAX_REMEMBERED_IMPORTS {
            self.import_journal.completed.remove(0);
        }
        self.import_journal.completed.push(entry);
    }

    /// Records a staged import in `ImportOperations.json` before `commit_add_sounds`, so a crash
    /// between staging and commit can recover without duplicating files. Returns an error if the
    /// journal cannot be persisted.
    pub(crate) fn record_staged_import(
        &mut self,
        operation_id: Option<&str>,
        imported: &crate::commands::library::Imported,
    ) -> Result<(), CommandError> {
        if let Some(id) = operation_id {
            if let Some(entry) = self
                .import_journal
                .unfinished
                .iter_mut()
                .find(|op| op.operation_id == id)
            {
                let previous = std::mem::replace(
                    &mut entry.state,
                    UnfinishedImportState::Staged {
                        imported: imported.clone(),
                    },
                );
                if let Err(error) = self.save_import_journal() {
                    if let Some(entry) = self
                        .import_journal
                        .unfinished
                        .iter_mut()
                        .find(|op| op.operation_id == id)
                    {
                        entry.state = previous;
                    }
                    self.in_flight_imports.remove(id);
                    return Err(error);
                }
            }
        }
        #[cfg(test)]
        if let Some(hook) = &self.after_import_staged {
            hook();
        }
        Ok(())
    }

    /// Ends the reservation of an import by its operation id, however it went. An import that
    /// completed (saved or moveFailed) moves from `unfinished` to `completed`; `SaveFailed` keeps
    /// the `Staged` record in `unfinished` for recovery; a hard error clears `Pending` (but keeps
    /// `Staged` so staged files are never orphaned).
    pub(crate) fn finish_import(
        &mut self,
        operation_id: Option<&str>,
        fingerprint: ImportFingerprint,
        result: Option<&crate::commands::library::AddSoundsResult>,
    ) {
        let Some(id) = operation_id else {
            return;
        };
        self.in_flight_imports.remove(id);
        let Some(result) = result else {
            let before = self.import_journal.unfinished.len();
            self.import_journal.unfinished.retain(|op| {
                op.operation_id != id || matches!(op.state, UnfinishedImportState::Staged { .. })
            });
            if self.import_journal.unfinished.len() != before {
                if let Err(error) = self.save_import_journal() {
                    log::warn!("ImportOperations.json could not be updated after failure: {error}");
                }
            }
            return;
        };
        if matches!(
            result,
            crate::commands::library::AddSoundsResult::SaveFailed { .. }
        ) {
            return;
        }
        self.import_journal
            .unfinished
            .retain(|op| op.operation_id != id);
        self.push_completed_import(CompletedImport {
            operation_id: id.to_owned(),
            fingerprint,
            result: result.clone(),
        });
        if let Err(error) = self.save_import_journal() {
            log::warn!("ImportOperations.json could not be saved after completion: {error}");
        }
    }

    /// Saves the playback progress when it moved on. Called after every message the core
    /// thread handled, so that a change is never long on its way to the disk.
    pub fn persist_progress(&mut self) {
        if self.engine.take_state_changes() {
            self.progress_dirty = true;
        }
        if !self.progress_dirty || self.backup_blocked {
            return;
        }
        match self
            .storage
            .save_playback_state(self.engine.playback_state())
        {
            Ok(()) => self.progress_dirty = false,
            Err(error) => log::error!("playbackState.json could not be saved: {error}"),
        }
    }

    /// Changes the settings on the core thread: the engines are brought in line and the window
    /// told, and the settings are saved first when `save` is. When that save fails, the
    /// settings are as they were and the error is returned. Only what the change moved is put
    /// back: the settings are shared, and a hotkey may have toggled a quick action while the
    /// file was being written. That toggle is not undone with the change.
    pub fn set_settings(
        &mut self,
        save: bool,
        change: impl FnOnce(&mut SettingsData),
    ) -> Result<(), CoreError> {
        let before = self.settings();
        self.edit_settings(change);
        if save {
            let after = self.settings();
            #[cfg(test)]
            if let Some(hook) = &self.before_settings_save {
                hook();
            }
            if let Err(error) = self.save_settings_file(&after) {
                self.edit_settings(|settings| undo_change(settings, &before, &after));
                return Err(error);
            }
        }
        self.settings_applied();
        Ok(())
    }

    /// Changes the settings from the core thread, without saving or telling anyone: for what
    /// only the engines of the hotkeys go by, and the caller brings in line.
    pub(crate) fn edit_settings(&self, change: impl FnOnce(&mut SettingsData)) {
        change(
            &mut self
                .settings
                .write()
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// What follows a change of the settings wherever it came from: the engines read them, and
    /// the window is told.
    pub fn settings_applied(&mut self) {
        let settings = self.settings();
        self.engine.set_settings(&settings);
        self.audio
            .set_loop(settings.action_is_on(ActionName::ToggleSoundLooping));
        self.control.update(&settings, &self.soundboards);
        self.emit(AppEvent::SettingsChanged(settings));
    }

    /// The message that the settings changed on another thread.
    pub fn settings_changed(&mut self, save: bool) {
        if save {
            if let Err(error) = self.save_settings_file(&self.settings()) {
                log::error!("Settings.json could not be saved: {error}");
            }
        }
        self.settings_applied();
    }

    /// What every change of the soundboards ends with: the playback engine and the hotkeys
    /// see the new trees, and every linked folder has its watcher.
    pub(crate) fn library_changed(&mut self) {
        self.engine.sync(&self.soundboards);
        self.control.update(&self.settings(), &self.soundboards);
        self.reconcile_watchers();
    }

    /// Saves `Settings.json`. Nothing is written while the profile is [`backup_blocked`]: the
    /// error of that is returned instead.
    ///
    /// [`backup_blocked`]: App::backup_blocked
    pub(crate) fn save_settings_file(&self, settings: &SettingsData) -> Result<(), CoreError> {
        if self.backup_blocked {
            return Err(backup_blocked_error());
        }
        self.storage.save_settings(settings)
    }

    /// Saves the soundboards, whole or not at all. Nothing is written while the profile is
    /// [`backup_blocked`]: the error of that is returned instead.
    ///
    /// [`backup_blocked`]: App::backup_blocked
    pub(crate) fn save_library(&self) -> Result<(), CoreError> {
        if self.backup_blocked {
            return Err(backup_blocked_error());
        }
        self.storage.save_soundboards(&self.soundboards)
    }

    /// Changes the soundboards all at once or not at all. The edit is made to a copy, the copy
    /// is checked and written to the disk, and only then is it what the core holds, with the
    /// engines brought in line. Nothing is told to anyone in between: when the edit, the check
    /// or the save fails, the soundboards are as they were, nothing was emitted, and the error
    /// is returned for the caller to raise nothing.
    pub(crate) fn commit_library_mutation<T>(
        &mut self,
        mutate: impl FnOnce(&mut Vec<SoundboardData>) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        self.commit_library_mutation_then(mutate, |_, _| ())
    }

    /// As [`Core::commit_library_mutation`], with `after_save` run once the saved soundboards are
    /// what the core holds, before the engines are brought in line. Whatever it emits thus comes
    /// before the library change.
    pub(crate) fn commit_library_mutation_then<T>(
        &mut self,
        mutate: impl FnOnce(&mut Vec<SoundboardData>) -> Result<T, CoreError>,
        after_save: impl FnOnce(&mut Self, &T),
    ) -> Result<T, CoreError> {
        if self.backup_blocked {
            return Err(backup_blocked_error());
        }
        let mut draft = self.soundboards.clone();
        let value = mutate(&mut draft)?;
        // An edit never brings a duplicate UUID into a library that has none. One that already
        // has is not stopped by that: the edit may well be what takes the duplicate out.
        if crate::tree::verify_unique_uuids(&self.soundboards).is_ok() {
            crate::tree::verify_unique_uuids(&draft)?;
        }
        self.storage.save_soundboards(&draft)?;
        self.soundboards = draft;
        after_save(self, &value);
        self.library_changed();
        Ok(value)
    }

    /// Makes the soundboard at `index` the current one, in line with its linked folder. The
    /// window is told; whether the folder changed anything is returned, for the caller to
    /// save. `false` when there is no such soundboard, and the window hears nothing.
    pub(crate) fn select_soundboard(&mut self, index: usize) -> bool {
        let Some(board) = self.soundboards.get_mut(index) else {
            return false;
        };
        let changed = sync_linked_folder(board);
        if let Some(board) = self.board_data(index) {
            self.emit(AppEvent::CurrentSoundboardChanged(board));
        }
        changed
    }

    /// What the application starts with, on the core thread: the engines are given the
    /// settings and the soundboards, every linked folder is watched, and the soundboard of the
    /// settings is in line with its folder.
    pub fn start(&mut self) {
        let settings = self.settings();
        self.engine.set_settings(&settings);
        self.audio
            .set_loop(settings.action_is_on(ActionName::ToggleSoundLooping));
        self.engine.sync(&self.soundboards);
        self.control.update(&settings, &self.soundboards);
        self.reconcile_watchers();
        if self.select_soundboard(self.current_index()) {
            if let Err(error) = self.save_library() {
                log::error!("Soundboards.json could not be saved: {error}");
            }
        }
    }

    /// Watches every folder a soundboard is linked to, and nothing else.
    pub(crate) fn reconcile_watchers(&mut self) {
        let linked: Vec<PathBuf> = self
            .soundboards
            .iter()
            .filter_map(|board| board.linked_folder.clone())
            .collect();
        self.watchers.retain(|watcher| {
            linked
                .iter()
                .any(|folder| same_folder(folder, &watcher.folder))
        });
        for folder in &linked {
            if self
                .watchers
                .iter()
                .any(|watcher| same_folder(&watcher.folder, folder))
            {
                continue;
            }
            let (sender, watched) = (self.sender.clone(), folder.clone());
            match FolderWatcher::start(folder, DEBOUNCE, move |changes| {
                for change in &changes {
                    if let FolderChange::Failed(reason) = change {
                        log::warn!(
                            "The linked folder {} is no longer watched: {reason}",
                            watched.display()
                        );
                    }
                }
                let watched = watched.clone();
                crate::events::post(&sender, move |core| core.linked_folder_changed(&watched));
            }) {
                Ok(watcher) => self.watchers.push(LinkedWatcher {
                    folder: folder.clone(),
                    _watcher: watcher,
                }),
                Err(error) => log::warn!(
                    "The linked folder {} is not watched: {error}",
                    folder.display()
                ),
            }
        }
    }

    /// A linked folder changed on disk: the soundboards linked to it follow it, and the window
    /// hears of it.
    pub(crate) fn linked_folder_changed(&mut self, folder: &Path) {
        let current = self.current_index();
        let mut touched = Vec::new();
        for (index, board) in self.soundboards.iter_mut().enumerate() {
            if board
                .linked_folder
                .as_deref()
                .is_some_and(|linked| same_folder(linked, folder))
                && sync_linked_folder(board)
            {
                touched.push(index);
            }
        }
        if touched.is_empty() {
            return;
        }
        self.library_changed();
        if let Err(error) = self.save_library() {
            log::error!("Soundboards.json could not be saved: {error}");
        }
        for index in touched {
            let Some(board) = self.board_data(index) else {
                continue;
            };
            self.emit(AppEvent::SoundboardChanged(board.clone()));
            if index == current {
                self.emit(AppEvent::CurrentSoundboardChanged(board));
            }
        }
    }

    /// Stops the application, in the order the fork's `before-quit` had, with the engines
    /// stopped as well. Runs on the core thread, which owns the playback engine.
    ///
    /// The originals of imports whose save never went through are removed only by a save that
    /// succeeds here: without one they stay, next to the files the sounds play from.
    pub fn shutdown(&mut self) {
        // No folder may report a change while the engines are stopped.
        self.watchers.clear();

        // A sound that is still playing at exit consumed its variant: commit it before the write.
        self.engine.commit_started_launches();
        // Wait for pending debounced playback state writes by writing synchronously.
        self.persist_progress();
        self.engine.stop_all(&self.soundboards);
        // The engine lets the push to talk keys go when it is dropped, before the hook stops.
        let dead = PlaybackEngine::new(
            Arc::new(DeadAudio),
            Arc::new(DeadInput::new(Arc::new(ChannelSink(self.sender.clone())))),
            Arc::new(ChannelSink(self.sender.clone())),
        );
        drop(std::mem::replace(&mut self.engine, dead));

        self.audio.stop_all();
        self.control.stop();
        log::info!("The engines are stopped");
        self.release_sources_on_shutdown();
    }

    /// The last chance of the originals that wait for a save: the library is written once more,
    /// and only when that is on disk they go, and only those the library still holds. Without
    /// the save they are kept: a source is never removed for a library change that did not
    /// make it to the disk.
    fn release_sources_on_shutdown(&mut self) {
        if self.pending_source_deletes.is_empty() || self.backup_blocked {
            return;
        }
        match self.save_library() {
            Ok(()) => {
                let pending = std::mem::take(&mut self.pending_source_deletes);
                let failures = self.delete_sources(&pending);
                for failure in failures {
                    log::warn!(
                        "The original \"{}\" was kept: {}",
                        failure.source_path,
                        failure.reason
                    );
                }
            }
            Err(error) => {
                log::error!(
                    "Soundboards.json could not be saved; the originals of {} imports were kept: {error}",
                    self.pending_source_deletes.len()
                );
            }
        }
    }
}

/// A playable as the window shows it (`IPlayableArgs`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayableView {
    pub data: PlayableNode,
    pub is_playing: bool,
    pub is_in_linked_soundboard: bool,
}

/// Whether two paths name the same folder, as the file system tells them apart.
fn same_folder(a: &Path, b: &Path) -> bool {
    fn key(path: &Path) -> PathBuf {
        let resolved = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        #[cfg(windows)]
        let resolved = PathBuf::from(resolved.to_string_lossy().to_lowercase());
        resolved
    }
    key(a) == key(b)
}

/// What the application has of the input engine when its hook could not be started: nothing
/// is asked of it, and the application goes on without hotkeys.
pub struct DeadControl;

impl InputControl for DeadControl {
    fn update(&self, _settings: &SettingsData, _soundboards: &[SoundboardData]) {}

    fn stop(&self) {}
}

/// An audio engine that does nothing: what the playback engine is left with once the
/// application has stopped it.
struct DeadAudio;

impl AudioBackend for DeadAudio {
    fn play_batch(
        &self,
        _items: Vec<AudioLaunchItem>,
        _devices: OutputTargets,
        _looped: bool,
    ) -> Result<(), CoreError> {
        Ok(())
    }

    fn stop_instance(&self, _instance_id: &str) {}

    fn stop_all(&self) {}

    fn set_loop(&self, _looped: bool) {}

    fn update_device_volume(&self, _target: DeviceSlot, _volume: f32) {}

    fn seek(&self, _instance_id: &str, _position_ms: u64) {}

    fn list_output_devices(&self) -> Result<Vec<AudioDeviceInfo>, CoreError> {
        Ok(Vec::new())
    }
}

/// An input engine without its hook: what the application starts with when Windows does not
/// take the hook. Push to talk is refused. Key recording is left to the window: a session
/// starts under an id of its own, no key is ever reported for it, and it is given up —
/// reported once, as any session is — when it is stopped or replaced.
pub struct DeadInput {
    /// The session the window was handed and has not ended yet.
    session: Mutex<Option<String>>,
    /// Where the end of a session is reported.
    sink: Arc<dyn EventSink>,
}

impl DeadInput {
    /// The engine without its hook, which reports the end of a recording session on `sink`.
    pub fn new(sink: Arc<dyn EventSink>) -> Self {
        Self {
            session: Mutex::new(None),
            sink,
        }
    }

    /// Ends the session that runs, if `which` asks for it, and reports it as given up: the
    /// one final report of the session, sent once the session is let go.
    fn end(&self, which: impl FnOnce(&str) -> bool) {
        let mut guard = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let ended = guard
            .as_deref()
            .filter(|session| which(session))
            .map(given_up);
        if ended.is_some() {
            *guard = None;
        }
        drop(guard);
        if let Some(event) = ended {
            self.sink.emit(event);
        }
    }
}

/// The final report of a session no hook reported the keys of: it was given up.
fn given_up(uuid: &str) -> AppEvent {
    AppEvent::KeyRecordingProgress(KeyRecordingArgs::given_up(uuid))
}

impl InputBackend for DeadInput {
    fn hold_ptt(&self, _keys: &[u32]) -> Result<String, CoreError> {
        Err(CoreError::Input(
            "the keyboard hook is not running".to_owned(),
        ))
    }

    fn release_ptt(&self, _handle: &str) {}

    fn start_recording(&self) -> Result<KeyRecordingSession, CoreError> {
        // A session no hook reports the keys of, under an id of its own. One that was handed
        // out before is replaced, and reports itself as given up.
        let session = KeyRecordingSession::untracked();
        let mut guard = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let replaced = guard.replace(session.session_id.clone());
        drop(guard);
        if let Some(replaced) = replaced {
            self.sink.emit(given_up(&replaced));
        }
        Ok(session)
    }

    fn stop_recording(&self, session_id: &str) {
        self.end(|session| session == session_id);
    }

    fn stop_all_recording(&self) {
        self.end(|_| true);
    }

    fn set_text_input_active(&self, _active: bool) {}
}

/// A file of the profile that could not be dealt with, and what became of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub file: PathBuf,
    /// What went wrong, as the storage said it.
    pub error: String,
    pub kind: ProblemKind,
}

/// What a problem with a file leaves the application with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProblemKind {
    /// The file could not be read: what it held costs this start, which goes on with what a
    /// new profile has. The file is left as it is, and a copy is made next to it when one can
    /// be (`backup`), so that the next save does not replace what was there.
    Unreadable { backup: Option<PathBuf> },
    /// The file was read, but what the migration wrote back could not be saved: it is done
    /// again on the next start, and nothing is lost until then.
    Unwritten,
    /// The file could not be copied before the migration saw it: nothing of the profile is
    /// migrated or saved until what is in the way of `backup` is gone.
    BackupFailed { backup: PathBuf },
    /// Devices of the settings that the machine does not have: the main output falls back to
    /// the system default, and the secondary one is skipped. Nothing is changed on disk.
    AudioDevicesUnmatched {
        missing_main: bool,
        missing_secondary: bool,
    },
}

impl Problem {
    fn unreadable(file: PathBuf, error: &CoreError) -> Self {
        let backup = backup_damaged(&file);
        log::error!(
            "{} could not be read: {error}; the application goes on without it",
            file.display()
        );
        Self {
            file,
            error: error.to_string(),
            kind: ProblemKind::Unreadable { backup },
        }
    }
}

/// What the application starts with, as far as it could be read.
#[derive(Debug)]
pub struct Profile {
    pub settings: SettingsData,
    pub soundboards: Vec<SoundboardData>,
    pub playback_state: PlaybackStateData,
    /// The files that could not be dealt with. Each is left as it is, and what the application
    /// has instead is said by [`ProblemKind`].
    pub problems: Vec<Problem>,
    /// A file of the profile could not be copied before the migration: nothing is written to
    /// any of them this start, and the migration is done on the next one.
    pub backup_blocked: bool,
}

/// Reads the three files of the profile. A file that cannot be read costs what it held, and
/// the rest of the profile: the application starts all the same, and says so in `problems`.
///
/// A copy that cannot be verified stops the migration: [`Profile::backup_blocked`] is set, the
/// soundboards get their uuids in memory only, the marker is not put down, and nothing of the
/// profile is saved this start.
///
/// A profile without the migration marker is one the fork left, seen by the migration for the
/// first time: the three files are copied next to themselves first, and the marker is put down
/// when the migration of the soundboards is written.
pub fn load_profile(storage: &Storage) -> Profile {
    let mut problems = Vec::new();
    let mut backup_blocked = false;
    let marker = storage.soundboards_path().with_file_name(MIGRATION_MARKER);

    if !marker.exists()
        && (storage.settings_path().exists()
            || storage.soundboards_path().exists()
            || storage.playback_state_path().exists())
    {
        for file in [
            storage.settings_path(),
            storage.soundboards_path(),
            storage.playback_state_path(),
        ] {
            if let Err(error) = backup_once(&file, PRE_MIGRATION_BAK) {
                let backup = backup_path(&file, PRE_MIGRATION_BAK).unwrap_or_else(|| file.clone());
                log::error!(
                    "{} is not copied to {}: nothing of the profile is saved this start",
                    file.display(),
                    backup.display()
                );
                problems.push(Problem {
                    file,
                    error,
                    kind: ProblemKind::BackupFailed {
                        backup: backup.clone(),
                    },
                });
                backup_blocked = true;
            }
        }
    }

    let settings = match storage.load_settings() {
        Ok(settings) => settings,
        Err(error) => {
            problems.push(Problem::unreadable(storage.settings_path(), &error));
            SettingsData::default()
        }
    };

    let mut migration_unwritten = false;
    let load = if backup_blocked {
        storage.load_soundboards_no_write()
    } else {
        storage.load_soundboards()
    };
    let soundboards = match load {
        Ok(loaded) => {
            // The soundboards are usable all the same; the migration is done again on the
            // next start.
            if let Some(Err(error)) = loaded.migration {
                migration_unwritten = true;
                problems.push(Problem {
                    file: storage.soundboards_path(),
                    error: error.to_string(),
                    kind: ProblemKind::Unwritten,
                });
            }
            loaded.soundboards
        }
        Err(error) => {
            problems.push(Problem::unreadable(storage.soundboards_path(), &error));
            vec![new_soundboard(DEFAULT_SOUNDBOARD_NAME)]
        }
    };

    let playback_state = match storage.load_playback_state() {
        Ok(state) => state,
        Err(error) => {
            problems.push(Problem::unreadable(storage.playback_state_path(), &error));
            PlaybackStateData::default()
        }
    };

    // Without the marker the copies and the migration are done again on the next start.
    if !marker.exists()
        && !migration_unwritten
        && !backup_blocked
        && marker.parent().is_some_and(Path::exists)
    {
        let _ = std::fs::write(&marker, b"1");
    }

    Profile {
        settings,
        soundboards,
        playback_state,
        problems,
        backup_blocked,
    }
}

/// The suffix of the copies made of the profile before the migration sees it for the first time.
const PRE_MIGRATION_BAK: &str = "pre-migration.bak";

/// The name of the file that says the profile was seen by the migration already. It lies in
/// the directory of `Soundboards.json`.
const MIGRATION_MARKER: &str = ".rust-migrated";

/// Copies `file` next to itself as `<name>.<suffix>`, once, and verifies the copy against
/// `file` byte for byte. A copy that is there already must be a file holding what `file`
/// holds; when it does not, it is left as it is and what it differs from is copied to
/// `<name>.pre-migration-<count>.bak` instead. A folder of that name is refused rather than
/// taken for the backup. Nothing is done when there is no `file`. `Err` names the copy and
/// what is wrong with it.
fn backup_once(file: &Path, suffix: &str) -> Result<(), String> {
    if !file.exists() {
        return Ok(());
    }
    let Some(backup) = backup_path(file, suffix) else {
        return Ok(());
    };
    let src_bytes =
        std::fs::read(file).map_err(|e| format!("{} could not be read: {e}", file.display()))?;
    if backup.symlink_metadata().is_ok() {
        let meta = std::fs::metadata(&backup).map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err(format!("{} exists and is not a file", backup.display()));
        }
        let backup_bytes = std::fs::read(&backup)
            .map_err(|e| format!("{} could not be read: {e}", backup.display()))?;
        if backup_bytes == src_bytes {
            return Ok(());
        }
        // What is there is kept: it may be the only copy of something else.
        let Some(name) = file.file_name() else {
            return Err(format!("{} has no name", file.display()));
        };
        let mut count = 1u32;
        loop {
            let numbered = file.with_file_name(format!(
                "{}.pre-migration-{count}.bak",
                name.to_string_lossy()
            ));
            if numbered.symlink_metadata().is_err() {
                return copy_verified(file, &numbered, &src_bytes).inspect_err(|_| {
                    let _ = std::fs::remove_file(&numbered);
                });
            }
            count += 1;
        }
    }
    copy_verified(file, &backup, &src_bytes).inspect_err(|_| {
        let _ = std::fs::remove_file(&backup);
    })
}

/// Copies `file` to `copy` and reads `copy` back to see it holds `src_bytes`.
fn copy_verified(file: &Path, copy: &Path, src_bytes: &[u8]) -> Result<(), String> {
    let copied = std::fs::copy(file, copy)
        .map_err(|e| format!("{} could not be copied: {e}", copy.display()))?;
    let Ok(copied_bytes) = std::fs::read(copy) else {
        return Err(format!(
            "{} is not a complete copy: {copied} of {} bytes, and it could not be read back",
            copy.display(),
            src_bytes.len()
        ));
    };
    if copied_bytes != src_bytes {
        return Err(format!(
            "{} is not a complete copy: {copied} of {} bytes differ from the original",
            copy.display(),
            src_bytes.len()
        ));
    }
    Ok(())
}

/// Where [`backup_once`] copies `file` to: `<name>.<suffix>` next to it.
fn backup_path(file: &Path, suffix: &str) -> Option<PathBuf> {
    let name = file.file_name()?;
    Some(file.with_file_name(format!("{}.{suffix}", name.to_string_lossy())))
}

/// Whether an output device the settings name is one the machine has. Empty and `default`
/// stand for the system default, which every machine has.
fn device_is_missing(id: &str, devices: &[AudioDeviceInfo]) -> bool {
    !id.is_empty()
        && id != ms_audio::devices::DEFAULT_DEVICE_ID
        && !devices.iter().any(|device| device.id == id)
}

/// The output devices of the settings that the machine does not have, as one problem when
/// there is one: the main output plays on the system default meanwhile, and the secondary
/// one is skipped. The devices are told apart by their id only: one is never taken for
/// another by its place in the list.
pub fn check_audio_devices(
    settings_path: &Path,
    settings: &SettingsData,
    devices: &[AudioDeviceInfo],
) -> Option<Problem> {
    let missing_main = device_is_missing(&settings.main_device, devices);
    let missing_secondary = device_is_missing(&settings.secondary_device, devices);
    if !missing_main && !missing_secondary {
        return None;
    }
    let mut missing = Vec::new();
    if missing_main {
        missing.push(format!("main: '{}'", settings.main_device));
    }
    if missing_secondary {
        missing.push(format!("secondary: '{}'", settings.secondary_device));
    }
    log::warn!(
        "Output devices of the settings are not on this machine: {}",
        missing.join(", ")
    );
    Some(Problem {
        file: settings_path.to_path_buf(),
        error: missing.join(", "),
        kind: ProblemKind::AudioDevicesUnmatched {
            missing_main,
            missing_secondary,
        },
    })
}

/// Copies a file that could not be read next to itself, as `<name>.corrupt-<n>.bak`, so that
/// what the next save replaces stays recoverable. `None` when the copy cannot be made, or
/// there is nothing to copy.
pub(crate) fn backup_damaged(file: &Path) -> Option<PathBuf> {
    let name = file.file_name()?;
    let mut count = 1;
    loop {
        let backup = file.with_file_name(format!("{}.corrupt-{count}.bak", name.to_string_lossy()));
        if !backup.exists() {
            return std::fs::copy(file, &backup).ok().map(|_| backup);
        }
        count += 1;
    }
}
