//! The commands over the soundboards and their playables: the port of `soundboardsCache.ts`
//! and of the soundboard half of `ipcHandler.ts` of the fork, with the tree operations in
//! `tree.rs`.
//!
//! What each change emits, and in what order, is what the fork's handlers emitted: the window
//! was written against it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ms_core::models::{
    BaseData, ContainerSortedArgs, GroupBusyPolicy, GroupData, GroupMode, PlayableAddedArgs,
    PlayableNode, PlayablesAddedArgs, SoundData, SoundboardAddedArgs, SoundboardData,
};
use ms_core::ports::{AppEvent, CoreError};
use ms_library::importer;
use ms_library::package;
use ms_library::paths::SOUND_EXTENSIONS;
use ms_library::storage::new_soundboard;
use ms_library::watcher::sync_linked_folder;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::commands::{on_blocking, on_core, on_core_result};
use crate::hotkey_conflicts::{self, HotkeyClaim};
use crate::ipc::CommandError;
use crate::native::name_is_before;
use crate::paths;
use crate::state::{
    backup_blocked_error, undo_change, App, AppState, Core, ImportAction, ImportFingerprint,
    PlayableView,
};
use crate::tree::{self, Place};

/// What a soundboard is called that the window did not name: where sounds go that are dropped
/// on the list of the soundboards.
const QUICK_SOUNDBOARD_NAME: &str = "New Soundboard";

/// The extension of a soundboard package.
const PACKAGE_EXTENSION: &str = "mspkg";

/// What came of adding sounds (`IAddSoundsResult`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AddSoundsResult {
    Saved {
        container_uuid: String,
        /// The sounds that were added, whose original files could not be removed afterwards:
        /// the sounds play, and the originals are still where they were.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cleanup_failures: Vec<SourceCleanupFailure>,
    },
    MoveFailed,
    SaveFailed {
        container_uuid: String,
        error: String,
    },
}

/// An import that was saved, but whose original file was kept because it could not be removed
/// safely (`cleanupFailures`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceCleanupFailure {
    pub sound_uuid: String,
    pub source_path: String,
    pub destination_path: String,
    pub reason: String,
}

/// A soundboard as `get_soundboard` returns it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundboardView {
    pub soundboard: SoundboardData,
    pub is_alone: bool,
}

/// Names only, of a playable and of everything nested in it (`INameNode`): what lets the
/// window search inside groups that were never loaded for display.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NameNode {
    pub uuid: String,
    pub name: String,
    pub is_group: bool,
    pub children: Vec<NameNode>,
}

impl NameNode {
    fn of(playable: &PlayableNode) -> Self {
        Self {
            uuid: playable.uuid().to_owned(),
            name: playable.base().name.clone(),
            is_group: playable.is_group(),
            children: match playable {
                PlayableNode::Group(group) => group.children.iter().map(Self::of).collect(),
                PlayableNode::Sound(_) => Vec::new(),
            },
        }
    }
}

/// Whether a path is a soundboard package (`.mspkg`): a soundboard of its own, never a sound.
pub(crate) fn is_package(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(PACKAGE_EXTENSION))
}

/// The uuid of the container at the place: of the soundboard, or of the group.
pub(crate) fn container_uuid(soundboards: &[SoundboardData], place: &Place) -> Option<String> {
    if place.path.is_empty() {
        soundboards
            .get(place.board)
            .map(|board| board.base.uuid.clone())
    } else {
        tree::node(soundboards, place).map(|node| node.uuid().to_owned())
    }
}

/// The order the system puts names in.
fn by_name(a: &PlayableNode, b: &PlayableNode) -> std::cmp::Ordering {
    name_is_before(&a.base().name, &b.base().name)
}

/// A new sound (`Sound.getNewSoundsFromPaths`): a fresh uuid, the name of its file, full
/// volume and no hotkey.
pub(crate) fn sound_from_path(path: &str) -> SoundData {
    SoundData {
        base: BaseData::new(paths::name_from_path(path)),
        path: PathBuf::from(path),
    }
}

/// What an import brought, once its files are where they play from: the packages unpacked into
/// soundboards of their own, the sounds whose files were moved or taken as they are, and what
/// could not be done, one line per file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Imported {
    pub(crate) unpacked: Vec<SoundboardData>,
    pub(crate) sounds: Vec<SoundData>,
    pub(crate) reports: Vec<String>,
    /// The originals of the moved files: they go once the library that holds them is saved.
    pub(crate) pending_deletes: Vec<importer::PendingSourceDelete>,
}

/// The file work of an import: the packages are unpacked and the sounds are moved into
/// `location`. Heavy work, made to run off the thread of the core. What could not be done
/// does not cancel the rest.
pub(crate) fn import_files(playables: Vec<SoundData>, location: &Path, r#move: bool) -> Imported {
    let (packages, sounds) = Core::split_playables(playables);

    let mut unpacked = Vec::new();
    let mut reports = Vec::new();
    for entry in packages {
        match std::fs::File::open(&entry.path)
            .map_err(CoreError::from)
            .and_then(|file| package::import_package(file, location))
        {
            Ok(board) => unpacked.push(board),
            Err(error) => reports.push(format!("{}: {error}", entry.base.name)),
        }
    }
    // The originals of moved files stay until the import is saved: a source is never deleted
    // for a library change that does not make it to the disk.
    let imported = importer::stage_sounds(sounds, location, r#move);
    reports.extend(imported.reports());

    Imported {
        unpacked,
        sounds: imported.imported,
        reports,
        pending_deletes: imported.pending_deletes,
    }
}

impl Core {
    fn place_of(&self, uuid: &str, what: &str) -> Result<Place, CoreError> {
        tree::find(&self.soundboards, uuid)
            .ok_or_else(|| CoreError::NotFound(format!("{what} {uuid}")))
    }

    fn soundboard_index(&self, uuid: &str) -> Result<usize, CoreError> {
        self.soundboards
            .iter()
            .position(|board| board.base.uuid == uuid)
            .ok_or_else(|| CoreError::NotFound(format!("Soundboard {uuid}")))
    }

    /// Reports the progress of a container when it is a group (`captureProgress`). Only a group
    /// has progress of its own: a soundboard is left out, as the fork left it.
    fn capture_progress_of(&self, place: &Place) {
        if place.path.is_empty() {
            return;
        }
        let Some(uuid) = container_uuid(&self.soundboards, place) else {
            return;
        };
        if let Some(view) = self.engine.progress_view(&uuid) {
            self.emit(AppEvent::GroupProgressChanged(view));
        }
    }

    fn announce_soundboard(&self, index: usize, is_current: bool) {
        if let Some(soundboard) = self.board_data(index) {
            self.emit(AppEvent::SoundboardAdded(SoundboardAddedArgs {
                soundboard,
                index: Some(index),
                is_current,
            }));
        }
    }

    /// The playable with the uuid, as the window shows it; `None` when there is none.
    pub fn get_playable(&self, uuid: &str) -> Option<PlayableView> {
        let place = tree::find(&self.soundboards, uuid)?;
        let playable = tree::node(&self.soundboards, &place)?;
        Some(PlayableView {
            data: self.with_progress(playable),
            is_playing: self.is_playing(playable),
            is_in_linked_soundboard: self.soundboards[place.board].linked_folder.is_some(),
        })
    }

    /// The items of the container with the uuid; nothing when there is no such container.
    pub fn get_container_items(&self, uuid: &str) -> Vec<PlayableView> {
        tree::container(&self.soundboards, uuid)
            .map(|place| self.items_of(&place))
            .unwrap_or_default()
    }

    /// The names inside the container with the uuid, as a tree.
    pub fn get_container_names(&self, uuid: &str) -> Vec<NameNode> {
        tree::container(&self.soundboards, uuid)
            .and_then(|place| tree::children(&place, &self.soundboards))
            .map(|children| children.iter().map(NameNode::of).collect())
            .unwrap_or_default()
    }

    /// The soundboard the playable is in, however deep, or the soundboard of that uuid.
    pub fn get_playable_root(&self, uuid: &str) -> Option<SoundboardData> {
        let index = tree::board_of(&self.soundboards, uuid).or_else(|| {
            self.soundboards
                .iter()
                .position(|board| board.base.uuid == uuid)
        })?;
        self.board_data(index)
    }
    /// What the files of an import become: the packages, which are soundboards of their own,
    /// and the sounds. Synthetic entries without a path are left out: they must not break the
    /// valid part of an import.
    fn split_playables(playables: Vec<SoundData>) -> (Vec<SoundData>, Vec<SoundData>) {
        playables
            .into_iter()
            .filter(|sound| !sound.path.as_os_str().is_empty())
            .partition(|sound| is_package(&sound.path))
    }

    /// Validate new sound shortcuts before staging files and again on commit, since
    /// another command may have claimed one during the import.
    pub(crate) fn check_sound_keys(&self, sounds: &[SoundData]) -> Result<(), CommandError> {
        let settings = self.settings();
        let mut batch = std::collections::BTreeMap::new();
        for sound in sounds.iter().filter(|sound| !sound.base.keys.is_empty()) {
            let keys = &sound.base.keys;
            hotkey_conflicts::validate_new_hotkey(keys)?;
            let claim = HotkeyClaim::Playable(sound.base.uuid.clone());
            if let Some(owner) =
                hotkey_conflicts::find_conflict(&settings, &self.soundboards, &claim, keys)
            {
                return Err(hotkey_conflicts::conflict_error(keys, &owner));
            }
            if let Some(previous) = batch.insert(ms_input::chord(keys), &sound.base.name) {
                return Err(CommandError::new(
                    crate::ipc::error_code::HOTKEY_CONFLICT,
                    previous.clone(),
                    false,
                ));
            }
        }
        Ok(())
    }

    /// Looks an import up before any file is touched: a destination given by uuid must exist
    /// before any file is moved. An import without one gets a soundboard of its own, but only
    /// once something was imported: a failed import must not leave an empty soundboard behind.
    /// Returns where the files of the sounds go.
    pub(crate) fn prepare_add_sounds(
        &self,
        destination_id: Option<&str>,
    ) -> Result<PathBuf, CommandError> {
        if self.backup_blocked {
            return Err(CommandError::library_save_failed(
                "profile saving is disabled because the pre-migration backup failed",
            ));
        }
        if let Some(id) = destination_id {
            tree::container(&self.soundboards, id)
                .ok_or_else(|| CommandError::not_found(format!("Destination container {id}")))?;
        }
        Ok(self.storage.sounds_location(&self.settings()))
    }

    /// `addSounds` in one step, for a caller that is already the core: the same three steps as
    /// the command, run one after the other. The command itself does not come through here
    /// (it keeps the file work off the core thread); the tests do.
    #[cfg(test)]
    pub fn add_sounds(
        &mut self,
        playables: Vec<SoundData>,
        destination_id: Option<String>,
        r#move: bool,
        start_index: Option<usize>,
    ) -> Result<AddSoundsResult, CommandError> {
        let location = self.prepare_add_sounds(destination_id.as_deref())?;
        let imported = import_files(playables, &location, r#move);
        self.commit_add_sounds(imported, destination_id, start_index)
    }

    /// Puts what an import brought into the library, once its files are where they play from:
    /// the unpacked soundboards, then the sounds at the destination. The destination is looked
    /// up again: the import ran off the core thread, and it may be gone by now. A destination
    /// that is gone by then does not lose what was moved for it: the sounds get a soundboard
    /// of their own, as an import without a destination does.
    ///
    /// The library is drawn up on a copy first, as every edit is: an import that would bring a
    /// duplicate UUID into the library is refused before anything changed, anything was told,
    /// or any source file went. What was added stands in memory, and the originals of the moved
    /// files go once it is on disk; when it is not, they wait for the save that succeeds.
    pub(crate) fn commit_add_sounds(
        &mut self,
        imported: Imported,
        destination_id: Option<String>,
        start_index: Option<usize>,
    ) -> Result<AddSoundsResult, CommandError> {
        let Imported {
            unpacked,
            sounds,
            reports,
            pending_deletes,
        } = imported;
        if !reports.is_empty() {
            self.emit(AppEvent::SoundsAddFailed(reports.clone()));
        }

        if sounds.is_empty() && unpacked.is_empty() {
            // Nothing could be imported: the caller learns why, and nothing else has changed.
            return Ok(if reports.is_empty() {
                AddSoundsResult::Saved {
                    container_uuid: destination_id.unwrap_or_default(),
                    cleanup_failures: Vec::new(),
                }
            } else {
                AddSoundsResult::MoveFailed
            });
        }

        self.check_sound_keys(&sounds)?;
        let mut draft = self.soundboards.clone();
        let first_unpacked = draft.len();
        draft.extend(unpacked);
        let mut new_boards: Vec<usize> = (first_unpacked..draft.len()).collect();

        if sounds.is_empty() {
            // Only packages came of it: each is a soundboard of its own, none more is made,
            // and the last one is what the window is told of.
            self.verify_draft(&draft)?;
            self.soundboards = draft;
            for index in &new_boards {
                self.announce_soundboard(*index, false);
            }
            new_boards.clear();
            let container_uuid = self.soundboards[self.soundboards.len() - 1]
                .base
                .uuid
                .clone();
            self.library_changed();
            return self.saved_or_not(container_uuid, pending_deletes);
        }

        // A soundboard that receives sounds without a destination is announced before what it
        // holds.
        let target = match destination_id
            .as_deref()
            .and_then(|id| tree::container(&draft, id))
        {
            Some(place) => place,
            None => {
                if let Some(id) = &destination_id {
                    // The files were moved for a container that is gone in the meantime: they
                    // are saved all the same rather than left on disk for no one.
                    log::warn!(
                        "The destination container {id} is gone; its sounds go to a new soundboard"
                    );
                }
                draft.push(new_soundboard(QUICK_SOUNDBOARD_NAME));
                new_boards.push(draft.len() - 1);
                Place::soundboard(draft.len() - 1)
            }
        };
        let added_to = container_uuid(&draft, &target).expect("the destination was found above");

        // What the window is told once the change is the core's: each sound where it went.
        let mut added = Vec::new();
        let mut index = start_index.unwrap_or(usize::MAX);
        let mut assigned = Vec::new();
        for sound in sounds {
            if !sound.base.keys.is_empty() {
                assigned.push(sound.base.keys.clone());
            }
            let position = tree::insert(
                &mut draft,
                &target,
                index,
                PlayableNode::Sound(sound.clone()),
            )
            .ok_or_else(|| CommandError::not_found("Destination container"))?;
            added.push(PlayablesAddedArgs {
                playables: vec![PlayableAddedArgs {
                    playable: PlayableNode::Sound(sound),
                    is_playing: false,
                }],
                parent_uuid: added_to.clone(),
                index: None,
                initial_expanded: None,
            });
            index = position.saturating_add(1);
        }

        // An edit never brings a duplicate UUID into a library that has none: the import is
        // refused before anything changed and before any source file goes.
        self.verify_draft(&draft)?;
        if !assigned.is_empty() {
            let unavailable = self.control.update(&self.settings(), &draft);
            if let Some(keys) = assigned
                .iter()
                .find(|keys| hotkey_conflicts::is_unavailable(&unavailable, keys))
            {
                self.refresh_registrations();
                return Err(hotkey_conflicts::unavailable_error(keys));
            }
        }
        self.soundboards = draft;
        for index in &new_boards {
            self.announce_soundboard(*index, false);
        }
        for args in added {
            self.emit(AppEvent::PlayablesAdded(args));
        }

        self.library_changed();
        self.capture_progress_of(&target);
        self.saved_or_not(added_to, pending_deletes)
    }

    /// Whether the soundboards an edit drew up may replace the core's: a library without
    /// duplicate UUIDs must stay without them.
    fn verify_draft(&self, draft: &[SoundboardData]) -> Result<(), CommandError> {
        if tree::verify_unique_uuids(&self.soundboards).is_ok() {
            tree::verify_unique_uuids(draft)
                .map_err(|error| CommandError::unknown(error.to_string()))?;
        }
        Ok(())
    }

    /// The result of an import that changed the library: what was added stands in memory, and
    /// the window is told when it is not on disk. The originals of the moved files go once the
    /// library is saved; until then they are kept, for the save that succeeds.
    fn saved_or_not(
        &mut self,
        container_uuid: String,
        pending_deletes: Vec<importer::PendingSourceDelete>,
    ) -> Result<AddSoundsResult, CommandError> {
        Ok(match self.save_library() {
            Ok(()) => {
                #[cfg(test)]
                if let Some(hook) = &self.after_library_saved {
                    hook();
                }
                let cleanup_failures = self.delete_sources(&pending_deletes);
                AddSoundsResult::Saved {
                    container_uuid,
                    cleanup_failures,
                }
            }
            Err(error) => {
                self.pending_source_deletes.extend(pending_deletes);
                AddSoundsResult::SaveFailed {
                    container_uuid,
                    error: error.to_string(),
                }
            }
        })
    }

    /// Whether the library, as it was just saved, still holds the import's file: the sound is
    /// there, and it points at the file the import put there. An import whose sound was removed
    /// or pointed elsewhere before its save got through has nothing in the library, so its
    /// original is not the library's to remove.
    fn import_is_in_library(&self, entry: &importer::PendingSourceDelete) -> bool {
        let Some(place) = tree::find(&self.soundboards, &entry.sound_uuid) else {
            return false;
        };
        match tree::node(&self.soundboards, &place) {
            Some(PlayableNode::Sound(sound)) => {
                ms_library::paths::path_key(&sound.path)
                    == ms_library::paths::path_key(&entry.destination)
            }
            _ => false,
        }
    }

    /// Removes the originals of the files of imports that are saved, each only for an import
    /// the library still holds. The import is done as far as the library goes: an original that
    /// cannot go now, or that must stay, is reported and left.
    pub(crate) fn delete_sources(
        &self,
        pending_deletes: &[importer::PendingSourceDelete],
    ) -> Vec<SourceCleanupFailure> {
        let mut failures = Vec::new();
        for entry in pending_deletes {
            if !self.import_is_in_library(entry) {
                log::warn!(
                    "The original \"{}\" was kept: the library no longer holds its import",
                    entry.source.display()
                );
                continue;
            }
            if let Err(error) = importer::finalize_source_delete(entry) {
                log::warn!(
                    "The original of \"{}\" was kept: {error}",
                    entry.destination.display()
                );
                failures.push(SourceCleanupFailure {
                    sound_uuid: entry.sound_uuid.clone(),
                    source_path: entry.source.to_string_lossy().into_owned(),
                    destination_path: entry.destination.to_string_lossy().into_owned(),
                    reason: error.to_string(),
                });
            }
        }
        failures
    }

    pub fn save_soundboards(&mut self) -> Result<(), CommandError> {
        self.save_library()
            .map_err(CommandError::library_save_failed)?;
        let pending = std::mem::take(&mut self.pending_source_deletes);
        let failures = self.delete_sources(&pending);
        if !failures.is_empty() {
            // What the window shows for an import whose files did not move all the way.
            let reports = failures
                .iter()
                .map(|failure| {
                    let name = paths::file_name(&failure.source_path);
                    format!("{name}: {}", failure.reason)
                })
                .collect();
            self.emit(AppEvent::SoundsAddFailed(reports));
        }
        Ok(())
    }

    /// Test changed bindings on the registration thread before publishing or writing the
    /// draft. Restore the entire previous view on either registration or storage failure.
    fn commit_binding<T>(
        &mut self,
        keys: &[u32],
        previous: &[u32],
        claim: HotkeyClaim,
        change: impl FnOnce(&mut Vec<SoundboardData>) -> Result<T, CoreError>,
    ) -> Result<T, CommandError> {
        if keys.is_empty() || keys == previous {
            return self.commit_library_mutation(change).map_err(edit_failed);
        }
        let settings = self.settings();
        hotkey_conflicts::validate_new_hotkey(keys)?;
        if let Some(owner) =
            hotkey_conflicts::find_conflict(&settings, &self.soundboards, &claim, keys)
        {
            return Err(hotkey_conflicts::conflict_error(keys, &owner));
        }
        let mut draft = self.soundboards.clone();
        let value = change(&mut draft).map_err(edit_failed)?;
        self.verify_draft(&draft)?;
        let unavailable = self.control.update(&settings, &draft);
        if hotkey_conflicts::is_unavailable(&unavailable, keys) {
            self.refresh_registrations();
            return Err(hotkey_conflicts::unavailable_error(keys));
        }
        let result = self.commit_library_mutation(|boards| {
            *boards = draft;
            Ok(value)
        });
        if result.is_err() {
            self.refresh_registrations();
        }
        result.map_err(edit_failed)
    }

    pub fn edit_playable(&mut self, data: &PlayableNode) -> Result<(), CommandError> {
        let place = self
            .place_of(data.uuid(), "playable")
            .map_err(edit_failed)?;
        let not_found = || CommandError::not_found(format!("playable {}", data.uuid()));
        let previous = tree::node(&self.soundboards, &place)
            .ok_or_else(not_found)?
            .base()
            .keys
            .clone();
        let uuid = data.uuid().to_owned();
        self.commit_binding(
            data.keys(),
            &previous,
            HotkeyClaim::Playable(uuid.clone()),
            |draft| {
                let Some(current) = tree::node_mut(draft, &place) else {
                    return Err(CoreError::NotFound(format!("playable {uuid}")));
                };
                match (&mut *current, data) {
                    (PlayableNode::Sound(sound), PlayableNode::Sound(new)) => {
                        sound.base.name = new.base.name.clone();
                        sound.base.volume = new.base.volume;
                        sound.base.keys.clone_from(&new.base.keys);
                        sound.path = new.path.clone();
                    }
                    (PlayableNode::Group(group), PlayableNode::Group(new)) => {
                        group.base.name = new.base.name.clone();
                        group.base.volume = new.base.volume;
                        group.base.keys.clone_from(&new.base.keys);
                        group.busy_policy = new.busy_policy;
                        // Only a mode change clears the progress; a rename or a volume change
                        // keeps it. The engine's is the progress: it is brought in line right after.
                        group.mode = new.mode;
                    }
                    _ => return Err(CoreError::NotFound(format!("playable {uuid}"))),
                }
                Ok(())
            },
        )?;
        let playable = tree::node(&self.soundboards, &place).ok_or_else(not_found)?;
        // The edited model state is authoritative: the form can carry a progress snapshot from
        // when the editor was opened.
        self.emit(AppEvent::PlayableChanged(self.with_progress(playable)));
        Ok(())
    }

    /// `copyOrMove`: a move keeps the uuid of the playable and a copy has uuids of its own,
    /// so a copy is never flagged as playing with the original's status.
    pub fn copy_or_move_playable(
        &mut self,
        uuid: &str,
        destination_id: Option<String>,
        r#move: bool,
        destination_index: usize,
    ) -> Result<(), CoreError> {
        let source = self.place_of(uuid, "playable")?;
        let Some(destination_id) = destination_id else {
            // Dropped on the list of the soundboards: it becomes a soundboard of its own.
            return self.move_into_own_soundboard(source, r#move);
        };
        let destination = tree::container(&self.soundboards, &destination_id).ok_or_else(|| {
            CoreError::NotFound(format!("Destination container {destination_id}"))
        })?;
        let source_parent = source
            .parent()
            .ok_or_else(|| CoreError::NotFound(uuid.to_owned()))?;

        // A linked soundboard follows its folder: nothing is added to it by hand.
        if source_parent != destination
            && destination.path.is_empty()
            && self.soundboards[destination.board].linked_folder.is_some()
        {
            return Err(CoreError::from(format!(
                "Cannot {} a sound to a linked Soundboard.",
                if r#move { "move" } else { "copy" }
            )));
        }

        self.commit_library_mutation_then(
            |draft| {
                // A playable cannot come to lie inside itself.
                if r#move && tree::is_same_or_descendant(&source, &destination) {
                    return Err(CoreError::Other(
                        "Cannot move a playable into itself or its descendant.".into(),
                    ));
                }
                // A move takes the playable out, a copy leaves it: what the window sees go.
                let (playable, removed) = if r#move {
                    let taken = tree::take(draft, &source)
                        .ok_or_else(|| CoreError::NotFound(format!("playable {uuid}")))?;
                    let removed = taken.clone();
                    (taken, Some(removed))
                } else {
                    (
                        tree::fresh_copy(
                            tree::node(draft, &source)
                                .ok_or_else(|| CoreError::NotFound(format!("playable {uuid}")))?,
                        ),
                        None,
                    )
                };

                // The destination is looked up again: taking the playable out may have shifted it.
                let destination = tree::container(draft, &destination_id).ok_or_else(|| {
                    CoreError::NotFound(format!("Destination container {destination_id}"))
                })?;
                let position = tree::insert(draft, &destination, destination_index, playable)
                    .ok_or_else(|| {
                        CoreError::NotFound(format!("Destination container {destination_id}"))
                    })?;
                Ok((position, removed))
            },
            // The window hears of it before the engines do, as the fork's announce did.
            |core, (position, removed): &(usize, Option<PlayableNode>)| {
                let (position, removed) = (*position, removed.clone());
                let Some(inserted) = tree::node(&core.soundboards, &destination.child(position))
                else {
                    return;
                };
                let added = PlayableAddedArgs {
                    playable: core.with_progress(inserted),
                    is_playing: core.is_playing(inserted),
                };
                if let Some(removed) = removed {
                    core.emit(AppEvent::PlayableRemoved(removed));
                }
                core.emit(AppEvent::PlayablesAdded(PlayablesAddedArgs {
                    playables: vec![added],
                    parent_uuid: destination_id.clone(),
                    index: Some(position),
                    initial_expanded: None,
                }));
            },
        )?;

        // Both affected groups keep an up-to-date progress snapshot, even before the next launch.
        self.capture_progress_of(&source_parent);
        self.capture_progress_of(&destination);
        Ok(())
    }

    fn move_into_own_soundboard(&mut self, source: Place, r#move: bool) -> Result<(), CoreError> {
        let (index, removed) = self.commit_library_mutation(|draft| {
            let destination = Place::soundboard(draft.len());
            if r#move && tree::is_same_or_descendant(&source, &destination) {
                return Err(CoreError::Other(
                    "Cannot move a playable into itself or its descendant.".into(),
                ));
            }
            let (playable, removed) = if r#move {
                let taken = tree::take(draft, &source)
                    .ok_or_else(|| CoreError::NotFound("playable".to_owned()))?;
                let removed = taken.clone();
                (taken, Some(removed))
            } else {
                (
                    tree::fresh_copy(
                        tree::node(draft, &source)
                            .ok_or_else(|| CoreError::NotFound("playable".to_owned()))?,
                    ),
                    None,
                )
            };
            let mut board = new_soundboard(&playable.base().name);
            board.children.push(playable);
            draft.push(board);
            Ok((draft.len() - 1, removed))
        })?;

        if let Some(removed) = removed {
            self.emit(AppEvent::PlayableRemoved(removed));
        }
        self.announce_soundboard(index, false);
        Ok(())
    }

    /// `deletePlayable`: what plays inside it is stopped once the deletion is on disk.
    pub fn delete_playable(&mut self, uuid: &str) -> Result<(), CoreError> {
        let not_found = || CoreError::NotFound(format!("playable {uuid}"));
        let (removed, parent_uuid) = self.commit_library_mutation(|draft| {
            let place = tree::find(draft, uuid).ok_or_else(not_found)?;
            let parent_uuid = place
                .parent()
                .and_then(|parent| container_uuid(draft, &parent));
            let removed = tree::take(draft, &place).ok_or_else(not_found)?;
            Ok((removed, parent_uuid))
        })?;

        // The tree the playable was in is gone: a soundboard of its own is made for the engine
        // to find what played inside it.
        let mut dummy = new_soundboard("");
        dummy.children.push(removed.clone());
        let _ = self.engine.stop(&[dummy], uuid);
        // A group that is gone takes its progress with it, the persisted one included: the
        // engine does that as it sees the new trees.
        if let Some(parent) = parent_uuid
            .as_deref()
            .and_then(|uuid| tree::container(&self.soundboards, uuid))
        {
            self.capture_progress_of(&parent);
        }
        self.emit(AppEvent::PlayableRemoved(removed));
        Ok(())
    }

    /// `createGroup`: the group takes the name and the place of the main playable. The second
    /// one moves into it, or a copy of it does when `copy` is set.
    pub fn create_group(
        &mut self,
        main_uuid: &str,
        second_uuid: &str,
        copy: bool,
    ) -> Result<(), CoreError> {
        let main = self.place_of(main_uuid, "Main playable")?;
        let second = self.place_of(second_uuid, "Second playable")?;
        if main == second {
            return Err(CoreError::from("The two playables are the same one."));
        }
        let (parent, index, parent_uuid, second_removed, main_removed) = self
            .commit_library_mutation(|draft| {
                let main = tree::find(draft, main_uuid)
                    .ok_or_else(|| CoreError::NotFound(format!("Main playable {main_uuid}")))?;
                let second = tree::find(draft, second_uuid)
                    .ok_or_else(|| CoreError::NotFound(format!("Second playable {second_uuid}")))?;
                if main == second {
                    return Err(CoreError::from("The two playables are the same one."));
                }
                // A group cannot hold itself.
                if !copy
                    && (tree::is_same_or_descendant(&second, &main)
                        || tree::is_same_or_descendant(&main, &second))
                {
                    return Err(CoreError::Other(
                        "Cannot group a playable with its ancestor or descendant.".into(),
                    ));
                }
                let parent = main
                    .parent()
                    .ok_or_else(|| CoreError::NotFound(main_uuid.to_owned()))?;
                let parent_uuid = container_uuid(draft, &parent);

                // The second playable leaves its place unless it is copied.
                let (partner, second_removed) = if copy {
                    (
                        tree::fresh_copy(
                            tree::node(draft, &second)
                                .ok_or_else(|| CoreError::NotFound(second_uuid.to_owned()))?,
                        ),
                        None,
                    )
                } else {
                    let moved = tree::take(draft, &second)
                        .ok_or_else(|| CoreError::NotFound(second_uuid.to_owned()))?;
                    let removed = moved.clone();
                    (moved, Some(removed))
                };

                // Found again: the second one may have been in front of it.
                let main = tree::find(draft, main_uuid)
                    .ok_or_else(|| CoreError::NotFound(format!("Main playable {main_uuid}")))?;
                let index = *main
                    .path
                    .last()
                    .ok_or_else(|| CoreError::NotFound(main_uuid.to_owned()))?;
                let main = tree::take(draft, &main)
                    .ok_or_else(|| CoreError::NotFound(main_uuid.to_owned()))?;
                let main_removed = main.clone();

                // `Group.getWithName`: a group of two starts out random.
                let group = PlayableNode::Group(GroupData {
                    base: BaseData::new(&main.base().name),
                    children: vec![main, partner],
                    mode: GroupMode::Random,
                    busy_policy: GroupBusyPolicy::App,
                    progress: None,
                });
                // Found again by its uuid: taking the two out may have shifted the parent.
                let parent = tree::container(
                    draft,
                    parent_uuid
                        .as_deref()
                        .ok_or_else(|| CoreError::NotFound("parent container".to_owned()))?,
                )
                .ok_or_else(|| CoreError::NotFound("parent container".to_owned()))?;
                tree::insert(draft, &parent, index, group)
                    .ok_or_else(|| CoreError::NotFound("parent container".to_owned()))?;
                Ok((parent, index, parent_uuid, second_removed, main_removed))
            })?;

        let inserted = tree::node(&self.soundboards, &parent.child(index))
            .ok_or_else(|| CoreError::NotFound("the new group".to_owned()))?;
        let added = PlayableAddedArgs {
            playable: self.with_progress(inserted),
            is_playing: false,
        };
        // The window sees the two leave before it sees the group that holds them.
        if let Some(removed) = second_removed {
            self.emit(AppEvent::PlayableRemoved(removed));
        }
        self.emit(AppEvent::PlayableRemoved(main_removed));
        if let Some(parent_uuid) = parent_uuid {
            self.emit(AppEvent::PlayablesAdded(PlayablesAddedArgs {
                playables: vec![added],
                parent_uuid,
                index: Some(index),
                initial_expanded: None,
            }));
        }
        Ok(())
    }

    /// `unGroupGroup`: the children keep their order and take the place of the group.
    pub fn ungroup_group(&mut self, group_uuid: &str) -> Result<(), CoreError> {
        let not_found = || CoreError::NotFound(format!("group {group_uuid}"));
        let (_, _, parent, _, _) = self.commit_library_mutation_then(
            |draft| {
                let place = tree::find(draft, group_uuid).ok_or_else(not_found)?;
                let parent = place.parent().ok_or_else(not_found)?;
                let start = *place.path.last().ok_or_else(not_found)?;
                let parent_uuid = container_uuid(draft, &parent);
                let PlayableNode::Group(group) = tree::take(draft, &place).ok_or_else(not_found)?
                else {
                    return Err(not_found());
                };
                let removed = PlayableNode::Group(group.clone());
                let count = group.children.len();

                for (offset, child) in group.children.into_iter().enumerate() {
                    tree::insert(draft, &parent, start + offset, child).ok_or_else(not_found)?;
                }
                Ok((removed, start, parent, parent_uuid, count))
            },
            // The window hears of it before the engines do, as the fork's announce did.
            |core, value| {
                let (removed, start, parent, parent_uuid, count) = value;
                let (start, count) = (*start, *count);
                let mut playables = Vec::new();
                for offset in 0..count {
                    let Some(inserted) =
                        tree::node(&core.soundboards, &parent.child(start + offset))
                    else {
                        break;
                    };
                    playables.push(PlayableAddedArgs {
                        playable: core.with_progress(inserted),
                        is_playing: core.is_playing(inserted),
                    });
                }
                core.emit(AppEvent::PlayableRemoved(removed.clone()));

                if let Some(parent_uuid) = parent_uuid {
                    core.emit(AppEvent::PlayablesAdded(PlayablesAddedArgs {
                        playables,
                        parent_uuid: parent_uuid.clone(),
                        index: Some(start),
                        initial_expanded: None,
                    }));
                }
            },
        )?;

        self.capture_progress_of(&parent);
        Ok(())
    }

    /// `createEmptyGroup`: a group of no children, appended to the soundboard, shown expanded.
    pub fn create_empty_group(
        &mut self,
        soundboard_uuid: &str,
        name: &str,
        mode: Option<GroupMode>,
    ) -> Result<PlayableNode, CommandError> {
        let not_found = || CoreError::NotFound(format!("Soundboard {soundboard_uuid}"));
        let position = self
            .commit_library_mutation(|draft| {
                let place = tree::container(draft, soundboard_uuid).ok_or_else(not_found)?;
                let index = tree::children(&place, draft).map_or(0, <[PlayableNode]>::len);
                let group = PlayableNode::Group(GroupData {
                    base: BaseData::new(name),
                    children: Vec::new(),
                    mode: mode.unwrap_or(GroupMode::Shuffle),
                    busy_policy: GroupBusyPolicy::App,
                    progress: None,
                });
                tree::insert(draft, &place, index, group).ok_or_else(not_found)
            })
            .map_err(edit_failed)?;

        let place = tree::container(&self.soundboards, soundboard_uuid)
            .ok_or_else(|| CommandError::not_found("the new group"))?;
        let inserted = tree::node(&self.soundboards, &place.child(position))
            .ok_or_else(|| CommandError::not_found("the new group"))?;
        let group = self.with_progress(inserted);
        self.emit(AppEvent::PlayablesAdded(PlayablesAddedArgs {
            playables: vec![PlayableAddedArgs {
                playable: group.clone(),
                is_playing: false,
            }],
            parent_uuid: soundboard_uuid.to_owned(),
            index: Some(position),
            initial_expanded: Some(true),
        }));
        Ok(group)
    }

    /// `resetGroupProgress`: back to the state before its first launch, from the next launch
    /// on. What plays is not stopped.
    pub fn reset_group_progress(&mut self, group_uuid: &str) -> Result<(), CoreError> {
        self.engine.reset_progress(&self.soundboards, group_uuid)?;
        if let Some(view) = self.engine.progress_view(group_uuid) {
            self.emit(AppEvent::GroupProgressChanged(view));
        }
        Ok(())
    }

    /// `sortContainer`: only the single sounds of a soundboard are sorted, so the manual order
    /// of its groups survives; in a group every child is.
    pub fn sort_soundboard(&mut self, uuid: &str) -> Result<(), CoreError> {
        let not_found = || CoreError::NotFound(format!("Destination container {uuid}"));
        let items_uuids = self.commit_library_mutation(|draft| {
            let place = tree::container(draft, uuid).ok_or_else(not_found)?;
            let Some(children) = tree::children_mut(draft, &place) else {
                return Err(not_found());
            };
            if place.path.is_empty() {
                let slots: Vec<usize> = children
                    .iter()
                    .enumerate()
                    .filter(|(_, child)| !child.is_group())
                    .map(|(index, _)| index)
                    .collect();
                if slots.len() >= 2 {
                    // The sounds come out of their places, are put in order, and go back into the
                    // same places, now in that order.
                    let spare = || {
                        PlayableNode::Sound(SoundData {
                            base: BaseData::new(""),
                            path: PathBuf::new(),
                        })
                    };
                    let mut sounds: Vec<PlayableNode> = slots
                        .iter()
                        .map(|&index| std::mem::replace(&mut children[index], spare()))
                        .collect();
                    sounds.sort_by(by_name);
                    for (index, sound) in slots.into_iter().zip(sounds) {
                        children[index] = sound;
                    }
                }
            } else {
                children.sort_by(by_name);
            }
            Ok(children
                .iter()
                .map(|child| child.uuid().to_owned())
                .collect::<Vec<String>>())
        })?;

        let place = tree::container(&self.soundboards, uuid).ok_or_else(not_found)?;
        self.emit(AppEvent::ContainerSorted(ContainerSortedArgs {
            container_uuid: uuid.to_owned(),
            items_uuids,
        }));
        self.capture_progress_of(&place);
        Ok(())
    }

    pub fn get_soundboard(&self, uuid: &str) -> Result<SoundboardView, CommandError> {
        let index = self.soundboard_index(uuid)?;
        Ok(SoundboardView {
            soundboard: self
                .board_data(index)
                .ok_or_else(|| CommandError::not_found(format!("Soundboard {uuid}")))?,
            is_alone: self.soundboards.len() == 1,
        })
    }

    pub fn get_current_soundboard(&self) -> Option<SoundboardData> {
        self.board_data(self.current_index())
    }

    pub fn get_soundboards(&self) -> Vec<SoundboardData> {
        (0..self.soundboards.len())
            .filter_map(|index| self.board_data(index))
            .collect()
    }

    /// A soundboard received from the window holds no playables: it starts empty, and its
    /// linked folder fills it. One whose uuid is in the library already is refused: a command
    /// that arrives twice must not put it there twice.
    pub fn add_soundboard(&mut self, data: SoundboardData) -> Result<(), CommandError> {
        let uuid = &data.base.uuid;
        if self
            .soundboards
            .iter()
            .any(|board| board.base.uuid == *uuid)
        {
            return Err(CommandError::unknown(format!(
                "A soundboard with the uuid {uuid} is in the library already"
            )));
        }
        let mut board = SoundboardData {
            base: data.base,
            linked_folder: data.linked_folder,
            children: Vec::new(),
        };
        sync_linked_folder(&mut board);
        let index = self.commit_binding(
            &board.base.keys.clone(),
            &[],
            HotkeyClaim::Soundboard(board.base.uuid.clone()),
            |draft| {
                draft.push(board);
                Ok(draft.len() - 1)
            },
        )?;

        self.announce_soundboard(index, false);
        Ok(())
    }

    /// Sync the linked folder before announcing the saved board.
    pub fn edit_soundboard(&mut self, data: SoundboardData) -> Result<(), CommandError> {
        let index = self
            .soundboard_index(&data.base.uuid)
            .map_err(edit_failed)?;
        let is_current = index == self.current_index();
        let previous = self.soundboards[index].base.keys.clone();
        self.commit_binding(
            &data.base.keys,
            &previous,
            HotkeyClaim::Soundboard(data.base.uuid.clone()),
            |draft| {
                let board = &mut draft[index];
                board.base.name = data.base.name;
                board.base.volume = data.base.volume;
                board.base.keys.clone_from(&data.base.keys);
                board.linked_folder = data.linked_folder;
                sync_linked_folder(board);
                Ok(())
            },
        )?;
        let board = self
            .board_data(index)
            .ok_or_else(|| CoreError::NotFound("Soundboard".to_owned()))?;
        self.emit(AppEvent::SoundboardChanged(board.clone()));
        if is_current {
            self.emit(AppEvent::CurrentSoundboardChanged(board));
        }
        Ok(())
    }

    /// Saves the new selection after the soundboards it was drawn up for are on the disk.
    /// When the settings cannot be saved, `undo` puts the soundboards back as they were, and
    /// only what the change moved is put back in the settings, which are as they were. When
    /// that fails too, the error says so: the soundboards on the disk are the changed ones,
    /// and what the core holds is reloaded from there, so that the two are not apart.
    ///
    /// The change of the selection is made to the settings as they are at that moment, so that
    /// a quick action a hotkey toggled meanwhile is saved as it is.
    fn save_selection(
        &mut self,
        selected: usize,
        uuid: Option<&str>,
        undo: impl FnOnce(&mut Self) -> Result<(), CoreError>,
    ) -> Result<(), CoreError> {
        let before = self.settings();
        self.edit_settings(|settings| {
            settings.selected_soundboard = selected;
            settings.selected_soundboard_uuid = uuid.map(str::to_owned);
        });
        let after = self.settings();
        if after == before {
            return Ok(());
        }
        #[cfg(test)]
        if let Some(hook) = &self.before_settings_save {
            hook();
        }
        if let Err(error) = self.save_settings_file(&after) {
            self.edit_settings(|settings| undo_change(settings, &before, &after));
            if let Err(rollback) = undo(self) {
                let reloaded = match self.storage.load_soundboards_no_write() {
                    Ok(loaded) => {
                        self.soundboards = loaded.soundboards;
                        self.library_changed();
                        true
                    }
                    Err(load_error) => {
                        log::error!("Soundboards.json could not be read back: {load_error}");
                        false
                    }
                };
                return Err(CoreError::Other(format!(
                    "The settings could not be saved, and the soundboards could not be put back as they were. Settings: {error}. Soundboards: {rollback}.{}",
                    if reloaded { " The soundboards were reloaded from the disk." } else { "" }
                )));
            }
            return Err(error);
        }
        Ok(())
    }

    /// The place of the soundboard `uuid` in the draft, or the first one.
    fn index_in(draft: &[SoundboardData], uuid: Option<&str>) -> usize {
        uuid.and_then(|uuid| draft.iter().position(|board| board.base.uuid == uuid))
            .unwrap_or(0)
    }

    /// `moveSoundboard`: the selected soundboard is still the same one, at another index.
    pub fn move_soundboard(
        &mut self,
        uuid: &str,
        destination_index: usize,
    ) -> Result<(), CoreError> {
        if self.backup_blocked {
            return Err(backup_blocked_error());
        }
        let index = self.soundboard_index(uuid)?;
        let active_uuid = self
            .current_soundboard()
            .map(|board| board.base.uuid.clone());
        let mut draft = self.soundboards.clone();
        let board = draft.remove(index);
        let target = destination_index.min(draft.len());
        draft.insert(target, board.clone());
        let new_index = Self::index_in(&draft, active_uuid.as_deref());
        let new_uuid = draft.get(new_index).map(|board| board.base.uuid.clone());
        self.storage.save_soundboards(&draft)?;
        self.save_selection(new_index, new_uuid.as_deref(), |this| {
            this.storage.save_soundboards(&this.soundboards)
        })?;

        self.soundboards = draft;
        let added = self
            .board_data(target)
            .ok_or_else(|| CoreError::NotFound(uuid.to_owned()))?;
        self.emit(AppEvent::SoundboardRemoved(board));
        self.emit(AppEvent::SoundboardAdded(SoundboardAddedArgs {
            soundboard: added,
            index: Some(target),
            is_current: active_uuid.as_deref() == Some(uuid),
        }));

        self.library_changed();
        Ok(())
    }

    /// `deleteSoundboard`: what plays inside it is stopped, and the soundboard at the same
    /// place is the current one when it was.
    pub fn delete_soundboard(&mut self, uuid: &str) -> Result<(), CoreError> {
        if self.backup_blocked {
            return Err(backup_blocked_error());
        }
        let index = self.soundboard_index(uuid)?;
        let was_current = index == self.current_index();
        let active_uuid = self
            .current_soundboard()
            .map(|board| board.base.uuid.clone());
        let mut draft = self.soundboards.clone();
        let board = draft.remove(index);
        let new_index = if was_current {
            index.min(draft.len().saturating_sub(1))
        } else {
            Self::index_in(&draft, active_uuid.as_deref())
        };
        let new_uuid = draft.get(new_index).map(|board| board.base.uuid.clone());
        self.storage.save_soundboards(&draft)?;
        self.save_selection(new_index, new_uuid.as_deref(), |this| {
            this.storage.save_soundboards(&this.soundboards)
        })?;

        let _ = self.engine.stop(&self.soundboards, uuid);
        self.soundboards = draft;
        self.emit(AppEvent::SoundboardRemoved(board));
        if was_current {
            if let Some(next) = self.board_data(new_index) {
                self.emit(AppEvent::CurrentSoundboardChanged(next));
            }
        }

        self.library_changed();
        Ok(())
    }

    /// Makes the soundboard the current one. Nothing happens when it already is.
    pub fn set_current_soundboard(&mut self, uuid: &str) -> Result<(), CoreError> {
        let index = self.soundboard_index(uuid)?;
        if index == self.current_index()
            && self.settings().selected_soundboard_uuid.as_deref() == Some(uuid)
        {
            return Ok(());
        }
        // The settings are saved before anything is told: when they cannot be, the current
        // soundboard is as it was.
        let before = self.settings();
        self.edit_settings(|settings| {
            settings.selected_soundboard = index;
            settings.selected_soundboard_uuid = Some(uuid.to_owned());
        });
        let after = self.settings();
        if let Err(error) = self.save_settings_file(&after) {
            self.edit_settings(|settings| undo_change(settings, &before, &after));
            return Err(error);
        }
        let changed = self.select_soundboard(index);
        // The hotkeys play the sounds of the current soundboard.
        self.refresh_registrations();
        if changed {
            self.save_library()?;
        }
        Ok(())
    }
}

#[tauri::command]
pub async fn add_sounds(
    state: State<'_, AppState>,
    playables: Vec<SoundData>,
    destination_id: Option<String>,
    move_file: bool,
    start_index: Option<usize>,
    operation_id: Option<String>,
) -> Result<AddSoundsResult, CommandError> {
    add_sounds_on(
        &state.0,
        playables,
        destination_id,
        move_file,
        start_index,
        operation_id,
    )
    .await
}

/// `addSounds`: the import is reserved by its operation id before any file is touched, so
/// that a request that arrives twice imports nothing twice; its file work is made off the
/// thread of the core; and the reservation ends however it went.
pub(crate) async fn add_sounds_on(
    app: &Arc<App>,
    playables: Vec<SoundData>,
    destination_id: Option<String>,
    move_file: bool,
    start_index: Option<usize>,
    operation_id: Option<String>,
) -> Result<AddSoundsResult, CommandError> {
    let fingerprint = ImportFingerprint::new(
        &playables,
        destination_id.as_deref(),
        move_file,
        start_index,
    );

    // A request that arrives twice imports nothing twice: the first one's result is returned.
    // A destination given by uuid must exist before any file is moved.
    let begun_id = operation_id.clone();
    let reserved = fingerprint.clone();
    let looked_up = destination_id.clone();
    let check_playables = playables.clone();
    let action = on_core_result(app, move |core| {
        core.begin_import(
            begun_id.as_deref(),
            &reserved,
            &check_playables,
            looked_up.as_deref(),
            move_file,
            start_index,
        )
    })
    .await?;

    let imported = match action {
        ImportAction::AlreadyCompleted(result) => return Ok(result),
        ImportAction::RecoverStaged(imported) => imported,
        ImportAction::Proceed(location) => {
            let staged = tauri::async_runtime::spawn_blocking(move || {
                import_files(playables, &location, move_file)
            })
            .await;
            let imported = match staged {
                Ok(imported) => imported,
                Err(error) => {
                    // The reservation ends all the same, or the id would be under way for good.
                    if let Err(lost) = on_core(app, move |core| {
                        core.finish_import(operation_id.as_deref(), fingerprint, None)
                    })
                    .await
                    {
                        log::error!("the import was lost, and its reservation with it: {lost}");
                    }
                    return Err(CommandError::unknown(format!(
                        "the import was lost: {error}"
                    )));
                }
            };
            let op_id = operation_id.clone();
            let staged_copy = imported.clone();
            on_core_result(app, move |core| {
                core.record_staged_import(op_id.as_deref(), &staged_copy)
            })
            .await?;
            imported
        }
    };

    // An import that was put in the library is remembered by its id, with its result; one
    // that failed is forgotten, and can be tried again.
    on_core_result(app, move |core| {
        let result = core.commit_add_sounds(imported, destination_id, start_index);
        core.finish_import(operation_id.as_deref(), fingerprint, result.as_ref().ok());
        result
    })
    .await
}

#[tauri::command]
pub async fn save_soundboards(state: State<'_, AppState>) -> Result<(), CommandError> {
    on_core_result(&state.0, |core| core.save_soundboards()).await
}

#[tauri::command]
pub async fn get_unfinished_imports(
    state: State<'_, AppState>,
) -> Result<Vec<crate::state::UnfinishedImportView>, CommandError> {
    on_core(&state.0, |core| core.unfinished_imports_view()).await
}

#[tauri::command]
pub async fn cancel_unfinished_import(
    state: State<'_, AppState>,
    operation_id: String,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| {
        core.cancel_unfinished_import(&operation_id)
    })
    .await
}

/// What a command that edits the soundboards fails with: a file that could not be written is
/// the save's failure, and the edit was undone.
fn edit_failed(error: CoreError) -> CommandError {
    match error {
        error @ (CoreError::Io(_) | CoreError::Json(_)) => CommandError::library_save_failed(error),
        error => error.into(),
    }
}

#[tauri::command]
pub async fn edit_playable(
    state: State<'_, AppState>,
    data: PlayableNode,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| core.edit_playable(&data)).await
}

#[tauri::command]
pub async fn copy_or_move_playable(
    state: State<'_, AppState>,
    uuid: String,
    destination_id: Option<String>,
    r#move: bool,
    destination_index: usize,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| {
        core.copy_or_move_playable(&uuid, destination_id, r#move, destination_index)
            .map_err(edit_failed)
    })
    .await
}

#[tauri::command]
pub async fn delete_playable(state: State<'_, AppState>, uuid: String) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| {
        core.delete_playable(&uuid).map_err(edit_failed)
    })
    .await
}

/// A new sound for each of the paths (`Sound.getNewSoundsFromPaths`), the empty ones left
/// out. Run off the thread of the event loop, as the commands of the window that carry the
/// paths of the user are.
#[tauri::command]
pub async fn get_sound_data_from_paths(paths: Vec<String>) -> Vec<SoundData> {
    on_blocking(move || sound_data_from_paths(&paths))
        .await
        .unwrap_or_default()
}

/// What the command makes of the paths, without the runtime of Tauri around it: what
/// [`get_sound_data_from_paths`] runs off the thread of the event loop, and what a test calls
/// directly.
pub(crate) fn sound_data_from_paths(paths: &[String]) -> Vec<SoundData> {
    paths
        .iter()
        .filter(|path| !path.is_empty())
        .map(|path| sound_from_path(path))
        .collect()
}

/// The paths that are audio files, and the packages among them: a package is imported as a
/// soundboard when it is added. Run off the thread of the event loop, as the commands of the
/// window that carry the paths of the user are.
#[tauri::command]
pub async fn get_valid_sound_paths(paths: Vec<String>) -> Vec<String> {
    on_blocking(move || valid_sound_paths(paths))
        .await
        .unwrap_or_default()
}

/// What the command keeps, without the runtime of Tauri around it: what
/// [`get_valid_sound_paths`] runs off the thread of the event loop, and what a test calls
/// directly.
pub(crate) fn valid_sound_paths(paths: Vec<String>) -> Vec<String> {
    paths
        .into_iter()
        .filter(|path| paths::has_extension(path, &SOUND_EXTENSIONS) || is_package(Path::new(path)))
        .collect()
}

#[tauri::command]
pub async fn get_playable_root(
    state: State<'_, AppState>,
    uuid: String,
) -> Result<Option<SoundboardData>, CommandError> {
    on_core(&state.0, move |core| core.get_playable_root(&uuid)).await
}

#[tauri::command]
pub async fn get_playable(
    state: State<'_, AppState>,
    uuid: String,
) -> Result<Option<PlayableView>, CommandError> {
    on_core(&state.0, move |core| core.get_playable(&uuid)).await
}

#[tauri::command]
pub async fn get_container_items(
    state: State<'_, AppState>,
    uuid: String,
) -> Result<Vec<PlayableView>, CommandError> {
    on_core(&state.0, move |core| core.get_container_items(&uuid)).await
}

#[tauri::command]
pub async fn get_container_names(
    state: State<'_, AppState>,
    uuid: String,
) -> Result<Vec<NameNode>, CommandError> {
    on_core(&state.0, move |core| core.get_container_names(&uuid)).await
}

#[tauri::command]
pub async fn create_group(
    state: State<'_, AppState>,
    main_uuid: String,
    second_uuid: String,
    copy: bool,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| {
        core.create_group(&main_uuid, &second_uuid, copy)
            .map_err(edit_failed)
    })
    .await
}

#[tauri::command]
pub async fn ungroup_group(
    state: State<'_, AppState>,
    group_uuid: String,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| {
        core.ungroup_group(&group_uuid).map_err(edit_failed)
    })
    .await
}
#[tauri::command]
pub async fn create_empty_group(
    state: State<'_, AppState>,
    soundboard_uuid: String,
    name: String,
    mode: Option<GroupMode>,
) -> Result<PlayableNode, CommandError> {
    on_core_result(&state.0, move |core| {
        core.create_empty_group(&soundboard_uuid, &name, mode)
    })
    .await
}

#[tauri::command]
pub async fn reset_group_progress(
    state: State<'_, AppState>,
    group_uuid: String,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| core.reset_group_progress(&group_uuid)).await
}

#[tauri::command]
pub async fn get_soundboard(
    state: State<'_, AppState>,
    uuid: String,
) -> Result<SoundboardView, CommandError> {
    on_core_result(&state.0, move |core| core.get_soundboard(&uuid)).await
}

#[tauri::command]
pub fn get_new_soundboard() -> SoundboardData {
    new_soundboard("")
}

#[tauri::command]
pub async fn add_soundboard(
    state: State<'_, AppState>,
    soundboard: SoundboardData,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| core.add_soundboard(soundboard)).await
}

#[tauri::command]
pub async fn move_soundboard(
    state: State<'_, AppState>,
    uuid: String,
    destination_index: usize,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| {
        core.move_soundboard(&uuid, destination_index)
            .map_err(edit_failed)
    })
    .await
}

#[tauri::command]
pub async fn delete_soundboard(
    state: State<'_, AppState>,
    uuid: String,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| {
        core.delete_soundboard(&uuid).map_err(edit_failed)
    })
    .await
}

#[tauri::command]
pub async fn edit_soundboard(
    state: State<'_, AppState>,
    soundboard: SoundboardData,
) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| core.edit_soundboard(soundboard)).await
}
#[tauri::command]
pub fn set_current_soundboard(state: State<'_, AppState>, uuid: String) {
    state.0.post(move |core| {
        if let Err(error) = core.set_current_soundboard(&uuid) {
            log::warn!("The soundboard could not be selected: {error}");
        }
    });
}

#[tauri::command]
pub async fn get_current_soundboard(
    state: State<'_, AppState>,
) -> Result<Option<SoundboardData>, CommandError> {
    on_core(&state.0, |core| core.get_current_soundboard()).await
}

#[tauri::command]
pub async fn get_soundboards(
    state: State<'_, AppState>,
) -> Result<Vec<SoundboardData>, CommandError> {
    on_core(&state.0, |core| core.get_soundboards()).await
}

#[tauri::command]
pub async fn get_initial_soundboard_index(
    state: State<'_, AppState>,
) -> Result<usize, CommandError> {
    on_core(&state.0, |core| core.current_index()).await
}

#[tauri::command]
pub async fn sort_soundboard(state: State<'_, AppState>, uuid: String) -> Result<(), CommandError> {
    on_core_result(&state.0, move |core| core.sort_soundboard(&uuid)).await
}
