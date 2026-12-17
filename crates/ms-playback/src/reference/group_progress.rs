//! The checks of `tests/groupProgress.test.js` (roadmap 003, stage 05), ported one by one.
//!
//! The first half of the file is about the progress of a group on its own (`Group` of the
//! fork): it runs on [`GroupSelector`] directly, where the fork's tests move, add and remove
//! children through the model. The second half is about `AudioManager` and runs on
//! [`App`](crate::test_support::App).
//!
//! Left out, because they are the storage layer's and not the playback engine's:
//! `createEmptyGroup` (twice), `createGroup` and `getContainerNames`. Of
//! `Soundboard.sortChildren` only what concerns playback is ported.

use std::sync::Arc;

use ms_core::{
    models::{GroupMode, GroupProgress, PlayableNode},
    ports::AppEvent,
};

use crate::{
    random::RandomSource,
    selector::{EmptyGroup, GroupSelector},
    test_support::{
        board, fresh_snapshot, group, ids, named_sound, restart, sound, sounds, strings, view, App,
        Options, ScriptedRandom, SharedRandom, View,
    },
};

const G_SHUFFLE_MAIN: &str = "G-SHUFFLE-MAIN";
const G_SEQ: &str = "G-SEQ";
const G_SEQ_DELETE_B: &str = "G-SEQ-DELETE-B";
const G1: &str = "G1";
const G2: &str = "G2";
const G_EMPTY: &str = "G-EMPTY";
const G_NESTED: &str = "G-NESTED";
const G_NESTED_EMPTY: &str = "G-NESTED-EMPTY";
const G_SHUFFLE_SINGLE: &str = "G-SHUFFLE-SINGLE";
const G_SHUFFLE_PAIR: &str = "G-SHUFFLE-PAIR";
const G_RAND: &str = "G-RAND";
const G_FIRST: &str = "G-FIRST";
const G_COMB: &str = "G-COMB";
const BOARD: &str = "BOARD";
const BOARD_2: &str = "BOARD-2";

use ids::{A, B, C, D, E, S0, S1, S2, S3, S4, X, Y};

// =====================================================================================
// Helpers around a single group
// =====================================================================================

/// A selector on fixed uuids (`makeGroup`).
fn make_group(uuid: &str, mode: GroupMode, children: &[&str]) -> GroupSelector {
    GroupSelector::new(uuid, mode, &strings(children))
}

/// A source that hands out the scripted values.
fn source(random: &Arc<ScriptedRandom>) -> Box<dyn RandomSource> {
    Box::new(SharedRandom(random.clone()))
}

/// What the next launch plays, by uuid (`launch`): a sound's name equals its uuid.
fn launch(selector: &mut GroupSelector, random: &mut dyn RandomSource) -> Vec<String> {
    selector.select(random).expect("the group is not empty")
}

fn view_of(selector: &GroupSelector) -> View {
    selector.progress_view().into()
}

/// A fresh selector over the same children in the same order (`rebuildGroup`): an app restart.
fn rebuild_group(selector: &GroupSelector) -> GroupSelector {
    GroupSelector::new(selector.uuid(), selector.mode(), selector.children())
}

fn reorder(selector: &mut GroupSelector, order: &[&str], random: &mut dyn RandomSource) {
    selector.reconcile(selector.mode(), &strings(order), random);
}

/// `addChild` without an index: the child lands before the last one, like everywhere in the
/// app.
fn add_child(selector: &mut GroupSelector, child: &str, random: &mut dyn RandomSource) {
    let mut children = selector.children().to_vec();
    let index = children.len().saturating_sub(1);
    children.insert(index, child.to_owned());
    selector.reconcile(selector.mode(), &children, random);
}

fn remove_child(selector: &mut GroupSelector, child: &str, random: &mut dyn RandomSource) {
    let children: Vec<String> = selector
        .children()
        .iter()
        .filter(|entry| entry.as_str() != child)
        .cloned()
        .collect();
    selector.reconcile(selector.mode(), &children, random);
}

/// What has not played yet in the snapshot's cycle
/// (`snapshot.shuffleOrder.slice(snapshot.shuffleIndex)`).
fn remainder(snapshot: &GroupProgress) -> Vec<String> {
    snapshot.shuffle_order[snapshot.shuffle_index..].to_vec()
}

/// What a scenario records as it goes.
#[derive(Debug, Default)]
struct Outcome {
    launched: Vec<String>,
    views: Vec<View>,
    snapshots: Vec<GroupProgress>,
}

impl Outcome {
    /// `checkpoint`: captures the progress, and with `persist` round-trips it through capture
    /// and apply into a freshly built selector (an application restart). Shuffle snapshots are
    /// compared without the sequence cursor, which is meaningless for them.
    fn checkpoint(&mut self, selector: &mut GroupSelector, persist: bool) -> GroupProgress {
        let snapshot = selector.capture();
        if persist {
            let mut fresh = rebuild_group(selector);
            assert!(
                fresh.apply(&snapshot),
                "applyProgress must accept the captured snapshot"
            );
            let restored = fresh.capture();
            if selector.mode() == GroupMode::Sequence {
                assert_eq!(
                    restored, snapshot,
                    "sequence progress must survive the round trip exactly"
                );
            } else {
                assert_eq!(restored.mode, snapshot.mode);
                assert_eq!(restored.child_uuids, snapshot.child_uuids);
                assert_eq!(restored.shuffle_order, snapshot.shuffle_order);
                assert_eq!(restored.shuffle_index, snapshot.shuffle_index);
                assert_eq!(restored.last_choice_uuid, snapshot.last_choice_uuid);
            }
            *selector = fresh;
        }
        self.views.push(view_of(selector));
        self.snapshots.push(selector.capture());
        snapshot
    }
}

/// The sequence cursor of a shuffle group is meaningless (live groups keep -1, restored ones
/// re-derive it from `lastChoiceUuid`), so it is normalized away for comparisons.
fn normalize_snapshots(snapshots: Vec<GroupProgress>) -> Vec<GroupProgress> {
    snapshots
        .into_iter()
        .map(|mut snapshot| {
            if snapshot.mode != GroupMode::Sequence {
                snapshot.sequence_index = -1;
            }
            snapshot
        })
        .collect()
}

// =====================================================================================
// Section 1 of the task: the examples from roadmap section 3
// =====================================================================================

/// Shuffle example: B and D played from A B C D; permutation to D C B A keeps 2/4 with A and
/// C as the remainder; +E -> 2/5; -B -> 1/4; -C -> 1/3; A and E close the cycle.
fn run_shuffle_scenario(persist: bool) -> Outcome {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    let mut outcome = Outcome::default();
    let mut group = make_group(G_SHUFFLE_MAIN, GroupMode::Shuffle, &[A, B, C, D]);

    random.queue([0.6, 0.1, 0.1]);
    outcome.launched.extend(launch(&mut group, rng.as_mut())); // B — starts the cycle [B, D, A, C].
    outcome.checkpoint(&mut group, persist);
    outcome.launched.extend(launch(&mut group, rng.as_mut())); // D.
    outcome.checkpoint(&mut group, persist);
    assert_eq!(outcome.launched, strings(&[B, D]));
    assert_eq!(
        random.remaining(),
        0,
        "cycle formation must consume exactly 3 values"
    );

    random.forbid();
    reorder(&mut group, &[D, C, B, A], rng.as_mut());
    assert_eq!(group.children(), strings(&[D, C, B, A]));
    let snapshot = outcome.checkpoint(&mut group, persist);
    assert_eq!(
        view_of(&group),
        view(2, 4, &[B, D]),
        "permutation to D C B A keeps 2/4"
    );
    assert_eq!(
        remainder(&snapshot),
        strings(&[A, C]),
        "the remainder of the cycle stays A then C"
    );
    random.allow();

    random.queue([0.9]);
    add_child(&mut group, E, rng.as_mut());
    outcome.checkpoint(&mut group, persist);
    assert_eq!(view_of(&group), view(2, 5, &[B, D]), "adding E gives 2/5");
    assert_eq!(random.remaining(), 0);

    random.forbid();
    remove_child(&mut group, B, rng.as_mut());
    outcome.checkpoint(&mut group, persist);
    assert_eq!(
        view_of(&group),
        view(1, 4, &[D]),
        "removing the played B gives 1/4"
    );
    remove_child(&mut group, C, rng.as_mut());
    let snapshot = outcome.checkpoint(&mut group, persist);
    assert_eq!(
        view_of(&group),
        view(1, 3, &[D]),
        "removing the unplayed C gives 1/3"
    );
    assert_eq!(remainder(&snapshot), strings(&[A, E]));

    outcome.launched.extend(launch(&mut group, rng.as_mut())); // A.
    outcome.checkpoint(&mut group, persist);
    outcome.launched.extend(launch(&mut group, rng.as_mut())); // E — cycle exhausted (3/3).
    outcome.checkpoint(&mut group, persist);
    assert_eq!(
        outcome.launched,
        strings(&[B, D, A, E]),
        "A and E each play once until the cycle ends"
    );
    assert_eq!(view_of(&group), view(3, 3, &[D, A, E]));
    random.allow();

    random.queue([0.9, 0.9]);
    outcome.launched.extend(launch(&mut group, rng.as_mut())); // New cycle: D, not an immediate repeat of E.
    outcome.checkpoint(&mut group, persist);
    assert_eq!(outcome.launched.last().map(String::as_str), Some(D));
    assert_eq!(view_of(&group), view(1, 3, &[D]));
    assert_eq!(random.remaining(), 0);

    assert_eq!(outcome.launched, strings(&[B, D, A, E, D]));
    outcome
}

#[test]
fn shuffle_example_passes_in_memory() {
    run_shuffle_scenario(false);
}

#[test]
fn shuffle_example_passes_after_capture_apply_restarts() {
    run_shuffle_scenario(true);
}

#[test]
fn shuffle_example_restarts_do_not_change_the_outcome() {
    let memory = run_shuffle_scenario(false);
    let persisted = run_shuffle_scenario(true);
    assert_eq!(persisted.launched, memory.launched);
    assert_eq!(persisted.views, memory.views);
    assert_eq!(
        normalize_snapshots(persisted.snapshots),
        normalize_snapshots(memory.snapshots)
    );
}

#[test]
fn shuffle_example_full_launch_order_is_b_d_a_e_d() {
    assert_eq!(
        run_shuffle_scenario(false).launched,
        strings(&[B, D, A, E, D])
    );
}

/// Sequence example. delete_before_launch = false: B played in A B C D, permutation to C A B D
/// gives 3/4 and D is next. delete_before_launch = true: B is removed before the next launch,
/// giving 2/3 with D still next. persist = true round-trips every step like a restart.
fn run_sequence_scenario(delete_before_launch: bool, persist: bool) -> Outcome {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    let mut outcome = Outcome::default();
    let uuid = if delete_before_launch {
        G_SEQ_DELETE_B
    } else {
        G_SEQ
    };
    let mut group = make_group(uuid, GroupMode::Sequence, &[A, B, C, D]);

    random.forbid();
    outcome.launched.extend(launch(&mut group, rng.as_mut())); // A.
    outcome.checkpoint(&mut group, persist);
    outcome.launched.extend(launch(&mut group, rng.as_mut())); // B.
    outcome.checkpoint(&mut group, persist);
    assert_eq!(
        outcome.launched,
        strings(&[A, B]),
        "B was played in A B C D"
    );
    assert_eq!(view_of(&group), view(2, 4, &[]));

    reorder(&mut group, &[C, A, B, D], rng.as_mut());
    assert_eq!(group.children(), strings(&[C, A, B, D]));
    let after_reorder = outcome.checkpoint(&mut group, persist);
    assert_eq!(
        view_of(&group),
        view(3, 4, &[]),
        "permutation to C A B D gives 3/4"
    );
    assert_eq!(after_reorder.last_choice_uuid.as_deref(), Some(B));

    if delete_before_launch {
        remove_child(&mut group, B, rng.as_mut());
        let after_remove = outcome.checkpoint(&mut group, persist);
        assert_eq!(
            view_of(&group),
            view(2, 3, &[]),
            "deleting B before the launch gives 2/3"
        );
        assert_eq!(after_remove.last_choice_uuid, None);
        assert_eq!(
            after_remove.sequence_index, 1,
            "cursor parked in front of D"
        );
    }

    outcome.launched.extend(launch(&mut group, rng.as_mut())); // D in both branches.
    outcome.checkpoint(&mut group, persist);
    assert_eq!(
        outcome.launched.last().map(String::as_str),
        Some(D),
        "the next one to play is D"
    );

    if !delete_before_launch {
        outcome.launched.extend(launch(&mut group, rng.as_mut())); // C — wraps around in the new order.
        outcome.checkpoint(&mut group, persist);
        assert_eq!(outcome.launched.last().map(String::as_str), Some(C));
    }
    random.allow();

    outcome
}

#[test]
fn sequence_example_passes_in_memory() {
    run_sequence_scenario(false, false);
}

#[test]
fn sequence_example_passes_after_capture_apply_restarts() {
    run_sequence_scenario(false, true);
}

#[test]
fn sequence_example_restarts_do_not_change_the_outcome() {
    let memory = run_sequence_scenario(false, false);
    let persisted = run_sequence_scenario(false, true);
    assert_eq!(persisted.launched, memory.launched);
    assert_eq!(persisted.views, memory.views);
    assert_eq!(persisted.snapshots, memory.snapshots);
}

#[test]
fn sequence_delete_b_branch_passes_in_memory() {
    run_sequence_scenario(true, false);
}

#[test]
fn sequence_delete_b_branch_passes_after_capture_apply_restarts() {
    run_sequence_scenario(true, true);
}

#[test]
fn sequence_delete_b_branch_restarts_do_not_change_the_outcome() {
    let memory = run_sequence_scenario(true, false);
    let persisted = run_sequence_scenario(true, true);
    assert_eq!(persisted.launched, memory.launched);
    assert_eq!(persisted.views, memory.views);
    assert_eq!(persisted.snapshots, memory.snapshots);
}

#[test]
fn sequence_example_launch_order_is_a_b_d_c() {
    assert_eq!(
        run_sequence_scenario(false, false).launched,
        strings(&[A, B, D, C])
    );
}

#[test]
fn sequence_delete_b_branch_launch_order_is_a_b_d() {
    assert_eq!(
        run_sequence_scenario(true, false).launched,
        strings(&[A, B, D])
    );
}

// =====================================================================================
// Shuffle for groups of 0, 1 and 2 sounds, cycle transitions
// =====================================================================================

#[test]
fn shuffle_of_an_empty_group_is_0_of_0_and_launching_fails_without_touching_progress() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    random.forbid();
    let mut group = make_group(G_EMPTY, GroupMode::Shuffle, &[]);
    let version = group.progress_version();
    assert_eq!(view_of(&group), view(0, 0, &[]));
    assert_eq!(
        group.select(rng.as_mut()),
        Err(EmptyGroup),
        "The group is empty."
    );
    assert_eq!(group.progress_version(), version);
    assert_eq!(group.capture(), fresh_snapshot(GroupMode::Shuffle, &[]));
    random.allow();
}

#[test]
fn shuffle_of_a_single_sound_group_replays_the_only_sound_across_cycles() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    random.forbid();
    let mut group = make_group(G_SHUFFLE_SINGLE, GroupMode::Shuffle, &[A]);
    assert_eq!(launch(&mut group, rng.as_mut()), strings(&[A]));
    assert_eq!(view_of(&group), view(1, 1, &[A]));
    assert_eq!(launch(&mut group, rng.as_mut()), strings(&[A])); // N=1: the anti-repeat rule does not apply.
    assert_eq!(view_of(&group), view(1, 1, &[A]));
    random.allow();
}

#[test]
fn shuffle_of_a_two_sound_group_never_repeats_the_last_sound_immediately() {
    // r >= 0.5 keeps the pair in place in Fisher-Yates (j = 1), r < 0.5 reverses it.
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    random.queue([0.9, 0.0, 0.9]);
    let mut group = make_group(G_SHUFFLE_PAIR, GroupMode::Shuffle, &[A, B]);
    let mut launched = launch(&mut group, rng.as_mut()); // First cycle [A, B] -> A.
    launched.extend(launch(&mut group, rng.as_mut())); // B — cycle exhausted.
    assert_eq!(launched, strings(&[A, B]));
    // Fisher-Yates with r = 0.0 yields [B, A]; the anti-repeat swap turns it back into [A, B].
    launched.extend(launch(&mut group, rng.as_mut()));
    assert_eq!(
        launched[2], A,
        "the new cycle must not start with the last sound B"
    );
    launched.extend(launch(&mut group, rng.as_mut()));
    assert_eq!(launched, strings(&[A, B, A, B]));
    assert_eq!(random.remaining(), 0);
}

// =====================================================================================
// All five modes
// =====================================================================================

#[test]
fn mode_first_always_plays_the_first_child() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    random.forbid();
    let mut group = make_group(G_FIRST, GroupMode::First, &[A, B, C]);
    assert_eq!(launch(&mut group, rng.as_mut()), strings(&[A]));
    assert_eq!(launch(&mut group, rng.as_mut()), strings(&[A]));
    assert_eq!(group.capture().last_choice_uuid.as_deref(), Some(A));
    assert_eq!(view_of(&group), view(0, 3, &[]));
    random.allow();
}

#[test]
fn mode_random_follows_the_seeded_queue() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    random.queue([0.55, 0.0]);
    let mut group = make_group(G_RAND, GroupMode::Random, &[A, B, C, D]);
    assert_eq!(launch(&mut group, rng.as_mut()), strings(&[C])); // floor(0.55 * 4) = 2.
    assert_eq!(launch(&mut group, rng.as_mut()), strings(&[A]));
    assert_eq!(group.capture().last_choice_uuid.as_deref(), Some(A));
    assert_eq!(view_of(&group), view(0, 4, &[]));
    assert_eq!(random.remaining(), 0);
}

#[test]
fn mode_sequence_walks_children_in_order_and_wraps_around() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    random.forbid();
    let mut group = make_group("G-SEQ-MINI", GroupMode::Sequence, &[A, B, C]);
    let mut launched = Vec::new();
    for _ in 0..4 {
        launched.extend(launch(&mut group, rng.as_mut()));
    }
    assert_eq!(launched, strings(&[A, B, C, A]));
    assert_eq!(view_of(&group), view(1, 3, &[]));
    random.allow();
}

#[test]
fn mode_shuffle_plays_every_child_exactly_once_per_cycle() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    random.queue([0.1, 0.1]);
    let mut group = make_group("G-SHUF-MINI", GroupMode::Shuffle, &[A, B, C]); // Cycle [B, C, A].
    let mut launched = launch(&mut group, rng.as_mut());
    assert_eq!(view_of(&group), view(1, 3, &[B]));
    launched.extend(launch(&mut group, rng.as_mut()));
    assert_eq!(view_of(&group), view(2, 3, &[B, C]));
    launched.extend(launch(&mut group, rng.as_mut()));
    assert_eq!(launched, strings(&[B, C, A]));
    assert_eq!(view_of(&group), view(3, 3, &[B, C, A]));
    assert_eq!(random.remaining(), 0);
}

#[test]
fn mode_combine_plays_all_children_at_once_without_consuming_a_choice() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    random.forbid();
    let mut group = make_group(G_COMB, GroupMode::Combine, &[A, B, C]);
    let version = group.progress_version();
    assert_eq!(launch(&mut group, rng.as_mut()), strings(&[A, B, C]));
    assert_eq!(group.capture().last_choice_uuid, None);
    assert_eq!(group.progress_version(), version);
    assert_eq!(view_of(&group), view(0, 3, &[]));
    random.allow();
}

// =====================================================================================
// resetProgress isolation
// =====================================================================================

#[test]
fn reset_progress_clears_one_group_and_does_not_touch_another() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    random.queue([0.6, 0.1, 0.1]);
    let mut g1 = make_group("G-RESET-1", GroupMode::Shuffle, &[A, B, C, D]);
    launch(&mut g1, rng.as_mut()); // B.
    launch(&mut g1, rng.as_mut()); // D — 2/4.
    assert_eq!(view_of(&g1), view(2, 4, &[B, D]));
    assert_eq!(random.remaining(), 0);

    random.forbid();
    let mut g2 = make_group("G-RESET-2", GroupMode::Sequence, &[X, Y]);
    launch(&mut g2, rng.as_mut()); // X — 1/2.
    let g2_snapshot = g2.capture();

    g1.reset();
    assert_eq!(view_of(&g1), view(0, 4, &[]));
    assert_eq!(
        g1.capture(),
        fresh_snapshot(GroupMode::Shuffle, &[A, B, C, D])
    );
    assert_eq!(
        view_of(&g2),
        view(1, 2, &[]),
        "the other group keeps its progress"
    );
    assert_eq!(g2.capture(), g2_snapshot);

    random.allow();
    random.queue([0.9, 0.9, 0.9]);
    assert_eq!(launch(&mut g1, rng.as_mut()), strings(&[A])); // Fresh cycle in the untouched order.
    assert_eq!(random.remaining(), 0);
}

// =====================================================================================
// applyProgress validation
// =====================================================================================

#[test]
fn apply_progress_accepts_the_same_uuid_set_in_another_order_and_rebuilds_the_cycle() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    random.queue([0.6, 0.1, 0.1]);
    let mut source_group = make_group(G_SHUFFLE_MAIN, GroupMode::Shuffle, &[A, B, C, D]);
    launch(&mut source_group, rng.as_mut()); // B.
    launch(&mut source_group, rng.as_mut()); // D.
    let snapshot = source_group.capture();
    assert_eq!(random.remaining(), 0);

    let mut target = make_group("G-APPLY-REORDER", GroupMode::Shuffle, &[D, C, B, A]);
    random.forbid();
    assert!(target.apply(&snapshot));
    assert_eq!(view_of(&target), view(2, 4, &[B, D]));
    assert_eq!(remainder(&target.capture()), strings(&[A, C]));
    assert_eq!(target.capture().last_choice_uuid.as_deref(), Some(D));
    assert_eq!(
        launch(&mut target, rng.as_mut()),
        strings(&[A]),
        "the restored cycle continues with A"
    );
    random.allow();
}

#[test]
fn apply_progress_accepts_a_cycle_that_has_not_started_yet() {
    let random = ScriptedRandom::new();
    random.forbid();
    let mut group = make_group("G-APPLY-FRESH", GroupMode::Shuffle, &[A, B, C, D]);
    assert!(group.apply(&fresh_snapshot(GroupMode::Shuffle, &[A, B, C, D])));
    assert_eq!(view_of(&group), view(0, 4, &[]));
    random.allow();
}

/// `rejectionCheck`: the damaged snapshot is rejected, and the group is back in its fresh
/// state.
fn rejection_check(overrides: impl FnOnce(GroupProgress) -> GroupProgress) {
    let random = ScriptedRandom::new();
    random.forbid();
    let mut group = make_group("G-APPLY-BAD", GroupMode::Shuffle, &[A, B, C, D]);
    let before = group.capture();
    let version = group.progress_version();
    assert!(
        !group.apply(&overrides(group.capture())),
        "the damaged snapshot must be rejected"
    );
    assert_eq!(
        group.capture(),
        before,
        "a rejection must reset the group to the fresh state"
    );
    assert_eq!(
        group.progress_version(),
        version + 1,
        "a rejection counts as a state change"
    );
    assert_eq!(view_of(&group), view(0, 4, &[]));
    random.allow();
}

#[test]
fn apply_progress_rejects_a_changed_mode() {
    rejection_check(|mut progress| {
        progress.mode = GroupMode::Random;
        progress
    });
}

#[test]
fn apply_progress_rejects_a_changed_composition() {
    rejection_check(|mut progress| {
        progress.child_uuids = strings(&[A, B, C]);
        progress
    });
}

#[test]
fn apply_progress_rejects_duplicated_uuids_in_the_cycle() {
    rejection_check(|mut progress| {
        progress.shuffle_order = strings(&[A, B, C, C]);
        progress.shuffle_index = 4;
        progress
    });
}

#[test]
fn apply_progress_rejects_foreign_uuids_in_the_cycle() {
    rejection_check(|mut progress| {
        progress.shuffle_order = strings(&[B, D, A, "FOREIGN"]);
        progress.shuffle_index = 2;
        progress
    });
}

#[test]
fn apply_progress_rejects_a_shuffle_index_beyond_the_queue() {
    rejection_check(|mut progress| {
        progress.shuffle_order = strings(&[B, D, A, C]);
        progress.shuffle_index = 5;
        progress
    });
}

#[test]
fn apply_progress_rejects_an_out_of_range_sequence_cursor() {
    rejection_check(|mut progress| {
        progress.sequence_index = 4;
        progress
    });
}

#[test]
fn apply_progress_rejects_a_negative_sequence_cursor() {
    rejection_check(|mut progress| {
        progress.sequence_index = -2;
        progress
    });
}

/// A negative shuffle index and a non-integer cursor cannot even be read: the numbers of the
/// file have to be whole, and an entry without them is dropped before any group sees it. The
/// group then starts fresh, which is what a rejection amounts to.
#[test]
fn unreadable_positions_of_the_saved_state_are_dropped_from_it() {
    let saved = |sequence_index: serde_json::Value, shuffle_index: serde_json::Value| {
        serde_json::from_value::<ms_core::models::PlaybackStateData>(serde_json::json!({
            "groups": {
                "G-APPLY-BAD": {
                    "mode": "shuffle",
                    "childUuids": [A, B, C, D],
                    "sequenceIndex": sequence_index,
                    "shuffleOrder": [],
                    "shuffleIndex": shuffle_index,
                    "lastChoiceUuid": null
                }
            }
        }))
        .unwrap()
    };

    // `applyProgress: rejects a negative shuffle index` (shuffleIndex: -1), and
    // `applyProgress: rejects a non-integer sequence cursor` (sequenceIndex: 2.5): neither
    // reaches a group.
    for state in [
        saved(serde_json::json!(-1), serde_json::json!(-1)),
        saved(serde_json::json!(2.5), serde_json::json!(0)),
        saved(serde_json::json!(-1), serde_json::json!(1.5)),
        saved(serde_json::json!("1"), serde_json::json!(0)),
    ] {
        assert_eq!(
            state,
            ms_core::models::PlaybackStateData::default(),
            "the entry is dropped"
        );
    }

    // What survives is what a group can work with.
    let state = saved(serde_json::json!(2), serde_json::json!(4));
    assert_eq!(state.groups.len(), 1);
    assert_eq!(state.groups["G-APPLY-BAD"].sequence_index, 2);
    assert_eq!(state.groups["G-APPLY-BAD"].shuffle_index, 4);
}

// =====================================================================================
// AudioManager
// =====================================================================================

/// `makeAudioEnv`: one soundboard with the children, and the engine on it with Overlap on.
fn audio_env(children: Vec<PlayableNode>, random: &Arc<ScriptedRandom>) -> App {
    App::start(
        vec![board(BOARD_2, children)],
        random.clone(),
        Options::default(),
    )
}

#[test]
fn launching_an_empty_group_is_a_no_op_for_audio_and_progress() {
    let random = ScriptedRandom::new();
    let empty_group = group(G_EMPTY, GroupMode::Shuffle, Vec::new());
    let nested_empty = group(
        G_NESTED,
        GroupMode::Shuffle,
        vec![group(G_NESTED_EMPTY, GroupMode::Shuffle, Vec::new())],
    );
    let mut app = audio_env(vec![sound(S0), empty_group, nested_empty], &random);

    app.play(S0); // Active audio that must survive the empty-group launches.
    assert_eq!(app.playing_instances(), strings(&[S0]));

    for group_uuid in [G_EMPTY, G_NESTED] {
        let before = app.progress_of(group_uuid);
        let version = app.progress_version_of(group_uuid);
        let mark = app.mark();
        app.play(group_uuid);
        assert_eq!(
            app.events_since(mark),
            vec![AppEvent::PlayError("The group is empty.".to_owned())],
            "only a soft error event is sent"
        );
        assert_eq!(
            app.playing_instances(),
            strings(&[S0]),
            "the active sound must keep playing"
        );
        assert_eq!(
            app.progress_of(group_uuid),
            before,
            "the progress must stay untouched"
        );
        assert_eq!(app.progress_version_of(group_uuid), version);
    }
    assert_eq!(app.captures(), Vec::<String>::new());

    app.stop_all();
    assert_eq!(app.playing_instances(), Vec::<String>::new());
}

#[test]
fn start_failed_rolls_the_consumed_variant_back_when_the_version_is_unchanged() {
    let random = ScriptedRandom::new();
    let mut app = audio_env(
        vec![group(G_SEQ, GroupMode::Sequence, sounds(&[S1, S2, S3]))],
        &random,
    );

    app.play(G_SEQ); // S1.
    app.started(&app.launch_id_of(S1));
    let snapshot_after_first = app.progress_of(G_SEQ); // The state play #2 will roll back to.
    app.play(G_SEQ); // S2.
    assert_eq!(app.last_launched_uuids(), strings(&[S2]));
    assert_eq!(
        snapshot_after_first,
        GroupProgress {
            mode: GroupMode::Sequence,
            child_uuids: strings(&[S1, S2, S3]),
            sequence_index: 0,
            shuffle_order: Vec::new(),
            shuffle_index: 0,
            last_choice_uuid: Some(S1.to_owned()),
        }
    );
    let version_before_failure = app.progress_version_of(G_SEQ);

    let mark = app.mark();
    app.failed(&app.launch_id_of(S2));

    assert_eq!(
        app.progress_of(G_SEQ),
        snapshot_after_first,
        "the progress must be rolled back"
    );
    assert_eq!(app.progress_version_of(G_SEQ), version_before_failure + 1);
    assert_eq!(
        app.captures(),
        strings(&[G_SEQ]),
        "the rolled-back snapshot is captured for persistence"
    );
    assert_eq!(
        app.engine.playback_state().groups[G_SEQ],
        snapshot_after_first,
        "what is captured is the group's rolled-back progress"
    );
    let events = app.events_since(mark);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AppEvent::GroupProgressChanged(_))),
        "the renderer learns about the rollback"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AppEvent::Stop(uuid) if uuid.0 == S2)),
        "the failed sound is reported as stopped"
    );
    assert_eq!(
        app.playing_instances(),
        strings(&[S1]),
        "only the failed sound stops"
    );

    app.play(G_SEQ);
    assert_eq!(
        app.last_launched_uuids(),
        strings(&[S2]),
        "the failed variant is not consumed and plays again"
    );
}

#[test]
fn start_failed_keeps_newer_progress_when_the_version_has_changed() {
    let random = ScriptedRandom::new();
    let mut app = audio_env(
        vec![group(
            G_SEQ_DELETE_B,
            GroupMode::Sequence,
            sounds(&[S1, S2, S3]),
        )],
        &random,
    );

    app.play(G_SEQ_DELETE_B); // S1.
    app.play(G_SEQ_DELETE_B); // S2 — a pending launch with a stale snapshot.
    let version_after_play = app.progress_version_of(G_SEQ_DELETE_B);
    app.reset_progress(G_SEQ_DELETE_B); // A newer change: bumps the version.
    let version_after_reset = app.progress_version_of(G_SEQ_DELETE_B);
    let snapshot_after_reset = app.progress_of(G_SEQ_DELETE_B);
    // The reset itself is what `resetGroupProgress` captures; nothing may come after it.
    let captures_after_reset = app.captures().len();

    let mark = app.mark();
    app.failed(&app.launch_id_of(S2));

    assert_ne!(version_after_reset, version_after_play);
    assert_eq!(
        app.progress_version_of(G_SEQ_DELETE_B),
        version_after_reset,
        "the version must stay untouched"
    );
    assert_eq!(
        app.progress_of(G_SEQ_DELETE_B),
        snapshot_after_reset,
        "the stale snapshot must not overwrite the reset"
    );
    assert_eq!(
        app.captures().len(),
        captures_after_reset,
        "a skipped rollback must not capture the stale snapshot"
    );
    assert_eq!(
        app.engine.playback_state().groups[G_SEQ_DELETE_B],
        snapshot_after_reset,
        "the persisted progress is the reset"
    );
    let events = app.events_since(mark);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AppEvent::GroupProgressChanged(_))),
        "no rollback notification is sent"
    );
    assert_eq!(
        app.playing_instances(),
        strings(&[S1]),
        "the failed sound instance is still removed"
    );
}

#[test]
fn stopping_a_launched_sound_commits_the_group_progress() {
    let random = ScriptedRandom::new();
    let mut app = audio_env(
        vec![group("G-COMMIT", GroupMode::Sequence, sounds(&[S1, S2]))],
        &random,
    );

    app.play("G-COMMIT"); // S1, cursor at 0.
    assert_eq!(app.captures(), Vec::<String>::new());
    let instance = app.launch_id_of(S1);
    app.ended(&instance);
    assert_eq!(
        app.captures(),
        strings(&["G-COMMIT"]),
        "the settled launch commits its progress"
    );
    assert_eq!(app.playing_instances(), Vec::<String>::new());
}

// =====================================================================================
// startFailed vs. reorders and composition changes (review 003, P1 #2)
// =====================================================================================

#[test]
fn reorders_and_composition_edits_do_not_bump_the_run_generation() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    random.queue([0.6, 0.1, 0.1, 0.0]);
    let mut shuffle = make_group("G-RUN-SHUF", GroupMode::Shuffle, &[A, B, C, D]);
    launch(&mut shuffle, rng.as_mut()); // Consumption bumps the run generation once.
    assert_eq!(shuffle.run_version(), 1);
    reorder(&mut shuffle, &[D, C, B, A], rng.as_mut());
    add_child(&mut shuffle, E, rng.as_mut());
    remove_child(&mut shuffle, A, rng.as_mut());
    // `sortChildren()`: the children by name, which is their uuid here.
    let mut sorted = shuffle.children().to_vec();
    sorted.sort();
    shuffle.reconcile(GroupMode::Shuffle, &sorted, rng.as_mut());
    assert_eq!(
        shuffle.run_version(),
        1,
        "composition and order changes must keep the run generation"
    );
    assert!(
        shuffle.progress_version() > 1,
        "but they do bump the progress version"
    );
    assert_eq!(random.remaining(), 0);

    random.forbid();
    let mut seq = make_group("G-RUN-SEQ", GroupMode::Sequence, &[X, Y]);
    launch(&mut seq, rng.as_mut());
    seq.reset();
    assert_eq!(
        seq.run_version(),
        2,
        "a consumption and a reset each bump the run generation"
    );
    random.allow();
}

#[test]
fn start_failed_a_reorder_between_play_and_failure_does_not_consume_the_variant_sequence() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    let uuid = "G-REORD-SEQ";
    let mut app = audio_env(
        vec![group(uuid, GroupMode::Sequence, sounds(&[S1, S2, S3]))],
        &random,
    );

    app.play(uuid); // S1 is consumed and fails to start.
    assert_eq!(app.last_launched_uuids(), strings(&[S1]));
    let run_version_after_play = app.run_version_of(uuid);

    // The user drags S3 to the front while the failed start is still pending.
    app.reorder(uuid, &[S3, S1, S2]);
    assert_eq!(
        app.run_version_of(uuid),
        run_version_after_play,
        "a reorder must keep the rollback applicable"
    );

    let mark = app.mark();
    let captures_after_move = app.captures().len();
    app.failed(&app.launch_id_of(S1));

    assert_eq!(app.children_of(uuid), strings(&[S3, S1, S2]));
    assert_eq!(
        app.progress_of(uuid),
        GroupProgress {
            mode: GroupMode::Sequence,
            child_uuids: strings(&[S3, S1, S2]),
            sequence_index: -1,
            shuffle_order: Vec::new(),
            shuffle_index: 0,
            last_choice_uuid: None,
        },
        "the failed choice must be un-consumed in the new order"
    );
    assert_eq!(app.view_of(uuid), view(0, 3, &[]));
    assert_eq!(app.run_version_of(uuid), run_version_after_play);
    assert_eq!(
        app.captures().len(),
        captures_after_move + 1,
        "the rolled-back state overrides the advanced cursor copyOrMove persisted"
    );
    assert_eq!(
        app.engine.playback_state().groups[uuid],
        app.progress_of(uuid),
        "what is persisted is the rolled-back state"
    );
    assert!(
        app.events_since(mark)
            .iter()
            .any(|event| matches!(event, AppEvent::GroupProgressChanged(_))),
        "the renderer learns about the rollback"
    );

    let rolled_back_snapshot = app.progress_of(uuid);
    app.play(uuid);
    assert_eq!(
        app.last_launched_uuids(),
        strings(&[S3]),
        "the next one to play is C (here S3)"
    );

    // After loading the persisted rolled-back state the same next choice follows.
    let mut restored = make_group(uuid, GroupMode::Sequence, &[S3, S1, S2]);
    random.forbid();
    assert!(restored.apply(&rolled_back_snapshot));
    assert_eq!(view_of(&restored), view(0, 3, &[]));
    assert_eq!(launch(&mut restored, rng.as_mut()), strings(&[S3]));
    random.allow();
}

#[test]
fn start_failed_a_composition_change_reconciles_instead_of_resetting_sequence() {
    let random = ScriptedRandom::new();
    let uuid = "G-ADD-SEQ";
    let mut app = audio_env(
        vec![group(uuid, GroupMode::Sequence, sounds(&[S1, S2, S3]))],
        &random,
    );

    app.play(uuid); // S1 consumed, pending failure.
    random.forbid();
    app.add_child(uuid, sound("S4")); // Composition change while pending.
    random.allow();
    app.failed(&app.launch_id_of(S1));

    // The snapshot no longer fits, so only the failed choice is taken back; the added S4
    // (inserted before the last child, like everywhere in the app) keeps its place.
    assert_eq!(app.children_of(uuid), strings(&[S1, S2, "S4", S3]));
    assert_eq!(
        app.progress_of(uuid),
        GroupProgress {
            mode: GroupMode::Sequence,
            child_uuids: strings(&[S1, S2, "S4", S3]),
            sequence_index: -1,
            shuffle_order: Vec::new(),
            shuffle_index: 0,
            last_choice_uuid: None,
        }
    );
    assert_eq!(app.view_of(uuid), view(0, 4, &[]));
    // The edit captured the advanced cursor, as `copyOrMove` does; the rollback overrides it.
    assert_eq!(
        app.captures(),
        strings(&[uuid, uuid]),
        "the reconciled state is captured for persistence"
    );
    assert_eq!(
        app.engine.playback_state().groups[uuid],
        app.progress_of(uuid),
        "what is persisted is the reconciled state"
    );
    app.play(uuid);
    assert_eq!(
        app.last_launched_uuids(),
        strings(&[S1]),
        "the failed choice is available again"
    );
}

#[test]
fn start_failed_removing_the_failed_child_keeps_the_earlier_progress_sequence() {
    let random = ScriptedRandom::new();
    let uuid = "G-DEL-SEQ";
    let mut app = audio_env(
        vec![group(uuid, GroupMode::Sequence, sounds(&[S1, S2, S3]))],
        &random,
    );

    app.play(uuid); // S1 plays fine.
    app.play(uuid); // S2 is consumed and fails to start.
    assert_eq!(app.last_launched_uuids(), strings(&[S2]));

    app.remove_child(uuid, S2); // Deleted while the failure is pending.
    app.failed(&app.launch_id_of(S2));

    // S1 stays anchored as the last played child; the next launch continues with S3.
    assert_eq!(app.children_of(uuid), strings(&[S1, S3]));
    assert_eq!(
        app.progress_of(uuid),
        GroupProgress {
            mode: GroupMode::Sequence,
            child_uuids: strings(&[S1, S3]),
            sequence_index: 0,
            shuffle_order: Vec::new(),
            shuffle_index: 0,
            last_choice_uuid: Some(S1.to_owned()),
        }
    );
    assert_eq!(app.view_of(uuid), view(1, 2, &[]));
    app.play(uuid);
    assert_eq!(app.last_launched_uuids(), strings(&[S3]));
}

#[test]
fn start_failed_a_reorder_keeps_played_uuids_and_re_offers_the_failed_choice_shuffle() {
    let random = ScriptedRandom::new();
    let mut rng = source(&random);
    let uuid = "G-REORD-SHUF";
    let mut app = audio_env(
        vec![group(uuid, GroupMode::Shuffle, sounds(&[S1, S2, S3, S4]))],
        &random,
    );

    random.queue([0.6, 0.1, 0.1]);
    app.play(uuid); // S2 — starts the cycle [S2, S4, S1, S3].
    app.started(&app.launch_id_of(S2));
    assert_eq!(app.last_launched_uuids(), strings(&[S2]));
    app.play(uuid); // S4 — consumed and fails to start.
    assert_eq!(app.last_launched_uuids(), strings(&[S4]));
    assert_eq!(random.remaining(), 0);
    assert_eq!(app.view_of(uuid), view(2, 4, &[S2, S4]));

    // Drag while the failure is pending: reorder plus the immediate persistence of copyOrMove.
    app.reorder(uuid, &[S4, S3, S2, S1]);
    let captures_after_move = app.captures().len();

    app.failed(&app.launch_id_of(S4));

    // Rolled back by uuid: S2 stays played, S4 is back in the remainder of the cycle.
    assert_eq!(app.view_of(uuid), view(1, 4, &[S2]));
    let snapshot = app.progress_of(uuid);
    assert_eq!(remainder(&snapshot), strings(&[S4, S1, S3]));
    assert_eq!(snapshot.last_choice_uuid.as_deref(), Some(S2));
    assert_eq!(app.captures().len(), captures_after_move + 1);
    assert_eq!(
        app.playing_instances(),
        strings(&[S2]),
        "only the failed sound stops"
    );

    // After loading the persisted rolled-back state the failed choice plays again.
    let mut restored = GroupSelector::new(uuid, GroupMode::Shuffle, &strings(&[S4, S3, S2, S1]));
    random.forbid();
    assert!(restored.apply(&snapshot));
    assert_eq!(view_of(&restored), view(1, 4, &[S2]));
    assert_eq!(
        launch(&mut restored, rng.as_mut()),
        strings(&[S4]),
        "the failed choice is available again"
    );
    random.allow();
}

#[test]
fn start_failed_a_composition_change_reconciles_the_played_list_shuffle() {
    let random = ScriptedRandom::new();
    let uuid = "G-ADD-SHUF";
    let mut app = audio_env(
        vec![group(uuid, GroupMode::Shuffle, sounds(&[S1, S2, S3, S4]))],
        &random,
    );

    random.queue([0.6, 0.1, 0.1]);
    app.play(uuid); // S2 — cycle [S2, S4, S1, S3].
    app.play(uuid); // S4 — consumed, pending failure. 2/4.
    assert_eq!(random.remaining(), 0);
    random.queue([0.0]);
    app.add_child(uuid, sound("S5")); // Inserted into the remainder at position 2.
    assert_eq!(random.remaining(), 0);
    app.failed(&app.launch_id_of(S4));

    assert_eq!(
        app.view_of(uuid),
        view(1, 5, &[S2]),
        "S4 is un-consumed, the added S5 keeps its place in the remainder"
    );
    let snapshot = app.progress_of(uuid);
    assert_eq!(snapshot.shuffle_order, strings(&[S2, S4, "S5", S1, S3]));
    assert_eq!(snapshot.last_choice_uuid.as_deref(), Some(S2));
    random.forbid();
    app.play(uuid);
    random.allow();
    assert_eq!(
        app.last_launched_uuids(),
        strings(&[S4]),
        "the failed choice is available again"
    );
}

#[test]
fn a_newer_launch_keeps_an_older_failed_sound_rollback_skipped() {
    let random = ScriptedRandom::new();
    let uuid = "G-STALE";
    let mut app = audio_env(
        vec![group(uuid, GroupMode::Sequence, sounds(&[S1, S2, S3]))],
        &random,
    );

    app.play(uuid); // S1 — older pending launch.
    let older_launch_id = app.launch_id_of(S1);
    app.play(uuid); // S2 — a newer launch consumes the variant again.
    let snapshot = app.progress_of(uuid);
    let run_version = app.run_version_of(uuid);

    let mark = app.mark();
    app.failed(&older_launch_id); // The stale answer about the older launch must not roll back.

    assert_eq!(app.run_version_of(uuid), run_version);
    assert_eq!(
        app.progress_of(uuid),
        snapshot,
        "the newer consumption stays in place"
    );
    assert_eq!(
        app.captures(),
        Vec::<String>::new(),
        "a skipped rollback must not capture"
    );
    let events = app.events_since(mark);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AppEvent::GroupProgressChanged(_))),
        "no rollback notification is sent"
    );
    assert_eq!(
        app.playing_instances(),
        strings(&[S2]),
        "the failed sound's instance is still removed"
    );
}

// =====================================================================================
// Soundboard.sortChildren
// =====================================================================================

/// Of `Soundboard.sortChildren: sorts only root sounds, groups keep their places and content`,
/// what concerns the playback engine: a group whose own children did not change keeps its
/// progress, version included, when the soundboard sorts its root. The sorted order itself is
/// what the fork's check asserts, spelled out here.
#[test]
fn sorting_the_root_sounds_keeps_the_group_progress() {
    let random = ScriptedRandom::new();
    random.queue([0.9]);
    let g1 = group(
        G1,
        GroupMode::Shuffle,
        vec![named_sound("Z1", "zeta"), named_sound("Z2", "alpha")],
    );
    let g2 = group(G2, GroupMode::Random, vec![named_sound("M1", "m")]);
    let mut app = App::start(
        vec![board(
            BOARD,
            vec![
                g1,
                named_sound("C1", "c"),
                g2,
                named_sound("A1", "a"),
                named_sound("B1", "b"),
            ],
        )],
        random.clone(),
        Options::default(),
    );
    app.play(G1); // zeta — a started cycle [zeta, alpha], 1/2.
    assert_eq!(app.view_of(G1), view(1, 2, &["Z1"]));
    let g1_version = app.progress_version_of(G1);

    // Groups stay on their indices, sounds fill the remaining slots sorted.
    app.reorder_root(&[G1, "A1", G2, "B1", "C1"]);

    assert_eq!(
        app.root_uuids(),
        strings(&[G1, "A1", G2, "B1", "C1"]),
        "groups stay on their indices, sounds fill the remaining slots sorted"
    );
    assert_eq!(
        app.children_of(G1),
        strings(&["Z1", "Z2"]),
        "the group content stays untouched"
    );
    assert_eq!(
        app.view_of(G1),
        view(1, 2, &["Z1"]),
        "the group progress stays untouched"
    );
    assert_eq!(app.progress_version_of(G1), g1_version);

    // Idempotent.
    app.reorder_root(&[G1, "A1", G2, "B1", "C1"]);
    assert_eq!(app.root_uuids(), strings(&[G1, "A1", G2, "B1", "C1"]));
    assert_eq!(app.progress_version_of(G1), g1_version);
    assert_eq!(random.remaining(), 0);
}

/// A restart finds the soundboard in the order it was left in (`Soundboard.convert` of the
/// saved board), the group continuing its cycle.
#[test]
fn a_restart_finds_the_sorted_board_and_the_group_continues_its_cycle() {
    let random = ScriptedRandom::new();
    random.queue([0.9]);
    let g1 = group(
        G1,
        GroupMode::Shuffle,
        vec![named_sound("Z1", "zeta"), named_sound("Z2", "alpha")],
    );
    let mut app = App::start(
        vec![board(
            BOARD,
            vec![g1, named_sound("C1", "c"), named_sound("A1", "a")],
        )],
        random.clone(),
        Options::default(),
    );
    app.play_started(G1);
    app.reorder_root(&[G1, "A1", "C1"]);
    let mut second = restart(&mut app);

    assert_eq!(second.root_uuids(), strings(&[G1, "A1", "C1"]));
    assert_eq!(second.view_of(G1), view(1, 2, &["Z1"]));
    random.forbid();
    second.play(G1); // The restored cycle continues: no new shuffle is formed.
    random.allow();
    assert_eq!(second.last_launched_uuids(), strings(&["Z2"]));
}
