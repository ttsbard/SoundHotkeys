//! The checks of `tests/playbackLaunch.test.js` (the review of the 2.0.0 alpha, items 5, 6
//! and 7, and of the releases after it), ported one by one:
//!
//! ```text
//! 5. A launch that is still playing at the exit has consumed its variant: it is committed
//!    before the state is flushed. A start that failed does not consume it.
//! 6. Copies of one sound playing at the same time (directly and through a group, with
//!    Overlap) are told apart by instance id: a report of one copy never touches the other.
//! 7. Every group that chose a sound for a launch, nested ones included, gets its indicator
//!    update, its persisted progress and its rollback.
//! ```
//!
//! A restart boots a new application on what the quit left in `PlaybackState.json`
//! (`quit_and_restart`), and the audio engine is replayed by hand (`App::started`,
//! `App::ended`, `App::failed`), each addressed by the instance id of the launched copy it
//! belongs to.

use std::sync::Arc;

use ms_core::{
    models::{GroupBusyPolicy, GroupMode, GroupProgress, PlayableNode},
    playback::InstanceId,
    ports::AppEvent,
};

use crate::test_support::{
    board, group, ids, policy_group, quit_and_restart, sound, sounds, strings, view, App, Options,
    ScriptedRandom, View,
};

const BOARD_EXIT: &str = "BOARD-EXIT";
const BOARD_COPIES: &str = "BOARD-COPIES";
const BOARD_NESTED: &str = "BOARD-NESTED";
const G_SEQ: &str = "G-SEQ";
const G_SHUFFLE: &str = "G-SHUFFLE";
const G_COPIES: &str = "G-COPIES";
const G_OUTER: &str = "G-OUTER";
const G_INNER: &str = "G-INNER";
const G_INNER_SEQ: &str = "G-INNER-SEQ";

use ids::{A, B, C, S, S1, S2, S3, T};

// =====================================================================================
// Helpers
// =====================================================================================

/// `group(uuid, mode, children)`: the `app` busy policy unless said otherwise.
fn g(uuid: &str, mode: GroupMode, children: Vec<PlayableNode>) -> PlayableNode {
    group(uuid, mode, children)
}

/// Stores a soundboard with the children and clears the playback state, then boots the
/// application on it (`seedBoard` and the first `startApp()`).
fn start(
    board_uuid: &str,
    children: Vec<PlayableNode>,
    random: &Arc<ScriptedRandom>,
    options: Options,
) -> App {
    App::start(vec![board(board_uuid, children)], random.clone(), options)
}

fn view_of(app: &App, group_uuid: &str) -> View {
    app.view_of(group_uuid)
}

/// The group of the tests on one mode, and the uuid its checks use.
fn mode_group(mode: GroupMode) -> (&'static str, PlayableNode) {
    match mode {
        GroupMode::Sequence => (G_SEQ, g(G_SEQ, mode, sounds(&[A, B, C]))),
        _ => (G_SHUFFLE, g(G_SHUFFLE, mode, sounds(&[A, B, C]))),
    }
}

/// Launches the first sound of a group of the tests, drawing the scripted values when the
/// mode needs them for its first cycle.
fn launch_first(app: &mut App, mode: GroupMode, group_uuid: &str, random: &Arc<ScriptedRandom>) {
    if mode == GroupMode::Shuffle {
        random.queue([0.1, 0.2]);
    }
    app.play(group_uuid);
}

/// Launches the next sound of a group: the cycle or the cursor is under way, no random number
/// is drawn (`withNoRandom`).
fn launch_next(app: &mut App, group_uuid: &str, random: &Arc<ScriptedRandom>) {
    random.forbid();
    app.play(group_uuid);
    random.allow();
}

// =====================================================================================
// 5. Exit while a launch has not settled
// =====================================================================================

#[test]
fn quit_while_a_long_sound_plays_its_variant_is_committed_before_the_state_is_flushed() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[S1, S2, S3]))],
        &random,
        Options::default(),
    );
    first.play_started(G_SEQ);
    assert_eq!(first.last_launched_uuids(), strings(&[S1]));
    // The sound has not ended.
    let (mut second, state) = quit_and_restart(&mut first);

    assert_eq!(
        state.groups[G_SEQ].sequence_index, 0,
        "the played variant must be the persisted one"
    );
    second.play(G_SEQ);
    assert_eq!(
        second.last_launched_uuids(),
        strings(&[S2]),
        "the variant that already played was repeated"
    );
}

#[test]
fn quit_while_a_looped_sound_plays_its_variant_is_committed_too() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[S1, S2, S3]))],
        &random,
        Options::new(true, true),
    );
    first.play_started(G_SEQ); // A loop never ends by itself.
    let (mut second, state) = quit_and_restart(&mut first);

    assert_eq!(state.groups[G_SEQ].sequence_index, 0);
    second.play(G_SEQ);
    assert_eq!(second.last_launched_uuids(), strings(&[S2]));
}

#[test]
fn a_start_that_failed_keeps_its_variant_available_after_a_restart() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[S1, S2, S3]))],
        &random,
        Options::default(),
    );
    first.play(G_SEQ);
    first.failed(&first.launch_id_of(S1));
    let (mut second, state) = quit_and_restart(&mut first);

    assert_eq!(
        state.groups[G_SEQ].sequence_index, -1,
        "a failed start must not consume the variant"
    );
    second.play(G_SEQ);
    assert_eq!(
        second.last_launched_uuids(),
        strings(&[S1]),
        "the failed variant must play again"
    );
}

#[test]
fn a_launch_the_audio_engine_never_confirmed_keeps_its_variant_available_after_a_restart() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[S1, S2, S3]))],
        &random,
        Options::default(),
    );
    first.play(G_SEQ); // Neither started nor failed: e.g. the window closed first.
    let (mut second, state) = quit_and_restart(&mut first);

    assert!(
        !state.groups.contains_key(G_SEQ),
        "nothing of the unconfirmed launch reaches the disk"
    );
    second.play(G_SEQ);
    assert_eq!(second.last_launched_uuids(), strings(&[S1]));
}

#[test]
fn a_sound_that_ended_before_the_quit_is_committed_as_before() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[S1, S2, S3]))],
        &random,
        Options::default(),
    );
    first.play_started(G_SEQ);
    let instance = first.launch_id_of(S1);
    first.ended(&instance); // Ended.
    let (mut second, _) = quit_and_restart(&mut first);

    second.play(G_SEQ);
    assert_eq!(second.last_launched_uuids(), strings(&[S2]));
}

#[test]
fn without_overlap_launches_stopped_by_the_next_one_count_and_so_does_the_last_one() {
    let random = ScriptedRandom::new();
    let mut app = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[S1, S2, S3]))],
        &random,
        Options::new(false, false),
    );
    for _ in 0..3 {
        app.play_started(G_SEQ); // S1, S2, S3: each one replaces the previous.
    }
    assert_eq!(app.last_launched_uuids(), strings(&[S3]));
    let (mut second, state) = quit_and_restart(&mut app);

    assert_eq!(
        state.groups[G_SEQ].sequence_index, 2,
        "three variants were consumed"
    );
    second.play(G_SEQ);
    assert_eq!(
        second.last_launched_uuids(),
        strings(&[S1]),
        "the sequence wraps around"
    );
}

#[test]
fn quit_in_the_middle_of_a_shuffle_cycle_makes_the_cycle_continue_with_its_remaining_sounds() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SHUFFLE, GroupMode::Shuffle, sounds(&[S1, S2, S3]))],
        &random,
        Options::default(),
    );
    random.queue([0.6, 0.1, 0.1]);
    first.play_started(G_SHUFFLE); // Forms the cycle and plays its first sound.
    let played = first.last_launched_uuids()[0].clone();
    let (mut second, _) = quit_and_restart(&mut first);

    assert_eq!(view_of(&second, G_SHUFFLE), view(1, 3, &[&played]));
    launch_next(&mut second, G_SHUFFLE, &random); // Restored cycle: no new shuffle is formed.
    let next = second.last_launched_uuids()[0].clone();
    assert_ne!(
        next, played,
        "the sound that already played must not be repeated"
    );
    assert!([S1, S2, S3].contains(&next.as_str()));
    assert_eq!(view_of(&second, G_SHUFFLE), view(2, 3, &[&played, &next]));
}

// =====================================================================================
// 6. Several copies of one sound
// =====================================================================================

/// A sequence group [S, T] and two copies of S playing at once: S launched directly, then
/// through the group (its first child) (`startTwoCopies`).
struct TwoCopies {
    app: App,
    direct_id: InstanceId,
    group_id: InstanceId,
}

fn start_two_copies(busy_policy: GroupBusyPolicy, random: &Arc<ScriptedRandom>) -> TwoCopies {
    let mut app = start(
        BOARD_COPIES,
        vec![policy_group(
            G_COPIES,
            GroupMode::Sequence,
            busy_policy,
            sounds(&[S, T]),
        )],
        random,
        Options::default(),
    );
    app.play(S);
    let direct_id = app.launch_id_of(S);
    app.started(&direct_id);
    app.play(G_COPIES);
    let group_id = app.launch_id_of(S);
    assert_ne!(
        group_id, direct_id,
        "each copy has an instance id of its own"
    );
    TwoCopies {
        app,
        direct_id,
        group_id,
    }
}

#[test]
fn the_group_copy_ending_first_only_stops_that_copy_and_commits_the_group_progress() {
    let random = ScriptedRandom::new();
    let mut two = start_two_copies(GroupBusyPolicy::App, &random);
    let captures = two.app.captures().len(); // trackCaptures(app)

    let mark = two.app.mark();
    two.app.ended(&two.group_id);

    assert_eq!(
        two.app.playing_instances(),
        strings(&[S]),
        "the direct copy keeps playing"
    );
    assert_eq!(two.app.playing_instance_count(S), 1);
    assert_eq!(
        two.app.stops_since(mark),
        Vec::<String>::new(),
        "the sound is not reported as stopped"
    );
    assert_eq!(
        two.app.captures_since(captures),
        strings(&[G_COPIES]),
        "the settled launch commits its group"
    );

    two.app.ended(&two.direct_id);
    assert_eq!(two.app.playing_instances(), Vec::<String>::new());
    assert_eq!(two.app.stops_since(mark), strings(&[S]));
    assert_eq!(
        two.app.captures_since(captures),
        strings(&[G_COPIES]),
        "the direct copy has no group progress to commit"
    );
}

#[test]
fn the_direct_copy_ending_first_does_not_settle_the_group_launch() {
    let random = ScriptedRandom::new();
    let mut two = start_two_copies(GroupBusyPolicy::App, &random);
    let captures = two.app.captures().len();

    let mark = two.app.mark();
    two.app.ended(&two.direct_id);

    assert_eq!(
        two.app.playing_instances(),
        strings(&[S]),
        "the group's copy keeps playing"
    );
    assert_eq!(
        two.app.stops_since(mark),
        Vec::<String>::new(),
        "the sound is not reported as stopped"
    );
    assert_eq!(
        two.app.captures_since(captures),
        Vec::<String>::new(),
        "the group launch is still pending, its variant not committed by a foreign copy"
    );
    assert_eq!(
        two.app.input.released(),
        0,
        "PTT keys stay held while a copy plays"
    );

    two.app.ended(&two.group_id);
    assert_eq!(two.app.captures_since(captures), strings(&[G_COPIES]));
}

#[test]
fn skip_when_playing_the_group_is_free_again_once_its_own_copy_ended_not_the_direct_one() {
    let random = ScriptedRandom::new();
    let mut two = start_two_copies(GroupBusyPolicy::SkipWhenPlaying, &random);
    two.app.started(&two.group_id);

    // Only the group's copy ended; S still plays directly.
    two.app.ended(&two.group_id);
    assert_eq!(two.app.playing_instances(), strings(&[S]));

    let mark = two.app.mark();
    two.app.play(G_COPIES);
    assert_eq!(
        two.app.last_launched_uuids(),
        strings(&[T]),
        "the group must launch again: it is not busy anymore"
    );
    assert_eq!(two.app.events_named_since(mark, "play").len(), 1);
}

#[test]
fn skip_when_playing_the_group_stays_busy_while_its_own_copy_plays_the_direct_one_ended() {
    let random = ScriptedRandom::new();
    let mut two = start_two_copies(GroupBusyPolicy::SkipWhenPlaying, &random);
    two.app.started(&two.group_id);

    two.app.ended(&two.direct_id);
    assert_eq!(two.app.playing_instances(), strings(&[S]));

    let mark = two.app.mark();
    two.app.play(G_COPIES);
    assert_eq!(
        two.app.events_named_since(mark, "play"),
        Vec::<AppEvent>::new(),
        "the group skips the launch while it is busy"
    );
    assert_eq!(
        two.app.progress_events_since(mark).len(),
        0,
        "and does not consume a variant"
    );
    assert_eq!(view_of(&two.app, G_COPIES), view(1, 2, &[]));

    two.app.ended(&two.group_id);
    two.app.play(G_COPIES);
    assert_eq!(two.app.last_launched_uuids(), strings(&[T]));
}

#[test]
fn the_group_copy_failing_to_start_while_the_direct_copy_plays_rolls_back_and_leaves_the_other_one()
{
    let random = ScriptedRandom::new();
    let mut two = start_two_copies(GroupBusyPolicy::App, &random);
    let captures = two.app.captures().len();

    let mark = two.app.mark();
    two.app.failed(&two.group_id);

    assert_eq!(
        view_of(&two.app, G_COPIES),
        view(0, 2, &[]),
        "the failed launch is rolled back"
    );
    assert!(
        two.app
            .progress_events_since(mark)
            .iter()
            .any(|view| view.group_uuid == G_COPIES),
        "the renderer learns about the rollback"
    );
    assert_eq!(two.app.captures_since(captures), strings(&[G_COPIES]));
    assert_eq!(
        two.app.playing_instances(),
        strings(&[S]),
        "the direct copy keeps playing"
    );
    assert_eq!(
        two.app.stops_since(mark),
        Vec::<String>::new(),
        "the sound is not reported as stopped"
    );
    assert_eq!(two.app.input.released(), 0, "PTT keys stay held");

    two.app.play(G_COPIES);
    assert_eq!(
        two.app.last_launched_uuids(),
        strings(&[S]),
        "the failed variant plays again"
    );
}

#[test]
fn the_direct_copy_failing_to_start_while_the_group_copy_plays_touches_no_group_progress() {
    let random = ScriptedRandom::new();
    let mut two = start_two_copies(GroupBusyPolicy::App, &random);
    let captures = two.app.captures().len();
    two.app.started(&two.app.launch_id_of(S));

    let mark = two.app.mark();
    two.app.failed(&two.direct_id);

    assert_eq!(
        two.app.events_named_since(mark, "groupProgressChanged"),
        Vec::<AppEvent>::new(),
        "nothing is rolled back"
    );
    assert_eq!(two.app.captures_since(captures), Vec::<String>::new());
    assert_eq!(view_of(&two.app, G_COPIES), view(1, 2, &[]));
    assert_eq!(
        two.app.playing_instances(),
        strings(&[S]),
        "the group's copy keeps playing"
    );
    assert_eq!(two.app.stops_since(mark), Vec::<String>::new());
}

#[test]
fn reports_that_match_no_launched_copy_are_ignored_and_a_repeated_one_changes_nothing() {
    let random = ScriptedRandom::new();
    let mut app = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[S1, S2]))],
        &random,
        Options::default(),
    );
    let captures = app.captures().len();
    app.play(G_SEQ);
    let id = app.launch_id_of(S1);
    let unknown = InstanceId("no-such-instance".to_owned());

    app.ended(&unknown);
    app.failed(&unknown);
    app.started(&unknown);
    assert_eq!(
        app.playing_instances(),
        strings(&[S1]),
        "an unknown report must not stop anything"
    );
    assert_eq!(app.captures_since(captures), Vec::<String>::new());

    app.ended(&id);
    app.ended(&id); // Delivered twice.
    assert_eq!(
        app.captures_since(captures),
        strings(&[G_SEQ]),
        "the launch is committed once"
    );
}

// =====================================================================================
// 7. Groups nested in the launched group
// =====================================================================================

/// A sequence group [inner, C]; the inner group holds A and B (`seedNested`).
fn nested(inner_mode: GroupMode, inner_uuid: &str) -> Vec<PlayableNode> {
    vec![g(
        G_OUTER,
        GroupMode::Sequence,
        vec![g(inner_uuid, inner_mode, sounds(&[A, B])), sound(C)],
    )]
}

#[test]
fn indicators_the_launch_updates_the_nested_group_as_well_as_the_launched_one() {
    let random = ScriptedRandom::new();
    let mut app = start(
        BOARD_NESTED,
        nested(GroupMode::Shuffle, G_INNER),
        &random,
        Options::default(),
    );
    let mark = app.mark();

    random.queue([0.9]);
    app.play(G_OUTER); // Inner cycle [A, B]: A plays.

    assert_eq!(app.last_launched_uuids(), strings(&[A]));
    let progress = app.progress_events_since(mark);
    assert!(
        progress.iter().any(|view| view.group_uuid == G_OUTER
            && view.played_count == 1
            && view.total_count == 2),
        "the launched group reports its progress"
    );
    assert!(
        progress.iter().any(|view| view.group_uuid == G_INNER
            && view.played_count == 1
            && view.total_count == 2),
        "the nested group must report its progress too"
    );
}

#[test]
fn persistence_after_a_quit_both_groups_continue_where_they_were_shuffle_inside_sequence() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_NESTED,
        nested(GroupMode::Shuffle, G_INNER),
        &random,
        Options::default(),
    );
    random.queue([0.9]);
    first.play_started(G_OUTER); // Outer -> inner -> A.
    let (mut second, state) = quit_and_restart(&mut first);

    assert!(
        state.groups.contains_key(G_OUTER) && state.groups.contains_key(G_INNER),
        "the progress of both groups must be persisted"
    );
    second.play(G_OUTER);
    assert_eq!(
        second.last_launched_uuids(),
        strings(&[C]),
        "the outer group moves on to its second child"
    );
    launch_next(&mut second, G_INNER, &random); // The inner cycle must be restored as it was.
    assert_eq!(
        second.last_launched_uuids(),
        strings(&[B]),
        "the inner group continues its cycle instead of starting a new one"
    );
}

#[test]
fn persistence_after_a_quit_both_groups_continue_where_they_were_sequence_inside_sequence() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_NESTED,
        nested(GroupMode::Sequence, G_INNER_SEQ),
        &random,
        Options::default(),
    );
    first.play_started(G_OUTER); // Outer -> inner -> A.
    let (mut second, _) = quit_and_restart(&mut first);

    second.play(G_INNER_SEQ);
    assert_eq!(
        second.last_launched_uuids(),
        strings(&[B]),
        "the inner sequence goes on with B"
    );
    second.play(G_OUTER);
    assert_eq!(
        second.last_launched_uuids(),
        strings(&[C]),
        "the outer sequence goes on with its second child"
    );
}

#[test]
fn stopping_the_launched_group_explicitly_commits_the_nested_group_too() {
    let random = ScriptedRandom::new();
    let mut app = start(
        BOARD_NESTED,
        nested(GroupMode::Shuffle, G_INNER),
        &random,
        Options::default(),
    );
    random.queue([0.9]);
    app.play_started(G_OUTER);

    app.stop(G_OUTER);
    let state = app.quit(); // flushSync: what is on disk afterwards.

    assert!(state.groups.contains_key(G_OUTER) && state.groups.contains_key(G_INNER));
}

#[test]
fn rollback_a_failed_start_takes_the_launch_back_in_every_group_that_chose_a_sound() {
    let random = ScriptedRandom::new();
    let mut app = start(
        BOARD_NESTED,
        nested(GroupMode::Shuffle, G_INNER),
        &random,
        Options::default(),
    );
    random.queue([0.9]);
    app.play(G_OUTER); // Outer -> inner -> A.

    let mark = app.mark();
    app.failed(&app.launch_id_of(A));
    assert_eq!(
        view_of(&app, G_OUTER),
        view(0, 2, &[]),
        "the outer group is back in front of the inner one"
    );
    assert_eq!(
        view_of(&app, G_INNER),
        view(0, 2, &[]),
        "the inner group must not keep A as played"
    );
    let rolled_back: Vec<String> = app
        .progress_events_since(mark)
        .into_iter()
        .map(|view| view.group_uuid)
        .collect();
    assert!(
        rolled_back.contains(&G_OUTER.to_owned()) && rolled_back.contains(&G_INNER.to_owned()),
        "the renderer learns about both rollbacks"
    );
    let captured = app.captures();
    assert!(
        captured.contains(&G_OUTER.to_owned()) && captured.contains(&G_INNER.to_owned()),
        "both states are persisted"
    );

    // The same choice is offered again: the outer group picks the inner one, which starts its
    // cycle over.
    random.queue([0.9]);
    app.play(G_OUTER);
    assert_eq!(
        app.last_launched_uuids(),
        strings(&[A]),
        "the failed variant must not be skipped"
    );
}

#[test]
fn rollback_the_rolled_back_state_of_both_groups_is_what_a_restart_finds() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_NESTED,
        nested(GroupMode::Shuffle, G_INNER),
        &random,
        Options::default(),
    );
    random.queue([0.9]);
    first.play(G_OUTER);
    first.failed(&first.launch_id_of(A));
    let (mut second, state) = quit_and_restart(&mut first);

    assert_eq!(state.groups[G_OUTER].sequence_index, -1);
    assert_eq!(
        state.groups[G_INNER],
        GroupProgress {
            mode: GroupMode::Shuffle,
            child_uuids: strings(&[A, B]),
            sequence_index: -1,
            shuffle_order: Vec::new(),
            shuffle_index: 0,
            last_choice_uuid: None,
        },
        "the inner group must be persisted as not started yet"
    );
    random.queue([0.9]);
    second.play(G_OUTER);
    assert_eq!(second.last_launched_uuids(), strings(&[A]));
}

#[test]
fn rollback_a_manual_reset_of_the_inner_group_is_kept_the_outer_one_is_still_rolled_back() {
    let random = ScriptedRandom::new();
    let mut app = start(
        BOARD_NESTED,
        nested(GroupMode::Shuffle, G_INNER),
        &random,
        Options::default(),
    );
    random.queue([0.9]);
    app.play(G_OUTER); // A pending launch.
    app.reset_progress(G_INNER); // The user reset the inner group meanwhile.

    let mark = app.mark();
    app.failed(&app.launch_id_of(A));

    let notified: Vec<String> = app
        .progress_events_since(mark)
        .into_iter()
        .map(|view| view.group_uuid)
        .collect();
    assert_eq!(
        notified,
        strings(&[G_OUTER]),
        "only the group without a newer change is rolled back"
    );
    assert_eq!(view_of(&app, G_OUTER), view(0, 2, &[]));
}

#[test]
fn rollback_a_newer_launch_of_the_outer_group_does_not_protect_the_inner_one() {
    let random = ScriptedRandom::new();
    let mut app = start(
        BOARD_NESTED,
        nested(GroupMode::Shuffle, G_INNER),
        &random,
        Options::default(),
    );
    random.queue([0.9]);
    app.play(G_OUTER); // Launch 1: outer -> inner -> A.
    let first_launch_id = app.launch_id_of(A);
    app.play(G_OUTER); // Launch 2: the outer group moves on to C.

    app.failed(&first_launch_id);
    assert_eq!(
        view_of(&app, G_OUTER),
        view(2, 2, &[]),
        "the newer consumption of the outer group stays"
    );
    assert_eq!(
        view_of(&app, G_INNER),
        view(0, 2, &[]),
        "the inner group did not take part in the newer launch: its failed choice is taken back"
    );
}

// =====================================================================================
// Review b457c6e, item 3: Overlap confirmed vs unconfirmed launches
// =====================================================================================

#[test]
fn overlap_an_unconfirmed_second_sequence_launch_is_not_committed_on_quit_while_the_first_plays() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[A, B, C]))],
        &random,
        Options::new(true, false),
    );

    first.play(G_SEQ); // Launch 1: A, confirmed.
    first.started(&first.launch_id_of(A));
    first.play(G_SEQ); // Launch 2: B, NOT confirmed yet.
    assert_eq!(first.last_launched_uuids(), strings(&[B]));

    let (mut second, _) = quit_and_restart(&mut first);
    second.play(G_SEQ);
    assert_eq!(
        second.last_launched_uuids(),
        strings(&[B]),
        "B was never confirmed, so B must play next"
    );
}

#[test]
fn overlap_an_unconfirmed_second_shuffle_launch_is_not_committed_on_quit_while_the_first_plays() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SHUFFLE, GroupMode::Shuffle, sounds(&[A, B, C]))],
        &random,
        Options::new(true, false),
    );

    random.queue([0.1, 0.2]);
    first.play(G_SHUFFLE); // Launch 1: confirmed.
    let first_uuid = first.last_launched_uuids()[0].clone();
    first.started(&first.launch_id_of(&first_uuid));

    launch_next(&mut first, G_SHUFFLE, &random); // Launch 2: unconfirmed.
    let second_uuid = first.last_launched_uuids()[0].clone();
    assert_ne!(second_uuid, first_uuid);

    let (second, _) = quit_and_restart(&mut first);
    assert_eq!(
        second.view_of(G_SHUFFLE).played_count,
        1,
        "only the confirmed launch must be persisted"
    );
    assert_eq!(
        second.view_of(G_SHUFFLE).played_child_uuids,
        strings(&[first_uuid.as_str()])
    );
}

#[test]
fn overlap_the_late_end_of_the_first_launch_never_overwrites_the_confirmed_second_launch() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[A, B, C]))],
        &random,
        Options::new(true, false),
    );

    first.play(G_SEQ); // Launch 1: A
    let id_a = first.launch_id_of(A);
    first.started(&id_a);
    first.play(G_SEQ); // Launch 2: B
    let id_b = first.launch_id_of(B);
    first.started(&id_b);

    // B finishes first, then A finishes later.
    first.ended(&id_b);
    first.ended(&id_a);
    let (mut second, _) = quit_and_restart(&mut first);

    second.play(G_SEQ);
    assert_eq!(
        second.last_launched_uuids(),
        strings(&[C]),
        "confirmed B must stay persisted when A ends later"
    );
}

// =====================================================================================
// Review b457c6e, item 4: Partial failure in Combine keeps independent branches
// =====================================================================================

/// A combine group of a sequence group [A, B, C] and the sound S.
fn combine_board() -> Vec<PlayableNode> {
    vec![g(
        G_OUTER,
        GroupMode::Combine,
        vec![
            g(G_INNER_SEQ, GroupMode::Sequence, sounds(&[A, B, C])),
            sound(S),
        ],
    )]
}

#[test]
fn combine_partial_failure_of_sibling_x_keeps_the_confirmed_nested_sequence_a() {
    let random = ScriptedRandom::new();
    let mut first = start(BOARD_NESTED, combine_board(), &random, Options::default());

    first.play(G_OUTER);
    let id_a = first.launch_id_of(A);
    let id_s = first.launch_id_of(S);

    // started A -> failed X -> stop A
    first.started(&id_a);
    first.failed(&id_s);
    first.ended(&id_a);
    let (mut second, _) = quit_and_restart(&mut first);

    second.play(G_OUTER);
    assert_eq!(
        second.last_launched_uuids(),
        strings(&[B, S]),
        "A succeeded, so B must follow"
    );
}

#[test]
fn combine_partial_failure_in_reverse_order() {
    let random = ScriptedRandom::new();
    let mut first = start(BOARD_NESTED, combine_board(), &random, Options::default());

    first.play(G_OUTER);
    let id_a = first.launch_id_of(A);
    let id_s = first.launch_id_of(S);

    // failed X -> started A -> stop A
    first.failed(&id_s);
    first.started(&id_a);
    first.ended(&id_a);
    let (mut second, _) = quit_and_restart(&mut first);

    second.play(G_OUTER);
    assert_eq!(second.last_launched_uuids(), strings(&[B, S]));
}

#[test]
fn combine_with_two_nested_sequences_one_fails_one_succeeds_and_full_failure_rolls_back_both() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_NESTED,
        vec![g(
            G_OUTER,
            GroupMode::Combine,
            vec![
                g(G_SEQ, GroupMode::Sequence, sounds(&[A, B])),
                g(G_INNER_SEQ, GroupMode::Sequence, sounds(&[S, T])),
            ],
        )],
        &random,
        Options::default(),
    );

    // Launch 1: A fails, S succeeds -> gSeq rolls back (A next), gInnerSeq commits (T next).
    first.play(G_OUTER);
    first.failed(&first.launch_id_of(A));
    let id_s = first.launch_id_of(S);
    first.started(&id_s);
    first.ended(&id_s);

    // Launch 2: both A and T fail -> both branches roll back.
    first.play(G_OUTER);
    assert_eq!(first.last_launched_uuids(), strings(&[A, T]));
    first.failed(&first.launch_id_of(A));
    first.failed(&first.launch_id_of(T));
    let (mut second, _) = quit_and_restart(&mut first);

    second.play(G_OUTER);
    assert_eq!(second.last_launched_uuids(), strings(&[A, T]));
}

// =====================================================================================
// Review a70104b, item 3: Two failed unconfirmed Overlap launches must not skip the first variant
// =====================================================================================

#[test]
fn overlap_multi_failure_sequence_failed_a_then_failed_b_restores_a_on_restart() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[A, B, C]))],
        &random,
        Options::new(true, false),
    );

    first.play(G_SEQ); // A (unconfirmed)
    let id_a = first.launch_id_of(A);
    first.play(G_SEQ); // B (unconfirmed)
    let id_b = first.launch_id_of(B);

    first.failed(&id_a);
    first.failed(&id_b);
    let (mut second, _) = quit_and_restart(&mut first);

    second.play(G_SEQ);
    assert_eq!(
        second.last_launched_uuids(),
        strings(&[A]),
        "A must not be skipped after both A and B failed"
    );
}

#[test]
fn overlap_multi_failure_sequence_failed_b_then_failed_a_restores_a_on_restart() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[A, B, C]))],
        &random,
        Options::new(true, false),
    );

    first.play(G_SEQ); // A (unconfirmed)
    let id_a = first.launch_id_of(A);
    first.play(G_SEQ); // B (unconfirmed)
    let id_b = first.launch_id_of(B);

    first.failed(&id_b);
    first.failed(&id_a);
    assert_eq!(
        first.view_of(G_SEQ).played_count,
        0,
        "reverse-order failure must restore 0/3 in memory before exit"
    );
    first.play(G_SEQ);
    assert_eq!(
        first.last_launched_uuids(),
        strings(&[A]),
        "next in-memory launch must be A"
    );
    let id_a = first.launch_id_of(A);
    first.failed(&id_a);
    let (mut second, _) = quit_and_restart(&mut first);

    second.play(G_SEQ);
    assert_eq!(second.last_launched_uuids(), strings(&[A]));
}

#[test]
fn overlap_multi_failure_sequence_failed_b_while_a_is_unconfirmed_quit_before_a_confirms() {
    let random = ScriptedRandom::new();
    let mut first = start(
        BOARD_EXIT,
        vec![g(G_SEQ, GroupMode::Sequence, sounds(&[A, B, C]))],
        &random,
        Options::new(true, false),
    );

    first.play(G_SEQ); // A (unconfirmed)
    first.play(G_SEQ); // B (unconfirmed)
    first.failed(&first.launch_id_of(B));
    let (mut second, _) = quit_and_restart(&mut first);

    second.play(G_SEQ);
    assert_eq!(second.last_launched_uuids(), strings(&[A]));
}

#[test]
fn overlap_multi_failure_shuffle_failed_1st_and_2nd_in_both_orders_keeps_0_of_3_played() {
    let random = ScriptedRandom::new();
    for reverse in [false, true] {
        let mut first = start(
            BOARD_EXIT,
            vec![g(G_SHUFFLE, GroupMode::Shuffle, sounds(&[A, B, C]))],
            &random,
            Options::new(true, false),
        );

        random.queue([0.1, 0.2]);
        first.play(G_SHUFFLE);
        let id1 = first.last_launch_ids()[0].clone();
        launch_next(&mut first, G_SHUFFLE, &random);
        let id2 = first.last_launch_ids()[0].clone();

        if reverse {
            first.failed(&id2);
            first.failed(&id1);
        } else {
            first.failed(&id1);
            first.failed(&id2);
        }
        assert_eq!(
            first.view_of(G_SHUFFLE).played_count,
            0,
            "Shuffle must restore 0/3 in memory before exit"
        );
        let (second, _) = quit_and_restart(&mut first);
        assert_eq!(
            second.view_of(G_SHUFFLE).played_count,
            0,
            "neither failed unconfirmed launch may be persisted"
        );
    }
}

#[test]
fn the_launch_history_is_pruned_after_settle_and_rollback() {
    let random = ScriptedRandom::new();
    // The cycles of this check are left to chance, as in the fork.
    random.lenient();
    for mode in [GroupMode::Sequence, GroupMode::Shuffle] {
        let (group_uuid, group) = mode_group(mode);
        let mut app = start(BOARD_EXIT, vec![group], &random, Options::new(true, false));

        for _ in 0..100 {
            app.play_started(group_uuid);
            app.stop_all();
        }
        assert_eq!(app.engine.test_pending_launch_count(), 0);
        assert_eq!(
            app.engine.test_history_len(group_uuid),
            None,
            "settled launches must not accumulate in groupLaunches ({mode:?})"
        );

        // Series of failures also prunes history once all roll back.
        app.play(group_uuid);
        let id1 = app.last_launch_ids()[0].clone();
        app.play(group_uuid);
        let id2 = app.last_launch_ids()[0].clone();
        app.failed(&id2);
        app.failed(&id1);
        assert_eq!(app.engine.test_pending_launch_count(), 0);
        assert_eq!(
            app.engine.test_history_len(group_uuid),
            None,
            "rolled-back launches must not accumulate in groupLaunches ({mode:?})"
        );

        // Mixed scenario: failed A before B confirms, then B confirms & ends, then 100 cycles.
        app.play(group_uuid);
        let id_fail_a = app.last_launch_ids()[0].clone();
        app.play(group_uuid);
        let id_ok_b = app.last_launch_ids()[0].clone();
        app.failed(&id_fail_a);
        app.started(&id_ok_b);
        app.ended(&id_ok_b);
        for _ in 0..100 {
            app.play_started(group_uuid);
            app.stop_all();
        }
        assert_eq!(app.engine.test_pending_launch_count(), 0);
        assert_eq!(
            app.engine.test_history_len(group_uuid),
            None,
            "failed launch before confirmed launch must not retain groupLaunches ({mode:?})"
        );

        // Reverse mixed order: B confirms & ends, then late startFailed(A).
        app.play(group_uuid);
        let id_late_fail_a = app.last_launch_ids()[0].clone();
        app.play(group_uuid);
        let id_first_ok_b = app.last_launch_ids()[0].clone();
        app.started(&id_first_ok_b);
        app.ended(&id_first_ok_b);
        let count_after_b = app.view_of(group_uuid).played_count;
        app.failed(&id_late_fail_a);
        assert_eq!(
            app.view_of(group_uuid).played_count,
            count_after_b,
            "late startFailed(A) must not roll back settled B ({mode:?})"
        );
        assert_eq!(app.engine.test_pending_launch_count(), 0);
        assert_eq!(
            app.engine.test_history_len(group_uuid),
            None,
            "late startFailed(A) after settled B must prune groupLaunches ({mode:?})"
        );
    }
}

// =====================================================================================
// Review 8ea4850, item 1: Failure before resetGroupProgress must not block rollback after reset
// =====================================================================================

#[test]
fn overlap_a_failure_before_a_reset_does_not_block_the_rollback_of_a_failed_launch_after_it() {
    let random = ScriptedRandom::new();
    // The cycles of this check are left to chance.
    random.lenient();
    for mode in [GroupMode::Sequence, GroupMode::Shuffle] {
        let (group_uuid, group) = mode_group(mode);
        for reverse_fail_order in [false, true] {
            let mut app = start(
                BOARD_EXIT,
                vec![group.clone()],
                &random,
                Options::new(true, false),
            );

            app.play(group_uuid);
            let id_a1 = app.last_launch_ids()[0].clone();

            app.reset_progress(group_uuid);

            app.play(group_uuid);
            let chosen_after_reset = app.last_launched_uuids()[0].clone();
            let id_a2 = app.last_launch_ids()[0].clone();
            assert_ne!(id_a1, id_a2);

            if reverse_fail_order {
                app.failed(&id_a2);
                app.failed(&id_a1);
            } else {
                app.failed(&id_a1);
                app.failed(&id_a2);
            }

            assert_eq!(
                app.view_of(group_uuid).played_count, 0,
                "{mode:?} (reverse={reverse_fail_order}): post-reset failed launch must roll back to 0/3"
            );
            if mode == GroupMode::Sequence {
                app.play(group_uuid);
                assert_eq!(
                    app.last_launched_uuids(),
                    strings(&[chosen_after_reset.as_str()]),
                    "next launch after rollback must repeat A"
                );
            }
        }

        // Successful A2 with late failure of pre-reset A1 keeps A2's progress.
        let mut app = start(BOARD_EXIT, vec![group], &random, Options::new(true, false));
        app.play(group_uuid);
        let id_a1 = app.last_launch_ids()[0].clone();

        app.reset_progress(group_uuid);

        app.play(group_uuid);
        let id_a2 = app.last_launch_ids()[0].clone();
        app.started(&id_a2);
        app.ended(&id_a2);
        app.failed(&id_a1);

        assert_eq!(
            app.view_of(group_uuid).played_count,
            1,
            "{mode:?}: late failure of pre-reset A1 must not roll back successful A2"
        );
        if mode == GroupMode::Sequence {
            app.play(group_uuid);
            assert_eq!(app.last_launched_uuids(), strings(&[B]));
        }
    }
}

// =====================================================================================
// Review c5774d7, item 1: Failures before and after a committed middle launch must keep it
// =====================================================================================

#[test]
fn overlap_failed_a_and_c_around_confirmed_b_keep_b_progress_in_both_failure_orders() {
    let random = ScriptedRandom::new();
    for mode in [GroupMode::Sequence, GroupMode::Shuffle] {
        let (group_uuid, group) = mode_group(mode);
        for reverse_fail_order in [false, true] {
            let mut first = start(
                BOARD_EXIT,
                vec![group.clone()],
                &random,
                Options::new(true, false),
            );

            launch_first(&mut first, mode, group_uuid, &random);
            let uuid1 = first.last_launched_uuids()[0].clone();
            let id1 = first.launch_id_of(&uuid1);

            launch_next(&mut first, group_uuid, &random);
            let uuid2 = first.last_launched_uuids()[0].clone();
            let id2 = first.launch_id_of(&uuid2);

            launch_next(&mut first, group_uuid, &random);
            let id3 = first.last_launch_ids()[0].clone();

            // Middle launch B confirms and settles.
            first.started(&id2);
            first.ended(&id2);

            if reverse_fail_order {
                first.failed(&id3);
                first.failed(&id1);
            } else {
                first.failed(&id1);
                first.failed(&id3);
            }

            let context = format!("{mode:?} (reverse={reverse_fail_order})");
            assert_eq!(
                first.view_of(group_uuid).played_count,
                2,
                "{context}: confirmed B must stay in memory before exit"
            );
            if mode == GroupMode::Shuffle {
                assert!(
                    first
                        .view_of(group_uuid)
                        .played_child_uuids
                        .contains(&uuid2),
                    "{context}: confirmed B's uuid must stay played in Shuffle before exit"
                );
            }
            let (mut second, _) = quit_and_restart(&mut first);

            assert_eq!(
                second.view_of(group_uuid).played_count,
                2,
                "{context}: confirmed B must stay after restart"
            );
            if mode == GroupMode::Sequence {
                second.play(group_uuid);
                assert_eq!(
                    second.last_launched_uuids(),
                    strings(&[C]),
                    "{context}: next after B must be C"
                );
            } else {
                assert!(
                    second
                        .view_of(group_uuid)
                        .played_child_uuids
                        .contains(&uuid2),
                    "{context}: confirmed B's uuid must stay played in Shuffle after restart"
                );
            }
        }
    }
}

// =====================================================================================
// Review c5774d7, item 2: Long-playing A + 100 failed B launches keep history bounded
// =====================================================================================

#[test]
fn long_playing_a_with_100_failed_b_launches_keeps_the_history_bounded_and_cleans_up_after_a_stops()
{
    let random = ScriptedRandom::new();
    for mode in [GroupMode::Sequence, GroupMode::Shuffle] {
        let (group_uuid, group) = mode_group(mode);
        let mut app = start(BOARD_EXIT, vec![group], &random, Options::new(true, false));

        launch_first(&mut app, mode, group_uuid, &random);
        let id_a = app.last_launch_ids()[0].clone();
        app.started(&id_a);

        for _ in 0..100 {
            launch_next(&mut app, group_uuid, &random);
            let id_b = app.last_launch_ids()[0].clone();
            app.failed(&id_b);
        }

        assert_eq!(app.engine.test_pending_launch_count(), 1);
        assert_eq!(
            app.engine.test_history_len(group_uuid),
            Some(1),
            "only active A may remain in groupLaunches ({mode:?})"
        );

        app.ended(&id_a);
        assert_eq!(app.engine.test_pending_launch_count(), 0);
        assert_eq!(
            app.engine.test_history_len(group_uuid),
            None,
            "groupLaunches must be deleted once A stops ({mode:?})"
        );
    }
}

// =====================================================================================
// Review release-1fd0c79, item 3: Renaming a group must not persist an unconfirmed launch
// =====================================================================================

#[test]
fn renaming_a_group_while_an_unconfirmed_launch_is_pending_does_not_persist_its_cursor() {
    let random = ScriptedRandom::new();
    for mode in [GroupMode::Sequence, GroupMode::Shuffle] {
        let (group_uuid, group) = mode_group(mode);

        // Case A: no prior confirmed launch -> rename -> quit without soundStarted -> 0/3
        // after restart.
        let mut first = start(
            BOARD_EXIT,
            vec![group.clone()],
            &random,
            Options::new(true, false),
        );
        launch_first(&mut first, mode, group_uuid, &random);
        first.rename(group_uuid, "Renamed");
        let (mut second, _) = quit_and_restart(&mut first);

        assert_eq!(second.name_of(group_uuid), "Renamed");
        assert_eq!(
            second.view_of(group_uuid).played_count,
            0,
            "{mode:?} (no prior confirmed): rename must not persist unconfirmed cursor"
        );
        if mode == GroupMode::Sequence {
            second.play(group_uuid);
            assert_eq!(second.last_launched_uuids(), strings(&[A]));
        }

        // Case B: prior confirmed A, then unconfirmed B -> rename -> quit without confirming
        // B -> 1/3 (B next).
        let mut third = start(BOARD_EXIT, vec![group], &random, Options::new(true, false));
        launch_first(&mut third, mode, group_uuid, &random);
        let uuid_confirmed = third.last_launched_uuids()[0].clone();
        third.started(&third.launch_id_of(&uuid_confirmed));

        launch_next(&mut third, group_uuid, &random); // Unconfirmed 2nd launch.
        third.rename(group_uuid, "Renamed Again");
        let (mut fourth, _) = quit_and_restart(&mut third);

        assert_eq!(
            fourth.view_of(group_uuid).played_count,
            1,
            "{mode:?} (with prior confirmed): rename must keep only confirmed 1/3"
        );
        if mode == GroupMode::Sequence {
            fourth.play(group_uuid);
            assert_eq!(fourth.last_launched_uuids(), strings(&[B]));
        } else {
            assert_eq!(
                fourth.view_of(group_uuid).played_child_uuids,
                strings(&[uuid_confirmed.as_str()])
            );
        }
    }
}
