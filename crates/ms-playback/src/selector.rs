//! The playback progress of one group, and how the group picks what a launch plays: the port
//! of the progress fields and methods of `Group` (`src/main/data/models/group.ts`).
//!
//! A selector stands for one group and knows it by its uuid, its [`GroupMode`] and the uuids
//! of its direct children in display order. The sounds themselves stay in the soundboards:
//! what a group holds only matters here as the order its children are in.
//!
//! # Versions
//!
//! * The *progress version* moves on every state change, a launch and a reorder included. The
//!   engine compares it before and after a launch to learn which groups chose a sound.
//! * The *run generation* only moves on when a launch consumes a variant and when the progress
//!   is cleared (a manual reset, a mode change, an emptied group). A deferred rollback
//!   survives a reorder, while a reset or a newer launch invalidates it.
//! * The *reset generation* only moves on when the progress is cleared, so that a rollback
//!   never overwrites a manual reset or a mode change.

use std::collections::HashSet;

use ms_core::models::{GroupMode, GroupProgress, GroupProgressView};

use crate::random::{pick, RandomSource};

/// Why a launch of a group plays nothing (`Error("The group is empty.")` in the fork).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmptyGroup;

/// What the UI is told when a launch finds a group empty.
pub const GROUP_EMPTY_MESSAGE: &str = "The group is empty.";

/// The playback progress of one group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSelector {
    uuid: String,
    mode: GroupMode,
    /// The uuids of the direct children, in display order.
    children: Vec<String>,
    /// The cursor of the sequence mode: the index of the child that played last, or the
    /// position in front of the one that plays next once the child that played last was
    /// removed. -1 when nothing was played yet.
    current: isize,
    /// The children of the current shuffle cycle, the played ones first.
    shuffle_order: Vec<String>,
    shuffle_index: usize,
    /// The uuid of the child that was selected last. Only meaningful for the modes that pick
    /// one child.
    last_choice_uuid: Option<String>,
    progress_version: u64,
    run_version: u64,
    reset_version: u64,
}

impl GroupSelector {
    /// A selector for a group that has not played anything yet.
    pub fn new(uuid: impl Into<String>, mode: GroupMode, children: &[String]) -> Self {
        Self {
            uuid: uuid.into(),
            mode,
            children: children.to_vec(),
            current: -1,
            shuffle_order: Vec::new(),
            shuffle_index: 0,
            last_choice_uuid: None,
            progress_version: 0,
            run_version: 0,
            reset_version: 0,
        }
    }

    pub fn uuid(&self) -> &str {
        &self.uuid
    }

    pub fn mode(&self) -> GroupMode {
        self.mode
    }

    /// The uuids of the direct children, as the selector last saw them.
    pub fn children(&self) -> &[String] {
        &self.children
    }

    pub fn progress_version(&self) -> u64 {
        self.progress_version
    }

    pub fn run_version(&self) -> u64 {
        self.run_version
    }

    pub fn reset_version(&self) -> u64 {
        self.reset_version
    }

    /// Chooses the children the next launch plays and advances the progress, like
    /// `getDirectPlayables()`: one child for `First`, `Sequence`, `Random` and `Shuffle`, all
    /// of them for `Combine`. Returns their uuids in the order they play in.
    ///
    /// `Combine` consumes nothing: the versions stay as they are. A group without children
    /// gives [`EmptyGroup`] and keeps its progress.
    pub fn select(&mut self, random: &mut dyn RandomSource) -> Result<Vec<String>, EmptyGroup> {
        if self.children.is_empty() {
            return Err(EmptyGroup);
        }
        let index = match self.mode {
            GroupMode::First => 0,
            GroupMode::Sequence => {
                self.current = (self.current + 1) % self.children.len() as isize;
                self.current as usize
            }
            GroupMode::Random => pick(random, self.children.len()),
            GroupMode::Combine => return Ok(self.children.clone()),
            GroupMode::Shuffle => return Ok(vec![self.next_shuffle_child(random)]),
        };
        self.last_choice_uuid = Some(self.children[index].clone());
        self.progress_version += 1; // The launch consumed a variant: invalidate older pending rollbacks.
        self.run_version += 1;
        Ok(vec![self.children[index].clone()])
    }

    /// Brings the selector in line with its group after the user edited it: children added,
    /// removed, moved or sorted, or another mode picked. It is what `addChild()`,
    /// `moveChild()`, `removeChild()`, `sortChildren()` and `edit()` do in the fork, applied
    /// one after the other. The progress survives a change of the composition or of the order:
    /// the sequence cursor and the shuffle cycle follow the children by their uuids. Only a
    /// mode change and an emptied group clear it.
    ///
    /// Returns whether anything changed.
    pub fn reconcile(
        &mut self,
        mode: GroupMode,
        children: &[String],
        random: &mut dyn RandomSource,
    ) -> bool {
        let version_before = self.progress_version;
        // A mode change returns the group to its pre-first-launch state.
        if mode != self.mode {
            self.mode = mode;
            self.clear_progress();
        }

        let kept: HashSet<&str> = children.iter().map(String::as_str).collect();
        let removed: Vec<String> = self
            .children
            .iter()
            .filter(|child| !kept.contains(child.as_str()))
            .cloned()
            .collect();
        for child in &removed {
            self.child_removed(child);
        }

        let known: HashSet<&str> = self.children.iter().map(String::as_str).collect();
        let added: Vec<String> = children
            .iter()
            .filter(|child| !known.contains(child.as_str()))
            .cloned()
            .collect();
        for child in &added {
            self.children.push(child.clone());
            self.child_added(child, random);
        }

        // A move ending at the same position changes nothing and keeps pending rollbacks valid.
        if self.children_reordered(children.to_vec()) {
            self.progress_version += 1;
        }
        self.progress_version != version_before
    }

    /// Manual progress reset: clears the cycle and the last choice, returning to the state
    /// before the first launch. Does not stop audio and takes effect on the next launch.
    pub fn reset(&mut self) {
        self.clear_progress();
    }

    /// The UI-facing snapshot of the playback progress (`getProgressView()`).
    pub fn progress_view(&self) -> GroupProgressView {
        let (played_count, played_child_uuids) = match self.mode {
            GroupMode::Shuffle => (
                self.shuffle_index,
                self.shuffle_order[..self.shuffle_index].to_vec(),
            ),
            // The 1-based position of the last played child.
            GroupMode::Sequence if self.current >= 0 => (self.current as usize + 1, Vec::new()),
            _ => (0, Vec::new()),
        };
        GroupProgressView {
            group_uuid: self.uuid.clone(),
            played_count,
            total_count: self.children.len(),
            played_child_uuids,
        }
    }

    /// Captures the current playback progress for persistence (`captureProgress()`).
    pub fn capture(&self) -> GroupProgress {
        GroupProgress {
            mode: self.mode,
            child_uuids: self.children.clone(),
            sequence_index: self.current,
            shuffle_order: self.shuffle_order.clone(),
            shuffle_index: self.shuffle_index,
            last_choice_uuid: self.last_choice_uuid.clone(),
        }
    }

    /// Restores persisted playback progress (`applyProgress()`).
    ///
    /// Returns `false` after a full reset when the snapshot does not fit the group anymore
    /// (another composition, another mode, or a damaged queue). The same children in another
    /// order are accepted: the shuffle queue is restored by uuid and the sequence position is
    /// recomputed from the last choice.
    pub fn apply(&mut self, progress: &GroupProgress) -> bool {
        match self.validate(progress) {
            Some(validated) => {
                self.apply_validated(progress, validated);
                true
            }
            None => {
                self.clear_progress();
                false
            }
        }
    }

    /// Undoes the variant consumption of a failed launch (`undoLaunch()`): the pre-launch
    /// snapshot is applied when it still fits the group, a reorder included, and otherwise
    /// reconciled with the changed composition: the choice this group made for the launch is
    /// taken back, while additions and removals that happened in between keep their effect.
    /// Returns `false` when only the reconciliation was possible.
    ///
    /// Only to be called while no manual reset or newer launch touched the group: the run
    /// generation guard in the playback manager.
    pub fn undo_launch(&mut self, progress_before: &GroupProgress) -> bool {
        match self.validate(progress_before) {
            Some(validated) => {
                self.apply_validated(progress_before, validated);
                true
            }
            None => {
                self.undo_last_consumption(progress_before);
                false
            }
        }
    }

    /// Returns the next child of the current shuffle cycle, starting a new cycle when it is
    /// exhausted (`nextShuffleChild()`).
    fn next_shuffle_child(&mut self, random: &mut dyn RandomSource) -> String {
        if self.shuffle_index >= self.shuffle_order.len() {
            // The child that played last: the end of the finished cycle, or the one the
            // progress was restored with.
            let previous_last = self
                .shuffle_order
                .last()
                .or(self.last_choice_uuid.as_ref())
                .cloned();
            self.shuffle_order.clone_from(&self.children);
            // Fisher-Yates shuffle, once per cycle.
            for index in (1..self.shuffle_order.len()).rev() {
                self.shuffle_order.swap(index, pick(random, index + 1));
            }
            // Avoid an immediate repeat on the boundary between cycles.
            let repeats_first =
                previous_last.as_deref() == self.shuffle_order.first().map(String::as_str);
            if self.shuffle_order.len() >= 2 && repeats_first {
                let swap_index = 1 + pick(random, self.shuffle_order.len() - 1);
                self.shuffle_order.swap(0, swap_index);
            }
            self.shuffle_index = 0;
        }
        let child = self.shuffle_order[self.shuffle_index].clone();
        self.shuffle_index += 1;
        self.last_choice_uuid = Some(child.clone());
        self.progress_version += 1; // The launch consumed a variant: invalidate older pending rollbacks.
        self.run_version += 1;
        child
    }

    /// Clears the whole playback state of the group (`clearProgress()`).
    fn clear_progress(&mut self) {
        self.current = -1;
        self.shuffle_order.clear();
        self.shuffle_index = 0;
        self.last_choice_uuid = None;
        self.progress_version += 1;
        self.run_version += 1; // A reset starts a new run: pending rollbacks must not apply anymore.
        self.reset_version += 1;
    }

    /// What `addChild()` does once the child is in the list.
    fn child_added(&mut self, child: &str, random: &mut dyn RandomSource) {
        let upcoming = self.find_upcoming_sequence_child();
        if self.mode == GroupMode::Shuffle {
            self.insert_into_shuffle_remainder(child, random);
        } else {
            self.realign_sequence_cursor(upcoming.as_deref());
        }
        self.progress_version += 1;
    }

    /// What `removeChild()` does while the child is still in the list.
    fn child_removed(&mut self, child: &str) {
        let index = self.position(child).expect("the child is in the list");
        // The former right neighbor of the removed child, used to reposition the sequence cursor.
        let right_neighbor = self.children.get(index + 1).cloned();
        let upcoming = self.find_upcoming_sequence_child();
        let cursor_child = self.sequence_cursor_child();
        let was_last_choice = self.last_choice_uuid.as_deref() == Some(child);

        self.children.remove(index);

        if self.children.is_empty() {
            self.clear_progress(); // The group was emptied: return to the pre-first-launch state.
            return;
        }

        match self.mode {
            GroupMode::Shuffle => {
                self.remove_from_shuffle_cycle(child);
                if was_last_choice {
                    self.last_choice_uuid = None;
                }
            }
            GroupMode::Sequence => {
                if cursor_child.as_deref() == Some(child) {
                    // The child the cursor is attached to was removed: the next one to play is
                    // its former right neighbor. Park the cursor in front of it, or wrap to the
                    // start (shown as 0/N).
                    self.last_choice_uuid = None;
                    self.current = right_neighbor
                        .as_deref()
                        .and_then(|neighbor| self.position(neighbor))
                        .map_or(-1, |index| index as isize - 1);
                } else {
                    self.realign_sequence_cursor(upcoming.as_deref());
                }
            }
            _ => {
                if was_last_choice {
                    self.last_choice_uuid = None;
                }
            }
        }
        self.progress_version += 1; // Emptying the group already bumped via clear_progress.
    }

    /// What `moveChild()` and `sortChildren()` do once the children are in their new order.
    /// Returns whether any child changed its position.
    fn children_reordered(&mut self, children: Vec<String>) -> bool {
        let upcoming = self.find_upcoming_sequence_child();
        let moved = self.children != children;
        self.children = children;
        self.realign_sequence_cursor(upcoming.as_deref());
        moved
    }

    /// Inserts a newly added child once at a random place in the unplayed remainder of the
    /// current shuffle cycle (`insertIntoShuffleRemainder()`). When the cycle is exhausted
    /// (N/N), the child is the only remaining entry and plays first on the next launch. A
    /// cycle that has not started yet stays untouched, keeping the fresh 0/N state.
    fn insert_into_shuffle_remainder(&mut self, child: &str, random: &mut dyn RandomSource) {
        if self.shuffle_order.is_empty() && self.shuffle_index == 0 {
            return;
        }
        let places = self.shuffle_order.len() - self.shuffle_index + 1;
        let position = self.shuffle_index + pick(random, places);
        self.shuffle_order.insert(position, child.to_owned());
    }

    /// Removes a child from the current shuffle cycle (`removeFromShuffleCycle()`). The
    /// played count is only decremented when a played entry is removed.
    fn remove_from_shuffle_cycle(&mut self, child: &str) {
        let Some(index) = self.shuffle_order.iter().position(|entry| entry == child) else {
            return; // Cycle not started yet or the entry is not part of it.
        };
        self.shuffle_order.remove(index);
        if index < self.shuffle_index {
            self.shuffle_index -= 1;
        }
    }

    /// When the sequence cursor is synthetic (points in front of the upcoming child because
    /// the last played one was removed), returns that upcoming child, otherwise `None`.
    fn find_upcoming_sequence_child(&self) -> Option<String> {
        let fresh_or_anchored = self.last_choice_uuid.is_some() || self.current < 0;
        if self.mode != GroupMode::Sequence || fresh_or_anchored {
            return None;
        }
        self.children.get(self.current as usize + 1).cloned()
    }

    /// The child the sequence cursor is attached to: the last played one when bound to a
    /// uuid, or the upcoming one when the cursor is synthetic.
    fn sequence_cursor_child(&self) -> Option<String> {
        if self.mode != GroupMode::Sequence {
            return None;
        }
        if let Some(last) = &self.last_choice_uuid {
            return (self.position(last).is_some()).then(|| last.clone());
        }
        if self.current >= 0 {
            return self.children.get(self.current as usize + 1).cloned();
        }
        None
    }

    /// Recomputes the sequence cursor after a structural change: it keeps pointing at the last
    /// played child (by uuid) or in front of the same upcoming child. A group that has not
    /// started playing yet keeps its fresh cursor at -1.
    fn realign_sequence_cursor(&mut self, upcoming: Option<&str>) {
        if self.mode != GroupMode::Sequence {
            return;
        }
        if let Some(last) = self.last_choice_uuid.clone() {
            self.current = self.index_or_minus_one(&last);
        } else if let Some(upcoming) = upcoming {
            self.current = self
                .position(upcoming)
                .map_or(-1, |index| index as isize - 1);
        }
    }

    /// Checks a snapshot against the current mode and composition without changing anything
    /// (`validateProgress()`). Returns the derived cursor positions, or `None` when the
    /// snapshot cannot be applied.
    fn validate(&self, progress: &GroupProgress) -> Option<(isize, Vec<String>)> {
        if progress.mode != self.mode {
            return None;
        }

        // Composition check by uuid set: another order of the same entries is fine.
        if !same_set(&progress.child_uuids, &self.children) {
            return None;
        }

        // Sequence cursor: the position is derived from the last played uuid; the stored
        // index is only used when no uuid is bound (fresh group or synthetic cursor after a
        // removal).
        let anchored_index = progress
            .last_choice_uuid
            .as_ref()
            .and_then(|last| self.position(last));
        let sequence_index = anchored_index.map_or(progress.sequence_index, |index| index as isize);
        if sequence_index < -1 || sequence_index >= self.children.len() as isize {
            return None;
        }

        let mut shuffle_order = Vec::new();
        if self.mode == GroupMode::Shuffle {
            if progress.shuffle_index > progress.shuffle_order.len() {
                return None;
            }
            // A damaged queue: duplicates or foreign uuids.
            if !progress.shuffle_order.is_empty()
                && !same_set(&progress.shuffle_order, &self.children)
            {
                return None;
            }
            for uuid in &progress.shuffle_order {
                self.position(uuid)?; // Every entry has to be a child.
                shuffle_order.push(uuid.clone());
            }
        }
        Some((sequence_index, shuffle_order))
    }

    /// Mutates the selector to the state of an already validated snapshot (`applyValidated()`).
    fn apply_validated(&mut self, progress: &GroupProgress, validated: (isize, Vec<String>)) {
        self.current = validated.0;
        if self.mode == GroupMode::Shuffle {
            self.shuffle_order = validated.1;
            self.shuffle_index = progress.shuffle_index;
        } else {
            self.shuffle_order.clear();
            self.shuffle_index = 0;
        }
        self.last_choice_uuid = self.known_choice(progress.last_choice_uuid.clone());
        self.progress_version += 1;
    }

    /// Steps the last consumption back without restoring the snapshot
    /// (`undoLastConsumption()`): used when the composition changed since the launch and the
    /// snapshot cannot be applied anymore.
    fn undo_last_consumption(&mut self, progress_before: &GroupProgress) {
        match self.mode {
            GroupMode::Shuffle => {
                // The launch put its choice at the end of the played part: take it back out.
                let last_played = self
                    .shuffle_index
                    .checked_sub(1)
                    .and_then(|index| self.shuffle_order.get(index));
                if last_played.is_some() && self.last_choice_uuid.as_ref() == last_played {
                    self.shuffle_index -= 1;
                }
            }
            GroupMode::Sequence => {
                if let Some(last) = &progress_before.last_choice_uuid {
                    // Re-anchor the cursor on the previously played child, in the current order.
                    self.current = self.index_or_minus_one(last);
                } else {
                    // Park the cursor in front of the same upcoming child as before the
                    // launch, or back to the fresh state (-1) when that child is gone.
                    let park_uuid = usize::try_from(progress_before.sequence_index + 1)
                        .ok()
                        .and_then(|index| progress_before.child_uuids.get(index));
                    let park_index = park_uuid.and_then(|park| self.position(park));
                    self.current = match park_index {
                        Some(park_index) if progress_before.sequence_index >= 0 => {
                            park_index as isize - 1
                        }
                        _ => -1,
                    };
                }
            }
            _ => {}
        }
        // The previous last choice anchors the state again when it still exists; a removed
        // one leaves the group without an anchor.
        self.last_choice_uuid = self.known_choice(progress_before.last_choice_uuid.clone());
        self.progress_version += 1;
    }

    fn position(&self, uuid: &str) -> Option<usize> {
        self.children.iter().position(|child| child == uuid)
    }

    fn index_or_minus_one(&self, uuid: &str) -> isize {
        self.position(uuid).map_or(-1, |index| index as isize)
    }

    /// The uuid when it is one of the children, `None` otherwise.
    fn known_choice(&self, uuid: Option<String>) -> Option<String> {
        uuid.filter(|uuid| self.position(uuid).is_some())
    }
}

/// Whether two lists hold the same entries, whatever their order (`Utils.arraysEqual` of the
/// sorted lists).
fn same_set(a: &[String], b: &[String]) -> bool {
    let mut a = a.to_vec();
    let mut b = b.to_vec();
    a.sort_unstable();
    b.sort_unstable();
    a == b
}

#[cfg(test)]
mod tests {
    use ms_core::models::GroupMode;

    use super::*;

    fn selector(mode: GroupMode, children: &[&str]) -> GroupSelector {
        GroupSelector::new(
            "group",
            mode,
            &children
                .iter()
                .map(|child| child.to_string())
                .collect::<Vec<_>>(),
        )
    }

    /// A source that must never be asked: the steps under test draw no random number.
    struct NoRandom;

    impl RandomSource for NoRandom {
        fn random(&mut self) -> f64 {
            panic!("unexpected random call")
        }
    }

    #[test]
    fn a_fresh_selector_has_not_played_anything() {
        let selector = selector(GroupMode::Sequence, &["a", "b"]);
        assert_eq!(selector.progress_version(), 0);
        assert_eq!(selector.run_version(), 0);
        assert_eq!(selector.reset_version(), 0);
        assert_eq!(selector.children(), ["a", "b"]);
        assert_eq!(selector.mode(), GroupMode::Sequence);
        assert_eq!(selector.uuid(), "group");
        assert_eq!(
            selector.progress_view(),
            GroupProgressView {
                group_uuid: "group".to_owned(),
                played_count: 0,
                total_count: 2,
                played_child_uuids: Vec::new(),
            }
        );
    }

    #[test]
    fn an_empty_group_is_not_launchable_and_keeps_its_state() {
        let mut selector = selector(GroupMode::Shuffle, &[]);
        assert_eq!(selector.select(&mut NoRandom), Err(EmptyGroup));
        assert_eq!(selector.progress_version(), 0);
        assert_eq!(selector.run_version(), 0);
        assert_eq!(selector.reset_version(), 0);
    }

    #[test]
    fn reconcile_reports_whether_anything_changed() {
        let mut selector = selector(GroupMode::Sequence, &["a", "b"]);
        let children = selector.children().to_vec();
        assert!(!selector.reconcile(GroupMode::Sequence, &children, &mut NoRandom));
        assert_eq!(selector.progress_version(), 0);

        // The same children in another order are a change, once, and move them.
        let reordered = ["b".to_owned(), "a".to_owned()];
        assert!(selector.reconcile(GroupMode::Sequence, &reordered, &mut NoRandom));
        assert_eq!(selector.children(), ["b", "a"]);
        assert_eq!(selector.progress_version(), 1);
        assert!(!selector.reconcile(GroupMode::Sequence, &reordered, &mut NoRandom));
    }
}
