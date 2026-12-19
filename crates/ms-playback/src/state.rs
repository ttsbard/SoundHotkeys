//! The playback progress of every group of the application: the [`GroupSelector`]s at work,
//! and the progress as it is persisted to `playbackState.json`. The port of
//! `PlaybackStateCache` (`src/main/data/playbackStateCache.ts`).
//!
//! Only confirmed progress reaches the persisted state: the launch of a group advances its
//! selector at once, but what is saved is captured when the audio engine confirmed the start
//! and the launch settled, when it was stopped, or right before the application quits
//! (`commitStartedLaunches()`). A launch that was never confirmed leaves the saved progress
//! as it was, so that its variant is not consumed.

use std::collections::BTreeMap;

use ms_core::models::{GroupProgress, GroupProgressView, PlaybackStateData};

use crate::selector::GroupSelector;

/// The selectors of every group the engine knows, and what of their progress is persisted.
#[derive(Debug, Default)]
pub(crate) struct ProgressStore {
    selectors: BTreeMap<String, GroupSelector>,
    /// What `playbackState.json` is to hold: the last confirmed progress of every group, by
    /// the uuid of the group.
    persisted: PlaybackStateData,
    /// Whether the persisted progress moved on since the caller last asked.
    changed: bool,
    /// The groups captured for persistence, in order: what the fork's tests record.
    #[cfg(test)]
    captures: Vec<String>,
}

impl ProgressStore {
    /// A store that continues the saved progress.
    pub(crate) fn with_persisted(persisted: PlaybackStateData) -> Self {
        Self {
            persisted,
            ..Self::default()
        }
    }

    pub(crate) fn selector(&self, uuid: &str) -> Option<&GroupSelector> {
        self.selectors.get(uuid)
    }

    pub(crate) fn selector_mut(&mut self, uuid: &str) -> Option<&mut GroupSelector> {
        self.selectors.get_mut(uuid)
    }

    pub(crate) fn insert(&mut self, selector: GroupSelector) {
        self.selectors.insert(selector.uuid().to_owned(), selector);
    }

    pub(crate) fn remove(&mut self, uuid: &str) -> Option<GroupSelector> {
        self.selectors.remove(uuid)
    }

    /// The uuid of every group the engine knows, in alphabetical order.
    pub(crate) fn uuids(&self) -> impl Iterator<Item = &str> {
        self.selectors.keys().map(String::as_str)
    }

    /// The uuid of every group the persisted progress has an entry for, in alphabetical order.
    pub(crate) fn saved_uuids(&self) -> impl Iterator<Item = &str> {
        self.persisted.groups.keys().map(String::as_str)
    }

    /// The progress saved for a group, when there is any.
    pub(crate) fn saved(&self, uuid: &str) -> Option<&GroupProgress> {
        self.persisted.groups.get(uuid)
    }

    /// What `playbackState.json` is to hold.
    pub(crate) fn persisted(&self) -> &PlaybackStateData {
        &self.persisted
    }

    /// Whether the persisted progress moved on since the last call; forgets it did.
    pub(crate) fn take_changes(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Stores the current progress of the group (`PlaybackStateCache.capture()`).
    pub(crate) fn capture(&mut self, uuid: &str) {
        let Some(progress) = self.selectors.get(uuid).map(GroupSelector::capture) else {
            return;
        };
        self.persisted.groups.insert(uuid.to_owned(), progress);
        self.changed = true;
        #[cfg(test)]
        self.captures.push(uuid.to_owned());
    }

    /// Stores a pre-captured progress snapshot for the group (`captureSnapshot()`).
    pub(crate) fn capture_snapshot(&mut self, uuid: &str, progress: GroupProgress) {
        self.persisted.groups.insert(uuid.to_owned(), progress);
        self.changed = true;
    }

    /// Removes the persisted progress of groups that do not exist anymore (`drop()`).
    pub(crate) fn drop(&mut self, uuids: &[String]) {
        for uuid in uuids {
            self.changed |= self.persisted.groups.remove(uuid).is_some();
        }
    }

    /// The UI-facing snapshot of the progress of a group.
    pub(crate) fn view(&self, uuid: &str) -> Option<GroupProgressView> {
        self.selectors.get(uuid).map(GroupSelector::progress_view)
    }

    pub(crate) fn reset_version(&self, uuid: &str) -> Option<u64> {
        self.selectors.get(uuid).map(GroupSelector::reset_version)
    }

    pub(crate) fn run_version(&self, uuid: &str) -> Option<u64> {
        self.selectors.get(uuid).map(GroupSelector::run_version)
    }

    /// Takes the choice the group made for a failed launch back (`undoLaunch()`).
    pub(crate) fn undo_launch(&mut self, uuid: &str, progress_before: &GroupProgress) -> bool {
        self.selectors
            .get_mut(uuid)
            .is_some_and(|selector| selector.undo_launch(progress_before))
    }

    /// The groups captured for persistence since the store was made, in order.
    #[cfg(test)]
    pub(crate) fn captures(&self) -> &[String] {
        &self.captures
    }
}

#[cfg(test)]
mod tests {
    use ms_core::models::GroupMode;

    use super::*;

    #[test]
    fn a_fresh_store_has_nothing_to_save() {
        let mut store = ProgressStore::default();
        assert!(store.selector("group").is_none());
        assert!(store.saved("group").is_none());
        assert_eq!(store.uuids().count(), 0);
        assert_eq!(*store.persisted(), PlaybackStateData::default());
        assert!(!store.take_changes());

        // Capturing a group the store does not know is not a change.
        store.capture("group");
        assert!(!store.take_changes());
    }

    #[test]
    fn capture_stores_the_progress_of_the_group() {
        let mut store = ProgressStore::default();
        store.insert(GroupSelector::new(
            "group",
            GroupMode::Sequence,
            &["a".to_owned(), "b".to_owned()],
        ));
        store.selector_mut("group").unwrap().reset();
        assert!(!store.take_changes(), "the selector alone is not persisted");
        assert_eq!(store.persisted(), &PlaybackStateData::default());

        let mut random = crate::random::SystemRandom;
        store
            .selector_mut("group")
            .unwrap()
            .select(&mut random)
            .unwrap();
        assert!(!store.take_changes(), "a launch alone is not persisted");

        store.capture("group");
        assert!(store.take_changes());
        assert!(!store.take_changes());
        assert_eq!(
            store.saved("group"),
            Some(&GroupProgress {
                mode: GroupMode::Sequence,
                child_uuids: vec!["a".to_owned(), "b".to_owned()],
                sequence_index: 0,
                shuffle_order: Vec::new(),
                shuffle_index: 0,
                last_choice_uuid: Some("a".to_owned()),
            })
        );
        assert_eq!(store.view("group").unwrap().played_count, 1);
        // The reset before the launch counts for the reset generation, the launch for the run
        // generation.
        assert_eq!(store.reset_version("group"), Some(1));
        assert_eq!(store.run_version("group"), Some(2));
    }

    #[test]
    fn snapshots_and_drops_change_the_persisted_state() {
        let mut store = ProgressStore::default();
        store.insert(GroupSelector::new(
            "group",
            GroupMode::First,
            &["a".to_owned(), "b".to_owned()],
        ));
        let progress = store.selector("group").unwrap().capture();
        store.capture_snapshot("group", progress.clone());
        assert!(store.take_changes());
        assert_eq!(store.saved("group"), Some(&progress));

        // Dropping an entry that is not there is not a change.
        store.drop(&["other".to_owned()]);
        assert!(!store.take_changes());

        store.drop(&["group".to_owned(), "other".to_owned()]);
        assert!(store.take_changes());
        assert!(store.saved("group").is_none());
    }
}
