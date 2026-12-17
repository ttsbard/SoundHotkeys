//! The launches: what plays now, which launches the audio engine confirmed, and what becomes
//! of the progress of the groups when a launch settles, is stopped or fails to start. The port
//! of `AudioManager` (`src/main/managers/audioManager.ts`).
//!
//! The sounds are started through [`AudioBackend`], which reports every launched copy back by
//! its [`InstanceId`] as a [`PlaybackEvent`] the engine hands to
//! [`PlaybackManager::handle_event`]. With Overlap on, the same sound plays in several copies
//! at once (directly and through a group), so a report is matched to its copy by the instance
//! id, never by the sound.
//!
//! # Commit and rollback
//!
//! A launch advances the selectors of the groups that chose a sound at once; the persisted
//! progress follows only once the launch is known to count:
//!
//! * [`PlaybackEvent::Started`] confirms the launch: from then on its variant is consumed,
//!   even when the application closes before the sound ends
//!   ([`PlaybackManager::commit_started_launches`]).
//! * [`PlaybackEvent::Ended`] and an explicit stop settle the launch: the progress of every
//!   group branch that owns the copy is committed.
//! * [`PlaybackEvent::Failed`] rolls a branch back, but only once every copy of the branch
//!   failed: the variant is not consumed.
//!
//! With Overlap on, launches of the same group overlap, and an older one can fail after a
//! newer one already moved the cursor. The rollback is therefore deferred until no newer
//! launch protects the cursor, and what a commit persists is the progress of that launch
//! (`progress_after`), never the cursor of a newer unconfirmed one.

use std::{collections::HashMap, sync::Arc};

use ms_core::{
    models::GroupProgress,
    playback::{InstanceId, OutputTargets, PlayArgs, PlayableUuid, PlaybackEvent},
    ports::{AppEvent, AudioBackend, CoreError, EventSink, InputBackend},
};

use crate::{state::ProgressStore, tree::Library};

/// An active playing instance: one launched copy of a sound, tied to the base it was launched
/// from.
#[derive(Debug, Clone)]
struct PlayingInstance {
    /// Identifies this copy. With Overlap the same sound can play several times at once
    /// (directly and through a group), so the sound uuid alone does not tell the copies apart.
    instance_id: InstanceId,
    sound_uuid: PlayableUuid,
    /// The uuid of the playable the instance was launched from.
    source_uuid: PlayableUuid,
    /// Set once the audio engine reported that the sound is playing.
    started: bool,
    /// Uuids from the soundboard down to the sound: what the `playing` and `notPlaying`
    /// events are made of.
    path: Vec<String>,
}

/// A group the launch advanced, with what is needed to commit or roll back its progress
/// (`LaunchGroup`).
#[derive(Debug, Clone)]
struct LaunchGroup {
    group: String,
    /// Progress of the group before the launch advanced its Sequence/Shuffle cursors. Used to
    /// roll back failed starts so a variant is not consumed.
    progress_before: GroupProgress,
    /// Progress right after the launch chose its sound, used when a newer unconfirmed launch
    /// has already moved the group's in-memory cursor further ahead.
    progress_after: GroupProgress,
    /// Run generation of the group right after the launch advanced it. The rollback is only
    /// applied while the generation still matches: a manual reset, a mode change or a newer
    /// launch that happened in the meantime is not overwritten. Reorders and composition edits
    /// keep the rollback applicable: the group then restores the snapshot by uuid or
    /// reconciles it with the changed composition.
    run_version_after: u64,
    /// Reset generation right after the launch, so a manual reset or mode change is not
    /// overwritten.
    reset_version_after: u64,
    /// Monotonic launch order, so an older launch finishing late never overwrites a newer
    /// confirmed one.
    launch_seq: u64,
    /// Instances from this group's branch only (for Combine, each child branch settles
    /// independently).
    branch_instance_ids: Vec<InstanceId>,
    /// Failed instances from this branch; the branch rolls back only when all of them fail.
    failed_instance_ids: Vec<InstanceId>,
    confirmed: bool,
    failed: bool,
    rolled_back: bool,
    settled: bool,
}

/// A group playback that was accepted but has not settled (ended or been stopped) yet.
#[derive(Debug)]
struct PendingLaunch {
    /// Every group that chose a sound for the launch, outermost first, by id.
    groups: Vec<u64>,
}

/// The run generation and the reset generation of a group right after a launch advanced it.
#[derive(Debug, Clone, Copy)]
struct RunVersion {
    reset_version: u64,
    run_version: u64,
}

/// A group as it was right before a launch touched it, and right after.
#[derive(Debug, Clone)]
pub(crate) struct AdvancedGroup {
    pub(crate) group: String,
    pub(crate) progress_before: GroupProgress,
    pub(crate) progress_after: GroupProgress,
    pub(crate) run_version_after: u64,
    pub(crate) reset_version_after: u64,
}

/// One launched copy of a sound, before it starts.
#[derive(Debug, Clone)]
pub(crate) struct LaunchCopy {
    pub(crate) sound: PlayableUuid,
    pub(crate) instance: InstanceId,
    /// Uuids from the soundboard down to the sound.
    pub(crate) path: Vec<String>,
    /// The groups the sound was chosen through, the launched one first.
    pub(crate) ancestors: Vec<String>,
}

/// A launch ready to start.
#[derive(Debug)]
pub(crate) struct LaunchRequest {
    /// The playable the launch was started from.
    pub(crate) source: PlayableUuid,
    /// Uuids from the soundboard down to the launched playable.
    pub(crate) hierarchy: Vec<String>,
    pub(crate) copies: Vec<LaunchCopy>,
    /// The groups the launch advanced, outermost first, as [`PlaybackManager::track_launch`]
    /// returned them.
    pub(crate) groups: Vec<u64>,
}

/// What plays, and what becomes of the progress of the groups.
pub(crate) struct PlaybackManager {
    audio: Arc<dyn AudioBackend>,
    input: Arc<dyn InputBackend>,
    sink: Arc<dyn EventSink>,
    /// The keys to hold while a sound plays (push to talk).
    ptt_keys: Vec<u32>,
    /// Currently playing instances, tracked by launch and sound uuid.
    active_instances: Vec<PlayingInstance>,
    /// Accepted group launches that have not settled yet, used to commit or roll back progress.
    pending: Vec<PendingLaunch>,
    /// Every group branch of the launches that were neither settled nor rolled back and
    /// forgotten yet, by id. The same branch is part of a pending launch and of the history
    /// of its group.
    launch_groups: HashMap<u64, LaunchGroup>,
    /// The branches of the launches of each group, oldest first (`groupLaunches`).
    histories: HashMap<String, Vec<u64>>,
    next_launch_group_id: u64,
    next_launch_seq: u64,
    last_committed_seq: HashMap<String, u64>,
    latest_run_version: HashMap<String, RunVersion>,
    /// The handle of the push to talk hold, while a sound plays.
    ptt_handle: Option<String>,
}

impl PlaybackManager {
    pub(crate) fn new(
        audio: Arc<dyn AudioBackend>,
        input: Arc<dyn InputBackend>,
        sink: Arc<dyn EventSink>,
    ) -> Self {
        Self {
            audio,
            input,
            sink,
            ptt_keys: Vec::new(),
            active_instances: Vec::new(),
            pending: Vec::new(),
            launch_groups: HashMap::new(),
            histories: HashMap::new(),
            next_launch_group_id: 0,
            next_launch_seq: 0,
            last_committed_seq: HashMap::new(),
            latest_run_version: HashMap::new(),
            ptt_handle: None,
        }
    }

    pub(crate) fn set_ptt_keys(&mut self, keys: &[u32]) {
        self.ptt_keys = keys.to_vec();
    }

    pub(crate) fn emit(&self, event: AppEvent) {
        self.sink.emit(event);
    }

    // ---------------------------------------------------------------------------------
    // Queries
    // ---------------------------------------------------------------------------------

    /// The uuids of the sounds currently playing, one per copy.
    pub(crate) fn playing_instances(&self) -> Vec<PlayableUuid> {
        self.active_instances
            .iter()
            .map(|instance| instance.sound_uuid.clone())
            .collect()
    }

    /// The number of copies of the sound that are playing.
    pub(crate) fn get_playing_instance_count(&self, sound_uuid: &str) -> usize {
        self.active_instances
            .iter()
            .filter(|instance| instance.sound_uuid.0 == sound_uuid)
            .count()
    }

    pub(crate) fn is_any_playing(&self) -> bool {
        !self.active_instances.is_empty()
    }

    /// Whether the playable has active playing instances that were launched from it.
    pub(crate) fn is_source_busy(&self, source_uuid: &str) -> bool {
        self.active_instances
            .iter()
            .any(|instance| instance.source_uuid.0 == source_uuid)
    }

    pub(crate) fn is_ptt_held(&self) -> bool {
        self.ptt_handle.is_some()
    }

    // ---------------------------------------------------------------------------------
    // Launch
    // ---------------------------------------------------------------------------------

    /// Takes note of the groups a launch advanced (`getLaunchGroups()`): every group that
    /// consumed a variant while the launch chose its sounds, paired with only the instances
    /// from its own branch. Returns their ids, outermost first; a group without an instance in
    /// its branch is left out.
    pub(crate) fn track_launch(
        &mut self,
        advanced: Vec<AdvancedGroup>,
        copies: &[LaunchCopy],
    ) -> Vec<u64> {
        let mut branches: HashMap<String, Vec<InstanceId>> = advanced
            .iter()
            .map(|group| (group.group.clone(), Vec::new()))
            .collect();
        for copy in copies {
            for group in &copy.ancestors {
                if let Some(branch) = branches.get_mut(group) {
                    branch.push(copy.instance.clone());
                }
            }
        }

        self.next_launch_seq += 1;
        let launch_seq = self.next_launch_seq;
        let mut ids = Vec::new();
        for group in advanced {
            let branch_instance_ids = branches.remove(&group.group).unwrap_or_default();
            if branch_instance_ids.is_empty() {
                continue;
            }
            self.next_launch_group_id += 1;
            let id = self.next_launch_group_id;
            self.latest_run_version.insert(
                group.group.clone(),
                RunVersion {
                    reset_version: group.reset_version_after,
                    run_version: group.run_version_after,
                },
            );
            self.histories
                .entry(group.group.clone())
                .or_default()
                .push(id);
            self.launch_groups.insert(
                id,
                LaunchGroup {
                    group: group.group,
                    progress_before: group.progress_before,
                    progress_after: group.progress_after,
                    run_version_after: group.run_version_after,
                    reset_version_after: group.reset_version_after,
                    launch_seq,
                    branch_instance_ids,
                    failed_instance_ids: Vec::new(),
                    confirmed: false,
                    failed: false,
                    rolled_back: false,
                    settled: false,
                },
            );
            ids.push(id);
        }
        ids
    }

    /// Starts the copies and tells the UI about the launch. The groups the launch advanced
    /// were registered with [`PlaybackManager::track_launch`] first.
    ///
    /// When the audio engine refuses the whole batch, nothing was started: every copy is
    /// handled as a start that failed, which unwinds the launch, and the error is returned.
    pub(crate) fn launch(
        &mut self,
        request: LaunchRequest,
        args: PlayArgs,
        targets: OutputTargets,
        progress: &mut ProgressStore,
    ) -> Result<(), CoreError> {
        for &id in &request.groups {
            if let Some(view) = progress.view(&self.launch_groups[&id].group) {
                self.emit(AppEvent::GroupProgressChanged(view));
            }
        }

        self.active_instances
            .extend(request.copies.iter().map(|copy| PlayingInstance {
                instance_id: copy.instance.clone(),
                sound_uuid: copy.sound.clone(),
                source_uuid: request.source.clone(),
                started: false,
                path: copy.path.clone(),
            }));
        if !request.groups.is_empty() {
            self.pending.push(PendingLaunch {
                groups: request.groups,
            });
        }

        // No problem notifying multiple times for the same sound.
        let mut playing = request.hierarchy.clone();
        playing.extend(request.copies.iter().map(|copy| copy.sound.0.clone()));
        self.emit(AppEvent::Play(args.clone()));
        self.emit(AppEvent::Playing(playing));

        let started = self
            .audio
            .play_batch(args.data.sounds, targets, args.data.loops);
        if let Err(error) = &started {
            // Every copy failed to start: the launch is unwound the way a late failure is.
            let failed = request
                .copies
                .iter()
                .map(|copy| (copy.instance.clone(), error.to_string()))
                .collect::<Vec<_>>();
            for (instance_id, reason) in failed {
                self.emit(AppEvent::Playback(PlaybackEvent::Failed {
                    instance_id,
                    reason,
                }));
            }
            for copy in &request.copies {
                self.start_failed(&copy.instance, progress);
            }
        }
        self.update_ptt_state();
        started
    }

    // ---------------------------------------------------------------------------------
    // Settling
    // ---------------------------------------------------------------------------------

    /// Handles a report of the audio engine about one launched copy.
    pub(crate) fn handle_event(&mut self, event: &PlaybackEvent, progress: &mut ProgressStore) {
        match event {
            PlaybackEvent::Started { instance_id } => self.sound_started(instance_id),
            PlaybackEvent::Ended { instance_id } => self.instance_ended(instance_id, progress),
            PlaybackEvent::Failed { instance_id, .. } => self.start_failed(instance_id, progress),
            PlaybackEvent::Progress { .. } => {}
        }
    }

    /// Takes note that the copy the audio engine reported is playing (`soundStarted()`). A
    /// launch that started consumed its variant, even when the app exits before the sound ends.
    pub(crate) fn sound_started(&mut self, instance_id: &InstanceId) {
        if let Some(instance) = self
            .active_instances
            .iter_mut()
            .find(|instance| instance.instance_id == *instance_id)
        {
            instance.started = true;
        }
        for id in self.pending.iter().flat_map(|launch| launch.groups.iter()) {
            let launch_group = self
                .launch_groups
                .get_mut(id)
                .expect("a pending launch refers to its branches");
            if launch_group.branch_instance_ids.contains(instance_id) {
                launch_group.confirmed = true;
            }
        }
    }

    /// Settles the copy the audio engine reported as ended (`stopInstance()`): removes it and
    /// commits the progress of its launch, whose consumed variant is final now.
    pub(crate) fn instance_ended(
        &mut self,
        instance_id: &InstanceId,
        progress: &mut ProgressStore,
    ) {
        let Some(index) = self
            .active_instances
            .iter()
            .position(|instance| instance.instance_id == *instance_id)
        else {
            return; // Already stopped or unknown.
        };
        self.remove_instance(index);
        self.commit_pending_launch_of(instance_id, progress);
    }

    /// Handles a copy that failed to start (`startFailed()`): rolls back the group progress
    /// its launch had already advanced and removes the instance. Other copies of the same
    /// sound are not touched.
    pub(crate) fn start_failed(&mut self, instance_id: &InstanceId, progress: &mut ProgressStore) {
        self.rollback_pending_launch_of(instance_id, progress);
        if let Some(index) = self
            .active_instances
            .iter()
            .position(|instance| instance.instance_id == *instance_id)
        {
            self.remove_instance(index);
        }
    }

    /// Commits the progress of the launches that started playing but have not settled yet,
    /// e.g. because a long or looped sound is still playing when the app exits. A launch whose
    /// start was not confirmed is left out: its earlier progress stays the persisted one, so
    /// its variant is not consumed. Called right before the playback state is saved on exit.
    pub(crate) fn commit_started_launches(&mut self, progress: &mut ProgressStore) {
        let ids: Vec<u64> = self
            .pending
            .iter()
            .flat_map(|launch| launch.groups.iter().copied())
            .collect();
        for id in ids {
            let started = {
                let launch_group = &self.launch_groups[&id];
                !launch_group.settled
                    && self.active_instances.iter().any(|instance| {
                        instance.started
                            && launch_group
                                .branch_instance_ids
                                .contains(&instance.instance_id)
                    })
            };
            if started {
                self.commit_launch_group(id, progress);
            }
        }
    }

    // ---------------------------------------------------------------------------------
    // Stopping
    // ---------------------------------------------------------------------------------

    /// Stops every copy of the given sounds (`stopMultiple()`).
    pub(crate) fn stop_sounds(
        &mut self,
        sound_uuids: &[PlayableUuid],
        progress: &mut ProgressStore,
    ) {
        let playing_before = self.hierarchies();
        for uuid in sound_uuids {
            let stopped = self.take_copies_of(uuid);
            if stopped.is_empty() {
                continue;
            }
            for instance_id in &stopped {
                self.audio.stop_instance(instance_id.as_str());
            }
            self.settle_stopped(uuid, stopped, progress);
        }
        self.update_ptt_state();
        self.notify_changes(playing_before);
    }

    /// Stops everything (`stopAll()`).
    pub(crate) fn stop_all(&mut self, progress: &mut ProgressStore) {
        self.stop_all_internal(progress);
        self.update_ptt_state();
    }

    /// Stops everything without touching push to talk (`stopAllInternal()`): a launch that
    /// replaces what plays keeps the keys held across the switch.
    pub(crate) fn stop_all_internal(&mut self, progress: &mut ProgressStore) {
        let playing_before = self.hierarchies();
        let playing = self.playing_instances();
        if playing.is_empty() {
            return;
        }
        self.audio.stop_all();
        for uuid in &playing {
            let stopped = self.take_copies_of(uuid);
            self.settle_stopped(uuid, stopped, progress);
        }
        self.notify_changes(playing_before);
    }

    /// Takes every copy of the sound out of the active ones and gives their instance ids.
    fn take_copies_of(&mut self, sound_uuid: &PlayableUuid) -> Vec<InstanceId> {
        let stopped = self
            .active_instances
            .iter()
            .filter(|instance| instance.sound_uuid == *sound_uuid)
            .map(|instance| instance.instance_id.clone())
            .collect();
        self.active_instances
            .retain(|instance| instance.sound_uuid != *sound_uuid);
        stopped
    }

    /// Reports the copies of a sound as stopped and commits the progress of the launches they
    /// belonged to: an explicit stop consumes the variant.
    fn settle_stopped(
        &mut self,
        sound_uuid: &PlayableUuid,
        stopped: Vec<InstanceId>,
        progress: &mut ProgressStore,
    ) {
        if stopped.is_empty() {
            return;
        }
        self.emit(AppEvent::Stop(sound_uuid.clone()));
        for instance_id in stopped {
            self.commit_pending_launch_of(&instance_id, progress);
        }
    }

    /// Removes a single active instance and sends the appropriate notifications.
    fn remove_instance(&mut self, index: usize) {
        let uuid = self.active_instances[index].sound_uuid.clone();
        let playing_before = self.hierarchies();
        self.active_instances.remove(index);
        self.notify_changes(playing_before);
        if self.get_playing_instance_count(&uuid.0) == 0 {
            self.emit(AppEvent::Stop(uuid));
        }
        self.update_ptt_state();
    }

    /// The uuids from the soundboard down to each playing sound, one path per sound, in the
    /// order the copies started.
    fn hierarchies(&self) -> Vec<Vec<String>> {
        let mut seen: Vec<&str> = Vec::new();
        self.active_instances
            .iter()
            .filter(|instance| {
                let first = !seen.contains(&instance.sound_uuid.0.as_str());
                seen.push(&instance.sound_uuid.0);
                first
            })
            .map(|instance| instance.path.clone())
            .collect()
    }

    /// Tells the UI which playables stopped playing and which started (`notifyChanges()`):
    /// a uuid is dropped when no playing sound lies in it anymore, and added when one does.
    fn notify_changes(&self, playing_before: Vec<Vec<String>>) {
        let flat =
            |paths: &[Vec<String>]| -> Vec<String> { paths.iter().flatten().cloned().collect() };
        let before = flat(&playing_before);
        let after = flat(&self.hierarchies());
        let removed: Vec<String> = before
            .iter()
            .filter(|uuid| !after.contains(uuid))
            .cloned()
            .collect();
        let added: Vec<String> = after
            .iter()
            .filter(|uuid| !before.contains(uuid))
            .cloned()
            .collect();
        if !removed.is_empty() {
            self.emit(AppEvent::NotPlaying(removed));
        }
        if !added.is_empty() {
            self.emit(AppEvent::Playing(added));
        }
    }

    /// Brings the paths of the playing copies in line with the soundboards (`notifyMove()`):
    /// a sound that was moved reports the ancestors it left and the ones it gained.
    pub(crate) fn refresh_paths(&mut self, library: &Library) {
        let playing_before = self.hierarchies();
        let mut moved = false;
        for instance in &mut self.active_instances {
            if let Some(node) = library.get(&instance.sound_uuid.0) {
                let path = library.hierarchy(&node.uuid);
                moved |= instance.path != path;
                instance.path = path;
            }
        }
        if moved {
            self.notify_changes(playing_before);
        }
    }

    /// Forgets a group that does not exist anymore, together with the launches tracked for it.
    pub(crate) fn forget_group(&mut self, group: &str) {
        self.last_committed_seq.remove(group);
        self.latest_run_version.remove(group);
        for id in self.histories.remove(group).unwrap_or_default() {
            self.launch_groups.remove(&id);
        }
        self.pending.retain_mut(|launch| {
            launch.groups.retain(|id| {
                self.launch_groups
                    .get(id)
                    .is_some_and(|entry| entry.group != group)
            });
            !launch.groups.is_empty()
        });
    }

    // ---------------------------------------------------------------------------------
    // Push to talk
    // ---------------------------------------------------------------------------------

    /// Holds the push to talk keys while at least one copy plays and lets them go when the
    /// last one ended or was stopped (`updatePTTState()`).
    fn update_ptt_state(&mut self) {
        if !self.is_any_playing() {
            self.release_ptt();
        } else if self.ptt_handle.is_none() && !self.ptt_keys.is_empty() {
            // Holding is best effort, like `holdKeys()` is in the fork: a hold that fails is
            // tried again at the next change.
            self.ptt_handle = self.input.hold_ptt(&self.ptt_keys).ok();
        }
    }

    /// Lets the push to talk keys go, if they are held.
    pub(crate) fn release_ptt(&mut self) {
        if let Some(handle) = self.ptt_handle.take() {
            self.input.release_ptt(&handle);
        }
    }

    // ---------------------------------------------------------------------------------
    // Commit and rollback
    // ---------------------------------------------------------------------------------

    /// Commits the progress of every unsettled group branch that owns the copy. Called when
    /// the copy settles normally (its natural end or an explicit stop).
    fn commit_pending_launch_of(&mut self, instance_id: &InstanceId, progress: &mut ProgressStore) {
        for index in (0..self.pending.len()).rev() {
            let ids = self.pending[index].groups.clone();
            for id in ids {
                let commit = {
                    let launch_group = &self.launch_groups[&id];
                    !launch_group.settled && launch_group.branch_instance_ids.contains(instance_id)
                };
                if commit {
                    self.commit_launch_group(id, progress);
                }
            }
            if self.pending[index]
                .groups
                .iter()
                .all(|id| self.launch_groups[id].settled)
            {
                self.retire_launch(index);
            }
        }
    }

    /// Records a failed copy on every unsettled group branch that owns it and rolls back a
    /// branch only when every copy in that branch has failed.
    fn rollback_pending_launch_of(
        &mut self,
        instance_id: &InstanceId,
        progress: &mut ProgressStore,
    ) {
        for index in (0..self.pending.len()).rev() {
            let ids = self.pending[index].groups.clone();
            for id in ids {
                let branch_failed = {
                    let launch_group = self
                        .launch_groups
                        .get_mut(&id)
                        .expect("a pending launch refers to its branches");
                    if launch_group.settled
                        || !launch_group.branch_instance_ids.contains(instance_id)
                    {
                        false
                    } else {
                        launch_group.failed_instance_ids.push(instance_id.clone());
                        launch_group.failed_instance_ids.len()
                            >= launch_group.branch_instance_ids.len()
                    }
                };
                if !branch_failed {
                    continue;
                }
                let launch_group = self
                    .launch_groups
                    .get_mut(&id)
                    .expect("a pending launch refers to its branches");
                launch_group.settled = true;
                launch_group.failed = true;
                self.apply_deferred_rollback(id, progress);
            }
            if self.pending[index]
                .groups
                .iter()
                .all(|id| self.launch_groups[id].settled)
            {
                self.retire_launch(index);
            }
        }
    }

    /// Persists the confirmed progress of one group branch (`commitLaunchGroup()`) without
    /// letting an older launch overwrite a newer confirmed one or an unconfirmed newer launch
    /// leak its cursor.
    fn commit_launch_group(&mut self, id: u64, progress: &mut ProgressStore) {
        let Some(launch_group) = self.launch_groups.get_mut(&id) else {
            return;
        };
        if launch_group.settled {
            return;
        }
        launch_group.settled = true;
        launch_group.confirmed = true;
        let launch_group = self.launch_groups[&id].clone();
        let group = launch_group.group.as_str();

        let last_seq = self.last_committed_seq.get(group).copied().unwrap_or(0);
        // Belongs to an older launch than the one committed last, or to another reset
        // generation than the group is in (a manual reset, a mode change): nothing to persist.
        if launch_group.launch_seq <= last_seq
            || progress.reset_version(group) != Some(launch_group.reset_version_after)
        {
            self.prune_group_history(group, progress);
            return;
        }

        self.last_committed_seq
            .insert(group.to_owned(), launch_group.launch_seq);
        if progress.run_version(group) == Some(launch_group.run_version_after) {
            progress.capture(group);
        } else {
            // A newer unconfirmed launch moved the cursor: persist the progress of this one.
            progress.capture_snapshot(group, launch_group.progress_after);
        }
        self.prune_group_history(group, progress);
    }

    /// Rolls back a failed group branch together with any immediately preceding unconfirmed
    /// failed launches once no newer non-failed launch protects the cursor
    /// (`applyDeferredRollback()`). Never persists an earlier unconfirmed launch's progress.
    fn apply_deferred_rollback(&mut self, id: u64, progress: &mut ProgressStore) {
        let group = self.launch_groups[&id].group.clone();
        let current_reset_version = progress.reset_version(&group);
        let last_committed = self.last_committed_seq.get(&group).copied().unwrap_or(0);
        let (launch_seq, reset_version_after) = {
            let launch_group = &self.launch_groups[&id];
            (launch_group.launch_seq, launch_group.reset_version_after)
        };

        // Belongs to an older reset generation or precedes an already committed launch: free
        // it without rolling back newer progress.
        if Some(reset_version_after) != current_reset_version || launch_seq <= last_committed {
            self.launch_groups.get_mut(&id).unwrap().rolled_back = true;
            self.prune_group_history(&group, progress);
            return;
        }

        let history: Vec<u64> = match self.histories.get(&group) {
            Some(history) => history
                .iter()
                .copied()
                .filter(|&entry| {
                    let entry = &self.launch_groups[&entry];
                    Some(entry.reset_version_after) == current_reset_version
                        && entry.launch_seq > last_committed
                })
                .collect(),
            None => vec![id],
        };
        let has_newer_active = history.iter().any(|&entry| {
            let entry = &self.launch_groups[&entry];
            entry.launch_seq > launch_seq && !entry.failed && !entry.rolled_back
        });
        if has_newer_active {
            return;
        }

        let active_tail: Vec<u64> = history
            .iter()
            .copied()
            .filter(|&entry| !self.launch_groups[&entry].rolled_back)
            .collect();
        let mut failed_tail: Vec<u64> = Vec::new();
        for &entry in active_tail.iter().rev() {
            if !self.launch_groups[&entry].failed {
                break;
            }
            failed_tail.insert(0, entry);
        }
        if failed_tail.is_empty() {
            self.prune_group_history(&group, progress);
            return;
        }

        let earliest_failed = failed_tail[0];
        let tail_run_version = match self.latest_run_version.get(&group) {
            Some(latest) if Some(latest.reset_version) == current_reset_version => {
                latest.run_version
            }
            _ => self.launch_groups[&failed_tail[failed_tail.len() - 1]].run_version_after,
        };
        for &entry in &failed_tail {
            self.launch_groups.get_mut(&entry).unwrap().rolled_back = true;
        }

        // A manual reset or a newer launch touched the group meanwhile: the rollback does not
        // apply anymore.
        if progress.run_version(&group) != Some(tail_run_version) {
            self.prune_group_history(&group, progress);
            return;
        }

        let earliest = self.launch_groups[&earliest_failed].clone();
        progress.undo_launch(&group, &earliest.progress_before);

        // An unconfirmed launch before the failed ones keeps the persisted progress as it is.
        let has_prior_unconfirmed = active_tail.iter().any(|&entry| {
            let entry = &self.launch_groups[&entry];
            entry.launch_seq > last_committed
                && entry.launch_seq < earliest.launch_seq
                && !entry.confirmed
                && !entry.failed
        });
        if !has_prior_unconfirmed {
            progress.capture(&group);
        }
        if let Some(view) = progress.view(&group) {
            self.emit(AppEvent::GroupProgressChanged(view));
        }
        self.prune_group_history(&group, progress);
    }

    /// Drops settled or rolled-back branches once no unsettled launch still depends on them
    /// (`pruneGroupHistory()`).
    fn prune_group_history(&mut self, group: &str, progress: &ProgressStore) {
        let Some(history) = self.histories.get_mut(group) else {
            return;
        };
        let current_reset_version = progress.reset_version(group);
        let last_committed = self.last_committed_seq.get(group).copied().unwrap_or(0);

        let mut dropped = Vec::new();
        let mut kept = Vec::with_capacity(history.len());
        for &id in history.iter() {
            let entry = &self.launch_groups[&id];
            let stale = Some(entry.reset_version_after) != current_reset_version
                || entry.rolled_back
                || (entry.settled && entry.launch_seq <= last_committed);
            if stale {
                dropped.push(id);
            } else {
                kept.push(id);
            }
        }
        *history = kept;

        if !history.iter().any(|&id| !self.launch_groups[&id].settled) {
            // Nothing unsettled is left: the whole history goes.
            dropped.extend(self.histories.remove(group).unwrap_or_default());
        } else {
            // Any settled entry at or before the latest confirmed launch can never be part of
            // a future failed-tail rollback or unconfirmed boundary.
            let last_confirmed = history
                .iter()
                .rposition(|&id| self.launch_groups[&id].confirmed);
            if let Some(last_confirmed) = last_confirmed {
                let (before_or_at, after) = history.split_at(last_confirmed + 1);
                let kept: Vec<u64> = before_or_at
                    .iter()
                    .copied()
                    .filter(|&id| !self.launch_groups[&id].settled)
                    .collect();
                dropped.extend(
                    before_or_at
                        .iter()
                        .copied()
                        .filter(|&id| !kept.contains(&id)),
                );
                let after = after.to_vec();
                *history = kept;
                history.extend(after);
            }
            if history.is_empty() {
                dropped.extend(self.histories.remove(group).unwrap_or_default());
            }
        }

        for id in dropped {
            self.release_entry(id);
        }
    }

    /// Takes a launch out of the pending ones once all its branches settled, and frees the
    /// branches nothing refers to anymore.
    fn retire_launch(&mut self, index: usize) {
        let launch = self.pending.remove(index);
        for id in launch.groups {
            self.release_entry(id);
        }
    }

    /// Frees a branch once neither the history of its group nor a pending launch refers to it.
    fn release_entry(&mut self, id: u64) {
        let pending = self
            .pending
            .iter()
            .any(|launch| launch.groups.contains(&id));
        let in_history = self.histories.values().any(|history| history.contains(&id));
        if !pending && !in_history {
            self.launch_groups.remove(&id);
        }
    }

    // ---------------------------------------------------------------------------------
    // What the tests look at
    // ---------------------------------------------------------------------------------

    /// The number of accepted group launches that have not settled yet.
    #[cfg(test)]
    pub(crate) fn pending_launch_count(&self) -> usize {
        self.pending.len()
    }

    /// The number of branches remembered for the group, or `None` when none is.
    #[cfg(test)]
    pub(crate) fn history_len(&self, group: &str) -> Option<usize> {
        self.histories.get(group).map(Vec::len)
    }
}
