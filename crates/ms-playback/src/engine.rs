//! The playback engine: what a launch plays, what plays now, and what becomes of the progress
//! of the groups.
//!
//! [`PlaybackEngine`] is the only type the application deals with. It works on the soundboards
//! of `ms-core` as they are: the user edits them, the engine reads them. Every call brings its
//! own copy of the soundboards ([`PlaybackEngine::sync`] and everything that starts with it),
//! so a launch never works on stale data and the engine needs no hook for every edit: it
//! compares each group with what it last saw of it and keeps the progress in line
//! ([`GroupSelector::reconcile`]).
//!
//! # Wire-up
//!
//! ```text
//! let mut engine = PlaybackEngine::restore(audio, input, sink, playback_state);
//! engine.set_settings(&settings);
//! engine.sync(&soundboards);
//! // A hotkey or a click:
//! engine.play(&soundboards, &uuid, soft_error)?;
//! // What the audio engine reports, on the thread that owns the engine:
//! engine.handle_event(&report);
//! // After any of it, when the persisted progress moved on:
//! if engine.take_state_changes() {
//!     storage.save_playback_state(engine.playback_state());
//! }
//! // On exit, in this order:
//! engine.commit_started_launches();
//! storage.save_playback_state(engine.playback_state());
//! engine.stop_all(&soundboards);
//! ```

use std::{
    collections::{BTreeSet, HashSet},
    path::PathBuf,
    sync::Arc,
};

use ms_core::{
    models::{
        ActionName, GroupBusyPolicy, GroupProgress, GroupProgressView, PlaybackStateData,
        SettingsData, SoundboardData,
    },
    playback::{
        AudioLaunchItem, InstanceId, OutputTargets, PlayArgs, PlayData, PlayableUuid, PlaybackEvent,
    },
    ports::{AppEvent, AudioBackend, CoreError, EventSink, InputBackend},
};

use crate::{
    manager::{AdvancedGroup, LaunchCopy, LaunchRequest, PlaybackManager},
    random::{RandomSource, SystemRandom},
    selector::{EmptyGroup, GroupSelector, GROUP_EMPTY_MESSAGE},
    state::ProgressStore,
    tree::{Library, NodeKind},
};

/// A sound a launch plays.
struct Selected {
    sound: String,
    path: PathBuf,
    /// The effective volume: the volume of the sound multiplied by those of its parents.
    volume: f64,
    /// The groups the sound was chosen through, the launched one first.
    ancestors: Vec<String>,
}

/// A group as it was right before a launch touched it.
struct GroupSnapshot {
    group: String,
    progress_before: GroupProgress,
    progress_version_before: u64,
}

/// The playback engine.
pub struct PlaybackEngine {
    random: Box<dyn RandomSource>,
    settings: SettingsData,
    /// The soundboards as the engine last saw them.
    library: Library,
    progress: ProgressStore,
    manager: PlaybackManager,
}

impl PlaybackEngine {
    /// An engine that starts without any saved progress.
    pub fn new(
        audio: Arc<dyn AudioBackend>,
        input: Arc<dyn InputBackend>,
        sink: Arc<dyn EventSink>,
    ) -> Self {
        Self::restore(audio, input, sink, PlaybackStateData::default())
    }

    /// An engine that continues the progress saved in `playbackState.json`. The groups get
    /// it back as the engine meets them, in the first [`sync`](Self::sync); what does not fit
    /// a group anymore is dropped there.
    pub fn restore(
        audio: Arc<dyn AudioBackend>,
        input: Arc<dyn InputBackend>,
        sink: Arc<dyn EventSink>,
        playback_state: PlaybackStateData,
    ) -> Self {
        Self {
            random: Box::new(SystemRandom),
            settings: SettingsData::default(),
            library: Library::default(),
            progress: ProgressStore::with_persisted(playback_state),
            manager: PlaybackManager::new(audio, input, sink),
        }
    }

    /// An engine that draws its random numbers from `random` instead of the system.
    #[must_use]
    pub fn with_random_source(mut self, random: Box<dyn RandomSource>) -> Self {
        self.random = random;
        self
    }

    /// The settings the engine plays by: Overlap and Looping, the output devices and the
    /// push to talk keys. To call whenever they change.
    pub fn set_settings(&mut self, settings: &SettingsData) {
        self.settings = settings.clone();
        self.manager.set_ptt_keys(&settings.ptt_keys);
    }

    /// Brings the engine in line with the soundboards (`boards` is every soundboard the
    /// application has): groups added, edited, moved or removed. It is where a group picks up
    /// its saved progress, where a rename or a volume change leaves the progress alone, and
    /// where the removal of a group drops it.
    pub fn sync(&mut self, boards: &[SoundboardData]) {
        let library = Library::build(boards);
        let groups = library.groups();

        // A group that is gone takes its progress with it, the persisted one included. What
        // is saved for a group that is not in the soundboards anymore does not come back
        // either (`restore()`).
        let known: HashSet<&str> = groups.iter().map(String::as_str).collect();
        let gone: Vec<String> = self
            .progress
            .uuids()
            .chain(self.progress.saved_uuids())
            .filter(|uuid| !known.contains(uuid))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(str::to_owned)
            .collect();
        if !gone.is_empty() {
            for group in &gone {
                self.progress.remove(group);
                self.manager.forget_group(group);
            }
            self.progress.drop(&gone);
        }

        let mut changed = Vec::new();
        for group in &groups {
            let Some(node) = library.get(group) else {
                continue;
            };
            let NodeKind::Group { mode, .. } = node.kind else {
                continue;
            };
            if let Some(selector) = self.progress.selector_mut(group) {
                if selector.reconcile(mode, &node.children, self.random.as_mut()) {
                    changed.push(group.clone());
                }
            } else {
                // A group the engine meets for the first time continues where the saved
                // progress left it, when it still fits.
                let mut selector = GroupSelector::new(group, mode, &node.children);
                let stale = self
                    .progress
                    .saved(group)
                    .is_some_and(|saved| !selector.apply(saved));
                self.progress.insert(selector);
                if stale {
                    self.progress.drop(std::slice::from_ref(group));
                }
            }
        }

        self.library = library;
        // A sound that was moved reports the ancestors it left and the ones it gained.
        self.manager.refresh_paths(&self.library);
        for group in changed {
            self.capture_and_notify(&group);
        }
    }

    /// Launches a sound or a group (`play()`).
    ///
    /// * A group with the `SkipWhenPlaying` policy that has a copy playing skips the launch:
    ///   nothing is stopped and the progress does not move.
    /// * A group without any playable sound is a no-op that only raises a `playError` event.
    /// * With Overlap off, what plays is stopped first.
    ///
    /// The settings decide whether the copies loop and on which devices they play; `soft_error`
    /// goes to the UI with the `play` event. An unknown uuid is [`CoreError::NotFound`], and
    /// so is an audio engine that refuses the whole batch (after the launch was unwound).
    pub fn play(
        &mut self,
        boards: &[SoundboardData],
        uuid: &str,
        soft_error: bool,
    ) -> Result<(), CoreError> {
        self.sync(boards);
        let Some(node) = self.library.get(uuid).filter(|node| node.is_playable()) else {
            return Err(CoreError::NotFound(format!("playable {uuid}")));
        };
        let is_group = node.is_group();
        // Reject busy "skipWhenPlaying" groups before stopping anything, so the current
        // sound keeps playing and Sequence/Shuffle cursors do not advance.
        let skips_when_busy = matches!(
            node.kind,
            NodeKind::Group {
                busy_policy: GroupBusyPolicy::SkipWhenPlaying,
                ..
            }
        );
        if skips_when_busy && self.manager.is_source_busy(uuid) {
            return Ok(());
        }

        // An empty group (or one holding only empty nested groups) is a no-op: keep the
        // current audio playing, leave the progress untouched and only report it as a soft
        // error.
        if is_group && !self.library.has_playable_sounds(uuid) {
            self.manager
                .emit(AppEvent::PlayError(GROUP_EMPTY_MESSAGE.to_owned()));
            return Ok(());
        }

        if !self.overlap() {
            self.manager.stop_all_internal(&mut self.progress);
        }

        // Snapshot every group the launch can advance, the nested ones included, before the
        // selection moves their Sequence/Shuffle cursors.
        let snapshots = if is_group {
            self.snapshot_groups(uuid)
        } else {
            Vec::new()
        };
        let mut ancestors = Vec::new();
        let mut selected = Vec::new();
        if self
            .select_from(uuid, &mut ancestors, &mut selected)
            .is_err()
        {
            // A nested group turned out to be empty: the launch plays nothing and consumes
            // nothing.
            for snapshot in &snapshots {
                if self
                    .progress
                    .selector(&snapshot.group)
                    .is_some_and(|selector| {
                        selector.progress_version() != snapshot.progress_version_before
                    })
                {
                    self.progress
                        .undo_launch(&snapshot.group, &snapshot.progress_before);
                }
            }
            self.manager
                .emit(AppEvent::PlayError(GROUP_EMPTY_MESSAGE.to_owned()));
            return Ok(());
        }

        let advanced = self.advanced_groups(&snapshots);
        let copies: Vec<LaunchCopy> = selected
            .iter()
            .map(|sound| LaunchCopy {
                sound: PlayableUuid(sound.sound.clone()),
                instance: InstanceId::new(),
                path: self.library.hierarchy(&sound.sound),
                ancestors: sound.ancestors.clone(),
            })
            .collect();
        let groups = self.manager.track_launch(advanced, &copies);

        let sounds: Vec<AudioLaunchItem> = copies
            .iter()
            .zip(&selected)
            .map(|(copy, sound)| AudioLaunchItem {
                uuid: copy.sound.clone(),
                instance_id: copy.instance.clone(),
                path: sound.path.clone(),
                volume: sound.volume as f32,
            })
            .collect();
        let targets = OutputTargets::from_settings(&self.settings);
        let args = PlayArgs {
            data: PlayData {
                sounds,
                devices: targets.to_devices(),
                loops: self.settings.action_is_on(ActionName::ToggleSoundLooping),
            },
            soft_error,
        };
        let request = LaunchRequest {
            source: PlayableUuid(uuid.to_owned()),
            hierarchy: self.library.hierarchy(uuid),
            copies,
            groups,
        };
        self.manager
            .launch(request, args, targets, &mut self.progress)
    }

    /// Stops every sound under a playable, the sounds nested in a group included (`stop()`).
    /// An explicit stop consumes the variant: the progress of the launches that were stopped
    /// is committed.
    pub fn stop(&mut self, boards: &[SoundboardData], uuid: &str) -> Result<(), CoreError> {
        self.sync(boards);
        let sounds = self
            .library
            .sounds_under(uuid)
            .ok_or_else(|| CoreError::NotFound(format!("playable {uuid}")))?;
        let sounds: Vec<PlayableUuid> = sounds.into_iter().map(PlayableUuid).collect();
        self.manager.stop_sounds(&sounds, &mut self.progress);
        Ok(())
    }

    /// Stops everything (`stopAll()`). Lets the push to talk keys go when nothing plays
    /// anymore.
    pub fn stop_all(&mut self, boards: &[SoundboardData]) {
        self.sync(boards);
        self.manager.stop_all(&mut self.progress);
    }

    /// Manually resets the playback progress of a group (`resetGroupProgress()`): it returns
    /// to the state before its first launch, from the next launch on. What plays is not
    /// stopped.
    pub fn reset_progress(
        &mut self,
        boards: &[SoundboardData],
        group_uuid: &str,
    ) -> Result<(), CoreError> {
        self.sync(boards);
        if !self.library.is_group(group_uuid) {
            return Err(CoreError::NotFound(format!("group {group_uuid}")));
        }
        if let Some(selector) = self.progress.selector_mut(group_uuid) {
            selector.reset();
        }
        self.capture_and_notify(group_uuid);
        Ok(())
    }

    /// Handles a report of the audio engine about one launched copy: `Started` confirms the
    /// launch, `Ended` settles it and `Failed` rolls it back. A report about a copy the engine
    /// does not know, or that it heard twice, changes nothing.
    pub fn handle_event(&mut self, event: &PlaybackEvent) {
        self.manager.handle_event(event, &mut self.progress);
    }

    /// Commits the progress of the launches that started playing but have not settled yet,
    /// e.g. because a long or looped sound is still playing when the app exits. A launch whose
    /// start was not confirmed is left out: its variant is not consumed. To call right before
    /// [`PlaybackStateData`] is saved on exit.
    pub fn commit_started_launches(&mut self) {
        self.manager.commit_started_launches(&mut self.progress);
    }

    /// The uuids of the sounds currently playing, one per copy.
    pub fn playing_instances(&self) -> Vec<PlayableUuid> {
        self.manager.playing_instances()
    }

    /// The number of copies of the sound that are playing.
    pub fn get_playing_instance_count(&self, sound_uuid: &str) -> usize {
        self.manager.get_playing_instance_count(sound_uuid)
    }

    pub fn is_any_playing(&self) -> bool {
        self.manager.is_any_playing()
    }

    /// Whether the push to talk keys are held down at the moment.
    pub fn is_ptt_held(&self) -> bool {
        self.manager.is_ptt_held()
    }

    /// The UI-facing snapshot of the progress of a group (`getProgressView()`), as the engine
    /// holds it right now.
    pub fn progress_view(&self, group_uuid: &str) -> Option<GroupProgressView> {
        self.progress.view(group_uuid)
    }

    /// What `playbackState.json` is to hold: the last confirmed progress of every group.
    pub fn playback_state(&self) -> &PlaybackStateData {
        self.progress.persisted()
    }

    /// Whether the persisted progress moved on since the last call; forgets that it did.
    pub fn take_state_changes(&mut self) -> bool {
        self.progress.take_changes()
    }

    /// Whether sounds play over each other (the `toggleSoundOverlap` quick action).
    fn overlap(&self) -> bool {
        self.settings.action_is_on(ActionName::ToggleSoundOverlap)
    }

    /// The group and every group nested in it, captured before a launch.
    fn snapshot_groups(&mut self, group: &str) -> Vec<GroupSnapshot> {
        let mut groups = vec![group.to_owned()];
        groups.extend(self.library.nested_groups(group));
        groups
            .into_iter()
            .map(|group| {
                let selector = self
                    .progress
                    .selector(&group)
                    .expect("sync registered every group");
                GroupSnapshot {
                    progress_before: selector.capture(),
                    progress_version_before: selector.progress_version(),
                    group,
                }
            })
            .collect()
    }

    /// Walks down from a playable and chooses the sounds the launch plays, advancing every
    /// group it passes through. `ancestors` is the way down: the groups chosen so far, the
    /// launched one first.
    fn select_from(
        &mut self,
        uuid: &str,
        ancestors: &mut Vec<String>,
        selected: &mut Vec<Selected>,
    ) -> Result<(), EmptyGroup> {
        let Some(kind) = self.library.get(uuid).map(|node| node.kind.clone()) else {
            return Err(EmptyGroup);
        };
        match kind {
            NodeKind::Sound { path } => selected.push(Selected {
                sound: uuid.to_owned(),
                path,
                volume: self.library.effective_volume(uuid),
                ancestors: ancestors.clone(),
            }),
            NodeKind::Group { .. } => {
                let selector = self
                    .progress
                    .selector_mut(uuid)
                    .expect("sync registered every group");
                let children = selector.select(self.random.as_mut())?;
                ancestors.push(uuid.to_owned());
                for child in children {
                    self.select_from(&child, ancestors, selected)?;
                }
                ancestors.pop();
            }
            NodeKind::Soundboard => return Err(EmptyGroup),
        }
        Ok(())
    }

    /// The groups the launch advanced (`getLaunchGroups()`): the launched one, and every
    /// nested one that consumed a variant while the launch chose its sounds.
    fn advanced_groups(&self, snapshots: &[GroupSnapshot]) -> Vec<AdvancedGroup> {
        snapshots
            .iter()
            .enumerate()
            .filter(|(index, snapshot)| {
                *index == 0
                    || self
                        .progress
                        .selector(&snapshot.group)
                        .is_some_and(|selector| {
                            selector.progress_version() != snapshot.progress_version_before
                        })
            })
            .map(|(_, snapshot)| {
                let selector = self
                    .progress
                    .selector(&snapshot.group)
                    .expect("sync registered every group");
                AdvancedGroup {
                    group: snapshot.group.clone(),
                    progress_before: snapshot.progress_before.clone(),
                    progress_after: selector.capture(),
                    run_version_after: selector.run_version(),
                    reset_version_after: selector.reset_version(),
                }
            })
            .collect()
    }

    /// Stores the progress of a group for persistence and tells the UI (`captureProgress()`).
    fn capture_and_notify(&mut self, group: &str) {
        self.progress.capture(group);
        if let Some(view) = self.progress.view(group) {
            self.manager.emit(AppEvent::GroupProgressChanged(view));
        }
    }

    // What the ported tests of the fork look at, the way those tests read the private fields
    // of `AudioManager` and `Group`.
    #[cfg(test)]
    pub(crate) fn test_pending_launch_count(&self) -> usize {
        self.manager.pending_launch_count()
    }

    #[cfg(test)]
    pub(crate) fn test_history_len(&self, group_uuid: &str) -> Option<usize> {
        self.manager.history_len(group_uuid)
    }

    #[cfg(test)]
    pub(crate) fn test_capture_progress(&self, group_uuid: &str) -> Option<GroupProgress> {
        self.progress
            .selector(group_uuid)
            .map(GroupSelector::capture)
    }

    #[cfg(test)]
    pub(crate) fn test_progress_version(&self, group_uuid: &str) -> u64 {
        self.progress.selector(group_uuid).map_or_else(
            || panic!("group {group_uuid} is not known"),
            GroupSelector::progress_version,
        )
    }

    #[cfg(test)]
    pub(crate) fn test_run_version(&self, group_uuid: &str) -> u64 {
        self.progress.selector(group_uuid).map_or_else(
            || panic!("group {group_uuid} is not known"),
            GroupSelector::run_version,
        )
    }

    #[cfg(test)]
    pub(crate) fn test_children(&self, group_uuid: &str) -> Vec<String> {
        self.library.children(group_uuid).to_vec()
    }

    /// The groups captured for persistence, in order: what `trackCaptures` records.
    #[cfg(test)]
    pub(crate) fn test_captures(&self) -> Vec<String> {
        self.progress.captures().to_vec()
    }
}

impl Drop for PlaybackEngine {
    /// A sound may still play when the engine goes away: the push to talk keys must not stay
    /// down.
    fn drop(&mut self) {
        self.manager.release_ptt();
    }
}
