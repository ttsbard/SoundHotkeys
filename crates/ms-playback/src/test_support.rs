//! What the ported tests of the fork need: fakes for the audio engine and the input engine,
//! a scripted `Math.random`, and an application to run checks against. The port of
//! `tests/helpers/nodeTestHarness.js`, and of the stubs `groupProgress.test.js` installs.
//!
//! Fixed uuids stand in for the `randomUUID()` of the fork, and a sound's name equals its
//! uuid, so launches can be asserted by name.

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, PoisonError,
    },
};

use ms_core::{
    models::{
        ActionName, BaseData, GroupBusyPolicy, GroupData, GroupMode, KeyRecordingSession,
        PlayableNode, SettingsData, SoundData, SoundboardData,
    },
    playback::{
        AudioDeviceInfo, AudioLaunchItem, DeviceSlot, InstanceId, OutputTargets, PlaybackEvent,
    },
    ports::{AppEvent, AudioBackend, CoreError, InputBackend, RecordingSink},
};

use crate::{engine::PlaybackEngine, random::RandomSource};

// =====================================================================================
// Uuids
// =====================================================================================

/// The uuids the two test files share (`U` in the fork).
pub(crate) mod ids {
    pub const A: &str = "A";
    pub const B: &str = "B";
    pub const C: &str = "C";
    pub const D: &str = "D";
    pub const E: &str = "E";
    pub const S: &str = "S";
    pub const T: &str = "T";
    pub const S0: &str = "S0";
    pub const S1: &str = "S1";
    pub const S2: &str = "S2";
    pub const S3: &str = "S3";
    pub const S4: &str = "S4";
    pub const X: &str = "X";
    pub const Y: &str = "Y";
}

// =====================================================================================
// Models
// =====================================================================================

/// A sound whose name is its uuid (`makeSound`).
pub(crate) fn sound(uuid: &str) -> PlayableNode {
    named_sound(uuid, uuid)
}

pub(crate) fn named_sound(uuid: &str, name: &str) -> PlayableNode {
    PlayableNode::Sound(SoundData {
        base: BaseData {
            uuid: uuid.to_owned(),
            name: name.to_owned(),
            volume: 1.0,
            keys: Vec::new(),
        },
        path: PathBuf::from(format!("C:/audio/{name}.mp3")),
    })
}

pub(crate) fn sounds(uuids: &[&str]) -> Vec<PlayableNode> {
    uuids.iter().map(|&uuid| sound(uuid)).collect()
}

/// A group with the `app` busy policy (`makeGroup`).
pub(crate) fn group(uuid: &str, mode: GroupMode, children: Vec<PlayableNode>) -> PlayableNode {
    policy_group(uuid, mode, GroupBusyPolicy::App, children)
}

pub(crate) fn policy_group(
    uuid: &str,
    mode: GroupMode,
    busy_policy: GroupBusyPolicy,
    children: Vec<PlayableNode>,
) -> PlayableNode {
    PlayableNode::Group(GroupData {
        base: BaseData {
            uuid: uuid.to_owned(),
            name: uuid.to_owned(),
            volume: 1.0,
            keys: Vec::new(),
        },
        children,
        mode,
        busy_policy,
        progress: None,
    })
}

/// A soundboard with a fixed uuid (`new Soundboard(new BaseProperties(uuid, "Board", 1, []), null, children)`).
pub(crate) fn board(uuid: &str, children: Vec<PlayableNode>) -> SoundboardData {
    SoundboardData {
        base: BaseData {
            uuid: uuid.to_owned(),
            name: "Board".to_owned(),
            volume: 1.0,
            keys: Vec::new(),
        },
        linked_folder: None,
        children,
    }
}

pub(crate) fn uuids(children: &[PlayableNode]) -> Vec<String> {
    children
        .iter()
        .map(|child| child.uuid().to_owned())
        .collect()
}

/// The uuids of the strings, for comparing with what the engine reports.
pub(crate) fn strings(uuids: &[&str]) -> Vec<String> {
    uuids.iter().map(|uuid| uuid.to_string()).collect()
}

/// The node with the uuid, anywhere below the children.
fn find_node_mut<'a>(children: &'a mut [PlayableNode], uuid: &str) -> Option<&'a mut PlayableNode> {
    for child in children {
        if child.uuid() == uuid {
            return Some(child);
        }
        if let PlayableNode::Group(group) = child {
            if let Some(found) = find_node_mut(&mut group.children, uuid) {
                return Some(found);
            }
        }
    }
    None
}

fn find_group_mut<'a>(children: &'a mut [PlayableNode], uuid: &str) -> Option<&'a mut GroupData> {
    match find_node_mut(children, uuid)? {
        PlayableNode::Group(group) => Some(group),
        PlayableNode::Sound(_) => None,
    }
}

/// Takes the node with the uuid out of the children, from wherever it is below them.
fn take_node(children: &mut Vec<PlayableNode>, uuid: &str) -> Option<PlayableNode> {
    if let Some(index) = children.iter().position(|child| child.uuid() == uuid) {
        return Some(children.remove(index));
    }
    for child in children.iter_mut() {
        if let PlayableNode::Group(group) = child {
            if let Some(found) = take_node(&mut group.children, uuid) {
                return Some(found);
            }
        }
    }
    None
}

// =====================================================================================
// Views and snapshots
// =====================================================================================

/// What the fork's tests compare of a progress view (`viewOf`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct View {
    pub played_count: usize,
    pub total_count: usize,
    pub played_child_uuids: Vec<String>,
}

pub(crate) fn view(played_count: usize, total_count: usize, played_child_uuids: &[&str]) -> View {
    View {
        played_count,
        total_count,
        played_child_uuids: strings(played_child_uuids),
    }
}

impl From<ms_core::models::GroupProgressView> for View {
    fn from(view: ms_core::models::GroupProgressView) -> Self {
        Self {
            played_count: view.played_count,
            total_count: view.total_count,
            played_child_uuids: view.played_child_uuids,
        }
    }
}

/// A snapshot of a group that never played anything (`freshSnapshot`).
pub(crate) fn fresh_snapshot(
    mode: GroupMode,
    child_uuids: &[&str],
) -> ms_core::models::GroupProgress {
    ms_core::models::GroupProgress {
        mode,
        child_uuids: strings(child_uuids),
        sequence_index: -1,
        shuffle_order: Vec::new(),
        shuffle_index: 0,
        last_choice_uuid: None,
    }
}

// =====================================================================================
// Randomness
// =====================================================================================

#[derive(Debug, Default)]
struct RandomState {
    queue: VecDeque<f64>,
    /// `withNoRandom`: any pick panics.
    forbidden: bool,
    /// Whether a pick with an empty queue draws a real random number instead of panicking.
    lenient: bool,
}

/// The `Math.random` of the fork's tests: a queue of fixed values.
///
/// A pick draws the next queued value; with `forbid` it panics (`withNoRandom`), and with an
/// empty queue it panics too (`Math.random was called more times than queued`) unless the test
/// asked for real random numbers (`lenient`).
#[derive(Debug, Default)]
pub(crate) struct ScriptedRandom {
    state: Mutex<RandomState>,
}

impl ScriptedRandom {
    pub(crate) fn new() -> Arc<Self> {
        Arc::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RandomState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `withRandomQueue`: queues the values the next picks draw.
    pub(crate) fn queue(&self, values: impl IntoIterator<Item = f64>) {
        self.lock().queue.extend(values);
    }

    /// How many queued values were not drawn yet (`q.length`).
    pub(crate) fn remaining(&self) -> usize {
        self.lock().queue.len()
    }

    /// `withNoRandom`: any pick panics until [`ScriptedRandom::allow`].
    pub(crate) fn forbid(&self) {
        self.lock().forbidden = true;
    }

    pub(crate) fn allow(&self) {
        self.lock().forbidden = false;
    }

    /// Lets a pick with an empty queue draw a real random number: for checks that leave the
    /// order of a cycle to chance.
    pub(crate) fn lenient(&self) {
        self.lock().lenient = true;
    }

    fn next(&self) -> f64 {
        let mut state = self.lock();
        assert!(!state.forbidden, "unexpected Math.random call");
        if let Some(value) = state.queue.pop_front() {
            return value;
        }
        assert!(
            state.lenient,
            "Math.random was called more times than queued"
        );
        fastrand::f64()
    }
}

/// Hands an engine its scripted values.
pub(crate) struct SharedRandom(pub(crate) Arc<ScriptedRandom>);

impl RandomSource for SharedRandom {
    fn random(&mut self) -> f64 {
        self.0.next()
    }
}

// =====================================================================================
// Fakes for the engines
// =====================================================================================

/// A batch the fake audio engine was asked to start.
#[derive(Debug, Clone)]
pub(crate) struct Batch {
    pub items: Vec<AudioLaunchItem>,
    pub targets: OutputTargets,
    pub looped: bool,
}

/// The audio engine of the tests: it starts nothing and forgets nothing.
#[derive(Debug, Default)]
pub(crate) struct FakeAudio {
    /// Every batch it was asked to start, the refused ones included.
    batches: Mutex<Vec<Batch>>,
    /// Whether batches are refused outright (nothing started).
    refusing: AtomicBool,
    stopped_instances: Mutex<Vec<String>>,
    stop_all_calls: AtomicUsize,
}

impl FakeAudio {
    pub(crate) fn new() -> Arc<Self> {
        Arc::default()
    }

    fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        value.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every batch it was asked to start.
    pub(crate) fn batches(&self) -> Vec<Batch> {
        Self::lock(&self.batches).clone()
    }

    /// Makes the next batches fail: nothing is started.
    pub(crate) fn refuse_batches(&self, refuse: bool) {
        self.refusing.store(refuse, Ordering::SeqCst);
    }

    /// The instance ids it was asked to stop one by one.
    pub(crate) fn stopped_instances(&self) -> Vec<String> {
        Self::lock(&self.stopped_instances).clone()
    }

    pub(crate) fn stop_all_calls(&self) -> usize {
        self.stop_all_calls.load(Ordering::SeqCst)
    }
}

impl AudioBackend for FakeAudio {
    fn play_batch(
        &self,
        items: Vec<AudioLaunchItem>,
        targets: OutputTargets,
        looped: bool,
    ) -> Result<(), CoreError> {
        Self::lock(&self.batches).push(Batch {
            items,
            targets,
            looped,
        });
        if self.refusing.load(Ordering::SeqCst) {
            Err(CoreError::Audio("No audio device is available".to_owned()))
        } else {
            Ok(())
        }
    }

    fn stop_instance(&self, instance_id: &str) {
        Self::lock(&self.stopped_instances).push(instance_id.to_owned());
    }

    fn stop_all(&self) {
        self.stop_all_calls.fetch_add(1, Ordering::SeqCst);
    }

    fn set_loop(&self, _looped: bool) {}

    fn update_device_volume(&self, _target: DeviceSlot, _volume: f32) {}

    fn seek(&self, _instance_id: &str, _position_ms: u64) {}

    fn list_output_devices(&self) -> Result<Vec<AudioDeviceInfo>, CoreError> {
        Ok(Vec::new())
    }
}

/// The input engine of the tests: it counts the push to talk holds and releases
/// (`keybinds.held` / `keybinds.released`).
#[derive(Debug, Default)]
pub(crate) struct FakeInput {
    holds: Mutex<Vec<Vec<u32>>>,
    releases: Mutex<Vec<String>>,
    /// Whether holds are refused.
    refusing: AtomicBool,
}

impl FakeInput {
    pub(crate) fn new() -> Arc<Self> {
        Arc::default()
    }

    fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        value.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn held(&self) -> usize {
        Self::lock(&self.holds).len()
    }

    pub(crate) fn released(&self) -> usize {
        Self::lock(&self.releases).len()
    }

    /// The keys of every hold, in order.
    pub(crate) fn held_keys(&self) -> Vec<Vec<u32>> {
        Self::lock(&self.holds).clone()
    }

    /// The handles that were released, in order.
    pub(crate) fn released_handles(&self) -> Vec<String> {
        Self::lock(&self.releases).clone()
    }

    /// Makes holds fail: the hook is down, say.
    pub(crate) fn refuse_holds(&self, refuse: bool) {
        self.refusing.store(refuse, Ordering::SeqCst);
    }
}

impl InputBackend for FakeInput {
    fn hold_ptt(&self, keys: &[u32]) -> Result<String, CoreError> {
        if self.refusing.load(Ordering::SeqCst) {
            return Err(CoreError::Input(
                "The keyboard hook is not running".to_owned(),
            ));
        }
        let mut holds = Self::lock(&self.holds);
        let handle = format!("test-hold-{}", holds.len() + 1);
        holds.push(keys.to_vec());
        Ok(handle)
    }

    fn release_ptt(&self, handle: &str) {
        Self::lock(&self.releases).push(handle.to_owned());
    }

    fn start_recording(&self) -> Result<KeyRecordingSession, CoreError> {
        Ok(KeyRecordingSession {
            session_id: "test-session".into(),
        })
    }

    fn stop_recording(&self, _session_id: &str) {}

    fn stop_all_recording(&self) {}

    fn set_text_input_active(&self, _active: bool) {}
}

// =====================================================================================
// The application
// =====================================================================================

/// How the application of a test behaves (`startApp({ overlap, loop })`).
#[derive(Debug, Clone)]
pub(crate) struct Options {
    /// Whether sounds play over each other; on unless a test says otherwise.
    pub overlap: bool,
    pub looped: bool,
    /// The keys to hold while a sound plays. The fork's harness leaves them empty; the tests
    /// here configure them, so that a "PTT keys stay held" is really checked.
    pub ptt_keys: Vec<u32>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            overlap: true,
            looped: false,
            ptt_keys: vec![29, 57],
        }
    }
}

impl Options {
    /// `startApp({ overlap, loop })`.
    pub(crate) fn new(overlap: bool, looped: bool) -> Self {
        Self {
            overlap,
            looped,
            ..Self::default()
        }
    }
}

fn settings(options: &Options) -> SettingsData {
    let mut settings = SettingsData::default();
    settings
        .quick_action_states
        .insert(ActionName::ToggleSoundOverlap, options.overlap);
    settings
        .quick_action_states
        .insert(ActionName::ToggleSoundLooping, options.looped);
    settings.ptt_keys = options.ptt_keys.clone();
    settings
}

/// The application under test: the soundboards, the playback engine, and what it said and did.
pub(crate) struct App {
    pub(crate) engine: PlaybackEngine,
    /// The soundboards as the storage layer holds them.
    pub(crate) boards: Vec<SoundboardData>,
    pub(crate) sink: Arc<RecordingSink>,
    pub(crate) audio: Arc<FakeAudio>,
    pub(crate) input: Arc<FakeInput>,
    pub(crate) random: Arc<ScriptedRandom>,
    options: Options,
}

impl App {
    /// Boots the application on the soundboards, without any saved progress
    /// (`makeAudioEnv` / the first `startApp()`).
    pub(crate) fn start(
        boards: Vec<SoundboardData>,
        random: Arc<ScriptedRandom>,
        options: Options,
    ) -> Self {
        Self::boot(
            boards,
            random,
            options,
            ms_core::models::PlaybackStateData::default(),
        )
    }

    /// Boots it on saved playback progress, the way `startApp()` does after a quit.
    pub(crate) fn restart(
        boards: Vec<SoundboardData>,
        random: Arc<ScriptedRandom>,
        options: Options,
        state: &ms_core::models::PlaybackStateData,
    ) -> Self {
        Self::boot(boards, random, options, state.clone())
    }

    fn boot(
        boards: Vec<SoundboardData>,
        random: Arc<ScriptedRandom>,
        options: Options,
        state: ms_core::models::PlaybackStateData,
    ) -> Self {
        let audio = FakeAudio::new();
        let input = FakeInput::new();
        let sink = Arc::new(RecordingSink::new());
        let engine = PlaybackEngine::restore(audio.clone(), input.clone(), sink.clone(), state)
            .with_random_source(Box::new(SharedRandom(random.clone())));
        let mut app = Self {
            engine,
            boards,
            sink,
            audio,
            input,
            random,
            options,
        };
        app.engine.set_settings(&settings(&app.options));
        app.sync();
        app
    }

    pub(crate) fn options(&self) -> Options {
        self.options.clone()
    }

    // --- What the user does ---

    /// The soundboards changed: brings the engine in line with them.
    pub(crate) fn sync(&mut self) {
        self.engine.sync(&self.boards);
    }

    /// `audioManager.play(uuid, false)`.
    pub(crate) fn play(&mut self, uuid: &str) {
        self.engine
            .play(&self.boards, uuid, false)
            .expect("the launch must not fail");
    }

    /// `playStarted`: a launch the audio engine confirms right away.
    pub(crate) fn play_started(&mut self, uuid: &str) {
        self.play(uuid);
        for instance in self.last_launch_ids() {
            self.started(&instance);
        }
    }

    /// `soundStarted(instanceId)`.
    pub(crate) fn started(&mut self, instance: &InstanceId) {
        self.engine.handle_event(&PlaybackEvent::Started {
            instance_id: instance.clone(),
        });
    }

    /// `stopInstance(instanceId)`: the copy ended.
    pub(crate) fn ended(&mut self, instance: &InstanceId) {
        self.engine.handle_event(&PlaybackEvent::Ended {
            instance_id: instance.clone(),
        });
    }

    /// `startFailed(instanceId)`.
    pub(crate) fn failed(&mut self, instance: &InstanceId) {
        self.engine.handle_event(&PlaybackEvent::Failed {
            instance_id: instance.clone(),
            reason: "file is missing".to_owned(),
        });
    }

    /// `audioManager.stop(uuid)`.
    pub(crate) fn stop(&mut self, uuid: &str) {
        self.engine
            .stop(&self.boards, uuid)
            .expect("the playable exists");
    }

    /// `audioManager.stopAll()`.
    pub(crate) fn stop_all(&mut self) {
        self.engine.stop_all(&self.boards);
    }

    /// `soundboardsCache.resetGroupProgress(uuid)`.
    pub(crate) fn reset_progress(&mut self, uuid: &str) {
        self.engine
            .reset_progress(&self.boards, uuid)
            .expect("the group exists");
    }

    /// What `before-quit` does, in its order: commits the launches that started and writes
    /// the playback state. Gives what `playbackState.json` holds afterwards, read back the
    /// way the next start reads it.
    pub(crate) fn quit(&mut self) -> ms_core::models::PlaybackStateData {
        self.engine.commit_started_launches();
        let state = self.engine.playback_state().clone();
        // Through the file: only what JSON keeps survives a restart.
        serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap()
    }

    // --- What the storage layer does to the soundboards ---

    /// `editPlayable` for the base fields (a rename, the volume, the hotkey): none of that
    /// touches the progress.
    pub(crate) fn edit_base(&mut self, uuid: &str, edit: impl FnOnce(&mut BaseData)) {
        let node = find_node_mut(&mut self.boards[0].children, uuid).expect("the playable exists");
        edit(node.base_mut());
        self.sync();
    }

    /// `editPlayable` with another mode: that alone clears the progress.
    pub(crate) fn set_mode(&mut self, group_uuid: &str, mode: GroupMode) {
        let group =
            find_group_mut(&mut self.boards[0].children, group_uuid).expect("the group exists");
        group.mode = mode;
        self.sync();
    }

    /// `editPlayable` with another name.
    pub(crate) fn rename(&mut self, uuid: &str, name: &str) {
        self.edit_base(uuid, |base| base.name = name.to_owned());
    }

    /// Adds a playable at the end of the first soundboard (a copy, an import).
    pub(crate) fn add_root(&mut self, child: PlayableNode) {
        self.boards[0].children.push(child);
        self.sync();
    }

    /// Removes a direct child of the first soundboard, as `removePlayable` and `unGroupGroup`
    /// do once it has been stopped.
    pub(crate) fn remove_root(&mut self, uuid: &str) {
        let index = self.boards[0]
            .children
            .iter()
            .position(|child| child.uuid() == uuid)
            .expect("the playable exists");
        self.boards[0].children.remove(index);
        self.sync();
    }

    /// `unGroupGroup`: a direct child of the first soundboard that is a group makes room for
    /// its children, in one edit.
    pub(crate) fn ungroup_root(&mut self, group_uuid: &str) {
        let index = self.boards[0]
            .children
            .iter()
            .position(|child| child.uuid() == group_uuid)
            .expect("the group exists");
        let PlayableNode::Group(group) = &self.boards[0].children[index] else {
            panic!("{group_uuid} is not a group");
        };
        let children = group.children.clone();
        self.boards[0].children.remove(index);
        self.boards[0].children.splice(index..index, children);
        self.sync();
    }

    /// Moves a playable into a group (`copyOrMove` between two parents).
    pub(crate) fn move_into(&mut self, uuid: &str, group_uuid: &str, index: usize) {
        let node = take_node(&mut self.boards[0].children, uuid).expect("the playable exists");
        let group =
            find_group_mut(&mut self.boards[0].children, group_uuid).expect("the group exists");
        let index = index.min(group.children.len());
        group.children.insert(index, node);
        self.sync();
    }

    /// Moves the children of a group into the given order (`moveChild` / `sortContainer`),
    /// and what `copyOrMove` does around it: the progress of the group is captured at once.
    pub(crate) fn reorder(&mut self, group_uuid: &str, order: &[&str]) {
        let group =
            find_group_mut(&mut self.boards[0].children, group_uuid).expect("the group exists");
        let position = |uuid: &str| {
            order
                .iter()
                .position(|entry| *entry == uuid)
                .unwrap_or(usize::MAX)
        };
        group.children.sort_by_key(|child| position(child.uuid()));
        self.sync();
    }

    /// Moves the direct children of the first soundboard into the given order
    /// (`Soundboard.moveChild` / `sortChildren`).
    pub(crate) fn reorder_root(&mut self, order: &[&str]) {
        let position = |uuid: &str| {
            order
                .iter()
                .position(|entry| *entry == uuid)
                .unwrap_or(usize::MAX)
        };
        self.boards[0]
            .children
            .sort_by_key(|child| position(child.uuid()));
        self.sync();
    }

    /// The uuids of the direct children of the first soundboard.
    pub(crate) fn root_uuids(&self) -> Vec<String> {
        uuids(&self.boards[0].children)
    }

    /// `addChild` without an index: the child lands before the last one, like everywhere in
    /// the app.
    pub(crate) fn add_child(&mut self, group_uuid: &str, child: PlayableNode) {
        let group =
            find_group_mut(&mut self.boards[0].children, group_uuid).expect("the group exists");
        let index = group.children.len().saturating_sub(1);
        group.children.insert(index, child);
        self.sync();
    }

    /// `removeChild`.
    pub(crate) fn remove_child(&mut self, group_uuid: &str, child_uuid: &str) {
        let group =
            find_group_mut(&mut self.boards[0].children, group_uuid).expect("the group exists");
        let index = group
            .children
            .iter()
            .position(|child| child.uuid() == child_uuid)
            .expect("the child exists");
        group.children.remove(index);
        self.sync();
    }

    // --- What is asserted ---

    pub(crate) fn playing_instances(&self) -> Vec<String> {
        self.engine
            .playing_instances()
            .into_iter()
            .map(|uuid| uuid.0)
            .collect()
    }

    pub(crate) fn playing_instance_count(&self, uuid: &str) -> usize {
        self.engine.get_playing_instance_count(uuid)
    }

    /// The sounds of the last `play` event (`lastLaunch`).
    pub(crate) fn last_launch(&self) -> Vec<AudioLaunchItem> {
        let events = self.sink.events();
        let plays: Vec<&AppEvent> = events
            .iter()
            .filter(|event| matches!(event, AppEvent::Play(_)))
            .collect();
        let Some(AppEvent::Play(args)) = plays.last() else {
            panic!("no play event was sent");
        };
        args.data.sounds.clone()
    }

    pub(crate) fn last_launch_ids(&self) -> Vec<InstanceId> {
        self.last_launch()
            .into_iter()
            .map(|sound| sound.instance_id)
            .collect()
    }

    /// The uuids of the sounds of the last launch, in order (`lastLaunchedUuids`).
    pub(crate) fn last_launched_uuids(&self) -> Vec<String> {
        self.last_launch()
            .into_iter()
            .map(|sound| sound.uuid.0)
            .collect()
    }

    /// The instance id the last launch gave to the sound: what the audio engine reports back
    /// (`launchIdOf`).
    pub(crate) fn launch_id_of(&self, uuid: &str) -> InstanceId {
        self.last_launch()
            .into_iter()
            .find(|sound| sound.uuid.0 == uuid)
            .unwrap_or_else(|| panic!("sound {uuid} was not part of the last launch"))
            .instance_id
    }

    /// Where the events start that the next step sends (`const mark = sentEvents.length`).
    pub(crate) fn mark(&self) -> usize {
        self.sink.events().len()
    }

    pub(crate) fn events_since(&self, mark: usize) -> Vec<AppEvent> {
        self.sink.events().get(mark..).unwrap_or_default().to_vec()
    }

    /// Events named `name` sent since the mark (`eventsSince`), as payloads.
    pub(crate) fn events_named_since(&self, mark: usize, name: &str) -> Vec<AppEvent> {
        self.events_since(mark)
            .into_iter()
            .filter(|event| event.name() == name)
            .collect()
    }

    /// The `groupProgressChanged` payloads since the mark (`progressEvents`).
    pub(crate) fn progress_events_since(
        &self,
        mark: usize,
    ) -> Vec<ms_core::models::GroupProgressView> {
        self.events_named_since(mark, "groupProgressChanged")
            .into_iter()
            .map(|event| match event {
                AppEvent::GroupProgressChanged(view) => view,
                _ => unreachable!(),
            })
            .collect()
    }

    /// The uuids of the `stop` events since the mark.
    pub(crate) fn stops_since(&self, mark: usize) -> Vec<String> {
        self.events_named_since(mark, "stop")
            .into_iter()
            .map(|event| match event {
                AppEvent::Stop(uuid) => uuid.0,
                _ => unreachable!(),
            })
            .collect()
    }

    /// `viewOf` of a group as the engine holds it.
    pub(crate) fn view_of(&self, group_uuid: &str) -> View {
        self.engine
            .progress_view(group_uuid)
            .expect("the group is known to the engine")
            .into()
    }

    /// `captureProgress` of a group as the engine holds it right now.
    pub(crate) fn progress_of(&self, group_uuid: &str) -> ms_core::models::GroupProgress {
        self.engine
            .test_capture_progress(group_uuid)
            .expect("the group is known to the engine")
    }

    pub(crate) fn progress_version_of(&self, group_uuid: &str) -> u64 {
        self.engine.test_progress_version(group_uuid)
    }

    pub(crate) fn run_version_of(&self, group_uuid: &str) -> u64 {
        self.engine.test_run_version(group_uuid)
    }

    /// The uuids of the direct children of a group, in display order.
    pub(crate) fn children_of(&self, group_uuid: &str) -> Vec<String> {
        self.engine.test_children(group_uuid)
    }

    /// The name of a playable.
    pub(crate) fn name_of(&self, uuid: &str) -> String {
        fn find<'a>(children: &'a [PlayableNode], uuid: &str) -> Option<&'a str> {
            children.iter().find_map(|child| {
                (child.uuid() == uuid)
                    .then(|| child.base().name.as_str())
                    .or_else(|| match child {
                        PlayableNode::Group(group) => find(&group.children, uuid),
                        PlayableNode::Sound(_) => None,
                    })
            })
        }
        find(&self.boards[0].children, uuid)
            .unwrap_or_else(|| panic!("the playable {uuid} exists"))
            .to_owned()
    }

    /// The groups captured for persistence so far, in order (`trackCaptures`): every call of
    /// `PlaybackStateCache.capture`, the snapshot variant not included.
    pub(crate) fn captures(&self) -> Vec<String> {
        self.engine.test_captures()
    }

    /// The groups captured for persistence since the mark: what `trackCaptures` records from
    /// the moment it is installed.
    pub(crate) fn captures_since(&self, mark: usize) -> Vec<String> {
        self.captures().get(mark..).unwrap_or_default().to_vec()
    }
}

/// `quitApp(app)` followed by `startApp()` on what it left: the new application, and what
/// `playbackState.json` holds in between (`readState()`).
pub(crate) fn quit_and_restart(app: &mut App) -> (App, ms_core::models::PlaybackStateData) {
    let options = app.options();
    let state = app.quit();
    let next = App::restart(app.boards.clone(), app.random.clone(), options, &state);
    (next, state)
}

/// Boots the application again on what `app` leaves behind, the way `startApp()` does after
/// `quitApp()`.
pub(crate) fn restart(app: &mut App) -> App {
    quit_and_restart(app).0
}
