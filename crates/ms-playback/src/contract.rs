//! The checks of the plan's acceptance criteria, and what the engine does where the fork
//! leaned on its renderer: the native audio and input ports, the launch it hands to them, and
//! what happens to a group while the user edits the soundboards.
//!
//! The checks of the fork's own test files are in [`crate::reference`].

use std::{path::PathBuf, sync::Arc};

use ms_core::{
    models::{
        ActionName, BaseData, GroupBusyPolicy, GroupData, GroupMode, GroupProgress, PlayableNode,
        PlaybackStateData, SettingsData, SoundData, SoundboardData,
    },
    playback::{AudioDeviceConfig, OutputTargets},
    ports::{AppEvent, CoreError},
};

use crate::test_support::{
    board, fresh_snapshot, group, ids, policy_group, sound, sounds, strings, view, App, Options,
    ScriptedRandom, View,
};

const BOARD: &str = "BOARD";

use ids::{A, B, C, D, S, S0, S1, X, Y};

fn start(children: Vec<PlayableNode>, random: &Arc<ScriptedRandom>, options: Options) -> App {
    App::start(vec![board(BOARD, children)], random.clone(), options)
}

/// The names of the events, in the order they were sent.
fn names(events: &[AppEvent]) -> Vec<&'static str> {
    events.iter().map(AppEvent::name).collect()
}

fn view_of(app: &App, group_uuid: &str) -> View {
    app.view_of(group_uuid)
}

// =====================================================================================
// GroupBusyPolicy::SkipWhenPlaying
// =====================================================================================

/// The acceptance check `A -> A -> B`: while the first launch of a `SkipWhenPlaying` group
/// plays, the next ones are skipped, and once it ended the next variant plays.
#[test]
fn skip_when_playing_plays_a_a_then_b() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![policy_group(
            "G-SKIP",
            GroupMode::Sequence,
            GroupBusyPolicy::SkipWhenPlaying,
            sounds(&[A, B]),
        )],
        &random,
        Options::default(),
    );
    app.play_started("G-SKIP");
    assert_eq!(app.last_launched_uuids(), strings(&[A]));
    let first = app.last_launch_ids()[0].clone();

    // The group is busy: the launch is skipped before anything is stopped and before a
    // variant is chosen.
    let mark = app.mark();
    app.play("G-SKIP");
    assert!(
        app.events_since(mark).is_empty(),
        "a skipped launch sends nothing"
    );
    assert_eq!(
        app.last_launched_uuids(),
        strings(&[A]),
        "the last launch is still the first one"
    );
    assert_eq!(
        app.playing_instances(),
        strings(&[A]),
        "what plays is not stopped"
    );
    assert_eq!(
        view_of(&app, "G-SKIP"),
        view(1, 2, &[]),
        "the progress does not move"
    );

    // The group is free again: B is next.
    app.ended(&first);
    app.play("G-SKIP");
    assert_eq!(app.last_launched_uuids(), strings(&[B]));
}

#[test]
fn skip_when_playing_is_checked_before_what_plays_is_stopped_and_only_for_the_group_own_copies() {
    let random = ScriptedRandom::new();
    // With Overlap off, a launch replaces what plays. The busy check comes first: a busy
    // group leaves the current sound alone.
    let mut app = start(
        vec![
            policy_group(
                "G-SKIP",
                GroupMode::Sequence,
                GroupBusyPolicy::SkipWhenPlaying,
                sounds(&[A, B]),
            ),
            sound(S0),
        ],
        &random,
        Options::new(false, false),
    );
    app.play_started("G-SKIP"); // A.
    app.play("G-SKIP");
    assert_eq!(
        app.playing_instances(),
        strings(&[A]),
        "a busy group does not stop the sound that plays, even with Overlap off"
    );

    // Another launch does replace it, Overlap off.
    app.play(S0);
    assert_eq!(app.playing_instances(), strings(&[S0]));

    // Only copies launched from the group make it busy: A playing on its own does not. The
    // group goes on where its first launch left it.
    app.play(A);
    assert_eq!(app.playing_instances(), strings(&[A]));
    app.play("G-SKIP");
    assert_eq!(
        app.last_launched_uuids(),
        strings(&[B]),
        "the group launches again: its own copy ended earlier"
    );
    assert_eq!(view_of(&app, "G-SKIP"), view(2, 2, &[]));
}

// =====================================================================================
// Nested Combine and Shuffle
// =====================================================================================

#[test]
fn combine_of_a_shuffle_and_a_sequence_tracks_every_group_and_settles_each_branch_on_its_own() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![group(
            "G-OUTER",
            GroupMode::Combine,
            vec![
                group("G-SHUF", GroupMode::Shuffle, sounds(&[A, B])),
                group("G-SEQ", GroupMode::Sequence, sounds(&[C, D])),
            ],
        )],
        &random,
        Options::default(),
    );

    random.queue([0.0]); // The shuffle cycle [B, A].
    let mark = app.mark();
    app.play("G-OUTER");
    assert_eq!(app.last_launched_uuids(), strings(&[B, C]));
    // Every group that took part reports its progress, outermost first.
    let reported: Vec<(String, usize, usize, Vec<String>)> = app
        .progress_events_since(mark)
        .into_iter()
        .map(|view| {
            (
                view.group_uuid,
                view.played_count,
                view.total_count,
                view.played_child_uuids,
            )
        })
        .collect();
    assert_eq!(
        reported,
        vec![
            ("G-OUTER".to_owned(), 0, 2, Vec::new()),
            ("G-SHUF".to_owned(), 1, 2, strings(&[B])),
            ("G-SEQ".to_owned(), 1, 2, Vec::new()),
        ]
    );

    // The shuffle branch fails, the sequence branch plays: only the failed one is taken back.
    let id_b = app.launch_id_of(B);
    let id_c = app.launch_id_of(C);
    app.failed(&id_b);
    assert_eq!(
        view_of(&app, "G-SHUF"),
        view(0, 2, &[]),
        "the shuffle branch is rolled back"
    );
    assert_eq!(
        view_of(&app, "G-SEQ"),
        view(1, 2, &[]),
        "the sequence branch keeps its consumption"
    );
    assert_eq!(view_of(&app, "G-OUTER"), view(0, 2, &[]));
    assert_eq!(
        app.captures(),
        strings(&["G-SHUF"]),
        "the rolled-back branch is persisted"
    );

    // The sequence branch settles: it and the combine group are committed.
    app.started(&id_c);
    app.ended(&id_c);
    assert_eq!(app.captures(), strings(&["G-SHUF", "G-OUTER", "G-SEQ"]));
    let state = app.engine.playback_state();
    assert_eq!(
        state.groups["G-SHUF"],
        fresh_snapshot(GroupMode::Shuffle, &[A, B])
    );
    assert_eq!(state.groups["G-SEQ"].sequence_index, 0);
    assert_eq!(state.groups["G-OUTER"].mode, GroupMode::Combine);

    // The failed variant is offered again, and the sequence goes on.
    random.queue([0.0]);
    app.play("G-OUTER");
    assert_eq!(app.last_launched_uuids(), strings(&[B, D]));
}

#[test]
fn shuffle_inside_shuffle_runs_two_cycles_of_its_own() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![group(
            "G-OUTER",
            GroupMode::Shuffle,
            vec![
                group("G-INNER", GroupMode::Shuffle, sounds(&[A, B])),
                sound(C),
            ],
        )],
        &random,
        Options::default(),
    );

    // The outer cycle is [C, G-INNER]: the first launch does not touch the inner group.
    random.queue([0.0]);
    let mark = app.mark();
    app.play("G-OUTER");
    assert_eq!(app.last_launched_uuids(), strings(&[C]));
    // Only the outer group reports: the inner one did not choose.
    let reported = app.progress_events_since(mark);
    assert_eq!(
        reported
            .iter()
            .map(|view| view.group_uuid.as_str())
            .collect::<Vec<_>>(),
        vec!["G-OUTER"],
        "the inner group did not choose: it reports nothing"
    );
    assert_eq!(view_of(&app, "G-INNER"), view(0, 2, &[]));

    // The second launch picks the inner group, which starts its own cycle.
    random.queue([0.9]);
    let mark = app.mark();
    app.play("G-OUTER");
    assert_eq!(app.last_launched_uuids(), strings(&[A]));
    let reported = app.progress_events_since(mark);
    let reported: Vec<(&str, usize, Vec<String>)> = reported
        .iter()
        .map(|view| {
            (
                view.group_uuid.as_str(),
                view.played_count,
                view.played_child_uuids.clone(),
            )
        })
        .collect();
    assert_eq!(
        reported,
        vec![
            ("G-OUTER", 2, strings(&[C, "G-INNER"])),
            ("G-INNER", 1, strings(&[A])),
        ]
    );

    // The outer cycle is exhausted and starts over, without repeating the inner group right
    // away; the inner cycle is untouched by that.
    random.queue([0.9, 0.9]);
    app.play("G-OUTER");
    assert_eq!(app.last_launched_uuids(), strings(&[C]));
    assert_eq!(view_of(&app, "G-OUTER"), view(1, 2, &[C]));
    assert_eq!(view_of(&app, "G-INNER"), view(1, 2, &[A]));

    // The next one picks the inner group again, which goes on with its own cycle.
    app.play("G-OUTER");
    assert_eq!(app.last_launched_uuids(), strings(&[B]));
    assert_eq!(view_of(&app, "G-INNER"), view(2, 2, &[A, B]));
}

// =====================================================================================
// Overlap: two copies of one sound
// =====================================================================================

#[test]
fn overlap_two_copies_of_one_sound_are_two_instances() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![group("G", GroupMode::Combine, vec![sound(S)])],
        &random,
        Options::default(),
    );

    // S launched on its own, then through the group it lies in.
    app.play(S);
    let first = app.last_launch_ids()[0].clone();
    app.play("G");
    let second = app.last_launch_ids()[0].clone();
    assert_ne!(first, second, "each copy has an instance id of its own");
    assert_eq!(app.playing_instances(), strings(&[S, S]));
    assert_eq!(app.playing_instance_count(S), 2);
    assert_eq!(app.audio.batches().len(), 2);

    // One copy ending says nothing about the other.
    let mark = app.mark();
    app.ended(&first);
    assert_eq!(app.playing_instances(), strings(&[S]));
    assert_eq!(app.playing_instance_count(S), 1);
    assert_eq!(app.stops_since(mark), Vec::<String>::new());
    app.ended(&second);
    assert_eq!(app.playing_instances(), Vec::<String>::new());
    assert_eq!(app.stops_since(mark), strings(&[S]));

    // Stopping the sound stops every copy of it, and only those.
    app.play(S);
    let third = app.last_launch_ids()[0].clone();
    app.play("G");
    let fourth = app.last_launch_ids()[0].clone();
    app.stop(S);
    assert_eq!(app.playing_instances(), Vec::<String>::new());
    assert_eq!(
        app.audio.stopped_instances(),
        vec![third.0, fourth.0],
        "the audio engine is asked to stop both copies, by instance id"
    );
}

// =====================================================================================
// commit_started_launches()
// =====================================================================================

#[test]
fn commit_started_launches_commits_only_what_started() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![
            group("G-SEQ", GroupMode::Sequence, sounds(&[A, B, C])),
            group("G-SHUF", GroupMode::Shuffle, sounds(&[X, Y])),
            sound(S0),
        ],
        &random,
        Options::default(),
    );
    random.queue([0.0]); // The shuffle cycle [Y, X].

    app.play("G-SEQ"); // Never confirmed.
    let id_a = app.launch_id_of(A);
    app.play("G-SHUF");
    let id_y = app.launch_id_of(Y);
    app.started(&id_y);
    app.play(S0);
    let id_s = app.launch_id_of(S0);
    app.started(&id_s);
    assert!(
        !app.engine.take_state_changes(),
        "a launch alone persists nothing"
    );

    app.engine.commit_started_launches();
    let state = app.engine.playback_state();
    assert!(
        !state.groups.contains_key("G-SEQ"),
        "an unconfirmed launch is left out"
    );
    assert_eq!(
        state.groups.get("G-SHUF"),
        Some(&GroupProgress {
            mode: GroupMode::Shuffle,
            child_uuids: strings(&[X, Y]),
            sequence_index: -1,
            shuffle_order: strings(&[Y, X]),
            shuffle_index: 1,
            last_choice_uuid: Some(Y.to_owned()),
        }),
        "a launch that started is committed, copy of the cycle included"
    );
    assert!(
        !state.groups.contains_key(S0),
        "a sound has no progress to commit"
    );
    assert!(app.engine.take_state_changes(), "the state has to be saved");
    assert!(!app.engine.take_state_changes(), "and only once");

    // A late confirmation counts from then on.
    app.started(&id_a);
    app.engine.commit_started_launches();
    let state = app.engine.playback_state();
    assert_eq!(state.groups["G-SEQ"].sequence_index, 0);
    assert_eq!(state.groups["G-SEQ"].last_choice_uuid.as_deref(), Some(A));
    assert!(app.engine.take_state_changes());

    // Settled launches are not committed twice.
    app.ended(&id_s);
    assert!(
        !app.engine.take_state_changes(),
        "the copy of a sound settles nothing"
    );
}

// =====================================================================================
// What a launch hands to the audio engine and to the UI
// =====================================================================================

fn sized(uuid: &str, volume: f64) -> BaseData {
    BaseData {
        uuid: uuid.to_owned(),
        name: uuid.to_owned(),
        volume,
        keys: Vec::new(),
    }
}

#[test]
fn a_launch_hands_the_audio_engine_what_it_needs() {
    let random = ScriptedRandom::new();
    let mut app = App::start(
        vec![SoundboardData {
            base: sized(BOARD, 0.5),
            linked_folder: None,
            children: vec![PlayableNode::Group(GroupData {
                base: sized("G", 0.8),
                children: vec![
                    PlayableNode::Sound(SoundData {
                        base: sized(A, 0.5),
                        path: PathBuf::from("C:/audio/A.mp3"),
                    }),
                    PlayableNode::Sound(SoundData {
                        base: sized(B, 1.0),
                        path: PathBuf::from("C:/audio/B.mp3"),
                    }),
                ],
                mode: GroupMode::Combine,
                busy_policy: GroupBusyPolicy::App,
                progress: None,
            })],
        }],
        random,
        Options::default(),
    );
    let mut settings = SettingsData {
        secondary_device: "device-2".to_owned(),
        secondary_device_volume: 0.25,
        ..SettingsData::default()
    };
    settings
        .quick_action_states
        .insert(ActionName::ToggleSoundLooping, true);
    app.engine.set_settings(&settings);

    let mark = app.mark();
    app.engine
        .play(&app.boards, "G", true)
        .expect("the launch starts");

    let batches = app.audio.batches();
    assert_eq!(batches.len(), 1);
    let batch = &batches[0];
    assert!(batch.looped);
    assert_eq!(batch.targets, OutputTargets::from_settings(&settings));
    let volumes: Vec<(String, std::path::PathBuf, f32)> = batch
        .items
        .iter()
        .map(|item| (item.uuid.0.clone(), item.path.clone(), item.volume))
        .collect();
    assert_eq!(
        volumes,
        vec![
            (
                A.to_owned(),
                PathBuf::from("C:/audio/A.mp3"),
                (0.5 * 0.8 * 0.5) as f32
            ),
            (
                B.to_owned(),
                PathBuf::from("C:/audio/B.mp3"),
                (0.5 * 0.8 * 1.0) as f32
            ),
        ],
        "each sound with its file and the volume of its whole branch"
    );

    // The UI learns the same copies, with the devices, the loop and the soft error flag.
    let events = app.events_since(mark);
    assert_eq!(
        names(&events),
        vec!["groupProgressChanged", "play", "playing"]
    );
    let plays = app.events_named_since(mark, "play");
    let [AppEvent::Play(args)] = plays.as_slice() else {
        unreachable!("one play event")
    };
    assert!(args.soft_error);
    assert!(args.data.loops);
    assert_eq!(
        args.data.sounds, batch.items,
        "the copies the engine started"
    );
    assert_eq!(
        args.data.devices,
        vec![
            AudioDeviceConfig {
                id: "default".to_owned(),
                volume: 1.0
            },
            AudioDeviceConfig {
                id: "device-2".to_owned(),
                volume: 0.25
            },
        ]
    );
    assert_eq!(
        app.events_named_since(mark, "playing"),
        vec![AppEvent::Playing(strings(&[BOARD, "G", A, B]))]
    );
}

/// Where a launch plays is read from the settings at each launch: the output devices picked in
/// the settings play from the next launch on, and from the one after a change again.
#[test]
fn the_devices_of_a_launch_are_read_from_the_settings_at_each_launch() {
    let random = ScriptedRandom::new();
    let mut app = start(vec![sound(A)], &random, Options::default());
    app.engine
        .play(&app.boards, A, false)
        .expect("the launch starts");
    assert_eq!(
        app.audio.batches()[0].targets,
        OutputTargets::from_settings(&SettingsData::default())
    );

    // Another main device, and a secondary one, each with a volume of its own.
    let mut settings = SettingsData {
        main_device: "headphones".to_owned(),
        main_device_volume: 0.6,
        secondary_device: "cable".to_owned(),
        secondary_device_volume: 0.3,
        ..SettingsData::default()
    };
    app.engine.set_settings(&settings);
    app.engine
        .play(&app.boards, A, false)
        .expect("the launch starts");
    assert_eq!(
        app.audio.batches()[1].targets,
        OutputTargets::from_settings(&settings)
    );

    // The secondary device switched off: the next launch goes to the main one alone.
    settings.secondary_device = String::new();
    app.engine.set_settings(&settings);
    app.engine
        .play(&app.boards, A, false)
        .expect("the launch starts");
    assert_eq!(
        app.audio.batches()[2].targets,
        OutputTargets::from_settings(&settings)
    );
    assert!(app.audio.batches()[2].targets.secondary.is_none());
}

#[test]
fn a_refused_batch_unwinds_the_launch() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![group("G-SEQ", GroupMode::Sequence, sounds(&[A, B]))],
        &random,
        Options::default(),
    );
    app.audio.refuse_batches(true);

    let mark = app.mark();
    let error = app.engine.play(&app.boards, "G-SEQ", false).unwrap_err();
    assert!(matches!(error, CoreError::Audio(_)), "{error}");

    // Nothing plays, the keys are not held, and the variant is not consumed.
    assert_eq!(app.playing_instances(), Vec::<String>::new());
    assert!(!app.engine.is_ptt_held());
    assert_eq!(app.input.held(), 0);
    assert_eq!(
        view_of(&app, "G-SEQ"),
        view(0, 2, &[]),
        "the progress is rolled back"
    );
    assert_eq!(
        app.engine.playback_state().groups["G-SEQ"],
        fresh_snapshot(GroupMode::Sequence, &[A, B]),
        "the rollback is persisted"
    );
    assert!(app.engine.take_state_changes());
    assert_eq!(
        names(&app.events_since(mark)),
        vec![
            "groupProgressChanged",
            "play",
            "playing",
            "playbackEvent",
            "groupProgressChanged",
            "notPlaying",
            "stop",
        ],
        "the UI sees the launch, its failure, and the rollback"
    );
    assert_eq!(
        app.events_named_since(mark, "notPlaying"),
        vec![AppEvent::NotPlaying(strings(&[BOARD, "G-SEQ", A]))]
    );

    // Once the audio engine is back, the launch goes through.
    app.audio.refuse_batches(false);
    app.play("G-SEQ");
    assert_eq!(app.last_launched_uuids(), strings(&[A]));
    assert_eq!(app.playing_instances(), strings(&[A]));
}

// =====================================================================================
// Push to talk
// =====================================================================================

#[test]
fn push_to_talk_is_held_while_anything_plays_and_let_go_when_the_last_copy_ends() {
    let random = ScriptedRandom::new();
    let mut app = start(vec![sound(S0), sound(S1)], &random, Options::default());
    assert!(!app.engine.is_ptt_held());

    app.play(S0);
    let first = app.last_launch_ids()[0].clone();
    assert_eq!(app.input.held(), 1);
    assert_eq!(
        app.input.held_keys(),
        vec![vec![29, 57]],
        "the keys of the settings"
    );
    assert!(app.engine.is_ptt_held());

    app.play(S1);
    let second = app.last_launch_ids()[0].clone();
    assert_eq!(app.input.held(), 1, "one hold while anything plays");

    app.ended(&first);
    assert_eq!(app.input.released(), 0, "a copy still plays");
    assert!(app.engine.is_ptt_held());

    app.ended(&second);
    assert_eq!(app.input.released(), 1, "the last copy ended");
    assert_eq!(app.input.released_handles(), vec!["test-hold-1".to_owned()]);
    assert!(!app.engine.is_ptt_held());

    // And held again by the next launch.
    app.play(S0);
    assert_eq!(app.input.held(), 2);
    app.stop_all();
    assert_eq!(app.input.released(), 2);
}

#[test]
fn push_to_talk_stays_held_across_a_launch_that_replaces_what_plays() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![sound(S0), sound(S1)],
        &random,
        Options::new(false, false),
    );

    app.play(S0);
    app.play(S1); // Overlap off: S0 gives way.
    assert_eq!(app.playing_instances(), strings(&[S1]));
    assert_eq!(app.input.held(), 1);
    assert_eq!(
        app.input.released(),
        0,
        "the keys are not let go in between"
    );

    let second = app.last_launch_ids()[0].clone();
    app.ended(&second);
    assert_eq!(app.input.released(), 1);
}

#[test]
fn without_push_to_talk_keys_nothing_is_held() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![sound(S0)],
        &random,
        Options {
            ptt_keys: Vec::new(),
            ..Options::default()
        },
    );
    app.play_started(S0);
    assert_eq!(app.input.held(), 0);
    assert!(!app.engine.is_ptt_held());
    let instance = app.last_launch_ids()[0].clone();
    app.ended(&instance);
    assert_eq!(app.input.released(), 0);
}

#[test]
fn a_hold_that_fails_is_tried_again_at_the_next_change() {
    let random = ScriptedRandom::new();
    let mut app = start(vec![sound(S0), sound(S1)], &random, Options::default());
    app.input.refuse_holds(true);

    app.play(S0);
    assert!(
        !app.engine.is_ptt_held(),
        "the hold failed: the sound plays all the same"
    );
    assert_eq!(app.input.held(), 0);

    app.input.refuse_holds(false);
    app.play(S1);
    assert!(app.engine.is_ptt_held(), "the next change holds the keys");
    assert_eq!(app.input.held(), 1);
}

#[test]
fn dropping_the_engine_lets_the_push_to_talk_keys_go() {
    let random = ScriptedRandom::new();
    let mut app = start(vec![sound(S0)], &random, Options::default());
    app.play(S0);
    assert!(app.engine.is_ptt_held());
    let input = app.input.clone();

    drop(app);
    assert_eq!(input.released(), 1, "the keys must not stay down");
}

// =====================================================================================
// What becomes of the progress while the user edits the soundboards
// =====================================================================================

#[test]
fn a_mode_change_clears_the_progress_and_a_rename_or_a_volume_change_does_not() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![group("G-SHUF", GroupMode::Shuffle, sounds(&[A, B, C]))],
        &random,
        Options::default(),
    );
    random.queue([0.0, 0.0]); // The cycle [B, C, A].
    app.play("G-SHUF");
    assert_eq!(view_of(&app, "G-SHUF"), view(1, 3, &[B]));
    let version = app.progress_version_of("G-SHUF");

    let mark = app.mark();
    app.rename("G-SHUF", "Renamed");
    app.edit_base("G-SHUF", |base| base.volume = 0.5);
    app.edit_base("G-SHUF", |base| base.keys = vec![29]);
    assert_eq!(app.name_of("G-SHUF"), "Renamed");
    assert_eq!(
        view_of(&app, "G-SHUF"),
        view(1, 3, &[B]),
        "the progress stays"
    );
    assert_eq!(
        app.progress_version_of("G-SHUF"),
        version,
        "none of it is a change"
    );
    assert!(
        app.events_since(mark).is_empty(),
        "and nothing is reported or persisted"
    );

    // Another mode returns the group to the state before its first launch.
    let mark = app.mark();
    app.set_mode("G-SHUF", GroupMode::Sequence);
    assert_eq!(
        view_of(&app, "G-SHUF"),
        view(0, 3, &[]),
        "a mode change clears the progress"
    );
    assert_eq!(
        app.events_since(mark),
        vec![AppEvent::GroupProgressChanged(
            ms_core::models::GroupProgressView {
                group_uuid: "G-SHUF".to_owned(),
                played_count: 0,
                total_count: 3,
                played_child_uuids: Vec::new(),
            }
        )],
        "and is reported"
    );
    assert_eq!(
        app.engine.playback_state().groups["G-SHUF"],
        fresh_snapshot(GroupMode::Sequence, &[A, B, C]),
        "the cleared progress is what gets persisted"
    );
}

#[test]
fn a_group_that_is_gone_takes_its_progress_with_it() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![group("G", GroupMode::Sequence, sounds(&[A])), sound(S0)],
        &random,
        Options::default(),
    );
    app.play_started("G");
    let instance = app.last_launch_ids()[0].clone();
    app.ended(&instance);
    assert!(app.engine.playback_state().groups.contains_key("G"));
    app.engine.take_state_changes();

    // `removePlayable` / `unGroupGroup`: the group leaves the soundboard.
    app.remove_root("G");
    assert!(
        !app.engine.playback_state().groups.contains_key("G"),
        "its persisted progress goes with it"
    );
    assert!(
        app.engine.take_state_changes(),
        "the state file has to be rewritten"
    );
    assert!(app.engine.progress_view("G").is_none());
    assert_eq!(app.engine.test_history_len("G"), None);

    // Ungrouping an outer group drops the outer progress and leaves the nested one its own.
    let mut app = start(
        vec![group(
            "G-OUTER",
            GroupMode::Sequence,
            vec![
                group("G-INNER", GroupMode::Shuffle, sounds(&[A, B])),
                sound(C),
            ],
        )],
        &random,
        Options::default(),
    );
    random.queue([0.9]); // The inner cycle [A, B].
    app.play_started("G-OUTER"); // Outer -> inner -> A.
    let instance = app.last_launch_ids()[0].clone();
    app.ended(&instance);
    let state = app.engine.playback_state().clone();
    assert!(state.groups.contains_key("G-OUTER") && state.groups.contains_key("G-INNER"));

    app.ungroup_root("G-OUTER");
    assert_eq!(app.root_uuids(), strings(&["G-INNER", C]));
    let state = app.engine.playback_state();
    assert!(!state.groups.contains_key("G-OUTER"));
    assert!(
        state.groups.contains_key("G-INNER"),
        "the nested group still exists"
    );
    assert_eq!(
        view_of(&app, "G-INNER"),
        view(1, 2, &[A]),
        "and keeps its cycle"
    );

    // A group that leaves without being stopped while one of its copies plays leaves nothing
    // behind either.
    let mut app = start(
        vec![group("G", GroupMode::Sequence, sounds(&[A, B]))],
        &random,
        Options::default(),
    );
    app.play("G"); // A plays, not confirmed.
    app.remove_root("G");
    assert!(app.engine.playback_state().groups.is_empty());
    assert_eq!(
        app.engine.test_pending_launch_count(),
        0,
        "nothing is tracked for it anymore"
    );
    assert_eq!(app.engine.test_history_len("G"), None);
    // Its copy goes on playing until the audio engine reports it.
    app.ended(&app.last_launch_ids()[0]);
    assert!(
        app.engine.playback_state().groups.is_empty(),
        "the gone group is not resurrected"
    );
}

#[test]
fn a_copy_with_fresh_uuids_starts_its_own_cycle() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![group("G", GroupMode::Shuffle, sounds(&[A, B]))],
        &random,
        Options::default(),
    );
    random.queue([0.9]);
    app.play("G"); // [A, B]: A.
    assert_eq!(app.last_launched_uuids(), strings(&[A]));

    // The copy the storage layer makes has fresh uuids, for the group and for its sounds.
    app.add_root(group("G-COPY", GroupMode::Shuffle, sounds(&["A2", "B2"])));
    assert_eq!(
        view_of(&app, "G-COPY"),
        view(0, 2, &[]),
        "the copy starts fresh"
    );
    assert_eq!(
        view_of(&app, "G"),
        view(1, 2, &[A]),
        "the original keeps its cycle"
    );

    random.queue([0.0]); // [B2, A2].
    app.play("G-COPY");
    assert_eq!(app.last_launched_uuids(), strings(&["B2"]));
    app.play("G"); // The original goes on with what is left of its own cycle.
    assert_eq!(app.last_launched_uuids(), strings(&[B]));
}

#[test]
fn stale_saved_progress_is_dropped_when_the_engine_meets_the_group() {
    let random = ScriptedRandom::new();
    let mut state = PlaybackStateData::default();
    state.groups.insert(
        "G-SEQ".to_owned(),
        GroupProgress {
            mode: GroupMode::Sequence,
            child_uuids: strings(&[A, B, C]),
            sequence_index: 2,
            shuffle_order: Vec::new(),
            shuffle_index: 0,
            last_choice_uuid: Some(C.to_owned()),
        },
    );
    state.groups.insert(
        "G-GONE".to_owned(),
        fresh_snapshot(GroupMode::Sequence, &[A]),
    );
    // Between the sessions the third sound was removed.
    let mut app = App::restart(
        vec![board(
            BOARD,
            vec![group("G-SEQ", GroupMode::Sequence, sounds(&[A, B]))],
        )],
        random,
        Options::default(),
        &state,
    );

    assert_eq!(
        view_of(&app, "G-SEQ"),
        view(0, 2, &[]),
        "the saved progress does not fit anymore: the group starts over"
    );
    let state = app.engine.playback_state();
    assert!(
        !state.groups.contains_key("G-SEQ"),
        "the stale entry is dropped"
    );
    assert!(
        !state.groups.contains_key("G-GONE"),
        "and so is the entry of a group that does not exist anymore"
    );
    assert!(
        app.engine.take_state_changes(),
        "the state file has to be rewritten"
    );
}

#[test]
fn moving_a_playing_sound_updates_the_playing_ancestors() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![
            group("G1", GroupMode::Combine, vec![sound(A)]),
            group("G2", GroupMode::Combine, Vec::new()),
            sound(S0),
        ],
        &random,
        Options::default(),
    );
    app.play_started("G1");
    assert_eq!(
        app.events_named_since(0, "playing"),
        vec![AppEvent::Playing(strings(&[BOARD, "G1", A]))]
    );

    // `copyOrMove` into another group while the sound plays (`notifyMove`).
    let mark = app.mark();
    app.move_into(A, "G2", 0);
    let events = app.events_since(mark);
    assert_eq!(
        names(&events),
        vec![
            "notPlaying",
            "playing",
            "groupProgressChanged",
            "groupProgressChanged"
        ],
        "the ancestors first, then the progress of the two groups"
    );
    assert_eq!(events[0], AppEvent::NotPlaying(strings(&["G1"])));
    assert_eq!(events[1], AppEvent::Playing(strings(&["G2"])));
    assert_eq!(view_of(&app, "G1"), view(0, 0, &[]));
    assert_eq!(view_of(&app, "G2"), view(0, 1, &[]));

    // When the sound ends, it is the new ancestors that stop playing.
    let instance = app.last_launch_ids()[0].clone();
    let mark = app.mark();
    app.ended(&instance);
    assert_eq!(
        app.events_since(mark),
        vec![
            AppEvent::NotPlaying(strings(&[BOARD, "G2", A])),
            AppEvent::Stop(ms_core::playback::PlayableUuid(A.to_owned())),
        ]
    );
}

// =====================================================================================
// What a launch may not consume
// =====================================================================================

/// Where the fork's `getDirectPlayables()` throws on a nested group that is empty, it had
/// already moved the cursor of the outer group. Here the launch consumes nothing, like a
/// start that fails.
#[test]
fn an_empty_nested_group_leaves_the_progress_where_it_was() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![group(
            "G-OUTER",
            GroupMode::Sequence,
            vec![group("G-EMPTY", GroupMode::Combine, Vec::new()), sound(C)],
        )],
        &random,
        Options::default(),
    );
    let version = app.progress_version_of("G-OUTER");
    let version_run = app.run_version_of("G-OUTER");

    let mark = app.mark();
    app.play("G-OUTER");
    assert_eq!(
        app.events_since(mark),
        vec![AppEvent::PlayError("The group is empty.".to_owned())]
    );
    assert_eq!(app.playing_instances(), Vec::<String>::new());
    assert_eq!(view_of(&app, "G-OUTER"), view(0, 2, &[]));
    // Taking the choice back counts as a change too, as it does for a start that fails, and
    // the run generation stays what the consumption made of it.
    assert_eq!(app.progress_version_of("G-OUTER"), version + 2);
    assert_eq!(app.run_version_of("G-OUTER"), version_run + 1);

    // It stays that way until the nested group has something to play.
    app.play("G-OUTER");
    assert_eq!(view_of(&app, "G-OUTER"), view(0, 2, &[]));
    app.add_child("G-EMPTY", sound(A));
    app.play("G-OUTER");
    assert_eq!(app.last_launched_uuids(), strings(&[A]));
    assert_eq!(view_of(&app, "G-OUTER"), view(1, 2, &[]));
}

// =====================================================================================
// Stopping, and what is not found
// =====================================================================================

#[test]
fn stopping_stops_the_copies_that_are_asked_for_and_no_others() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![group("G", GroupMode::Combine, sounds(&[A, B])), sound(S0)],
        &random,
        Options::default(),
    );
    app.play_started("G"); // A and B.
    let id_a = app.launch_id_of(A);
    let id_b = app.launch_id_of(B);
    app.play_started(S0);
    assert_eq!(app.playing_instances(), strings(&[A, B, S0]));

    // A sound: its own copies.
    let mark = app.mark();
    app.stop(A);
    assert_eq!(app.playing_instances(), strings(&[B, S0]));
    assert_eq!(app.audio.stopped_instances(), vec![id_a.0.clone()]);
    assert_eq!(app.stops_since(mark), strings(&[A]));
    assert_eq!(app.input.released(), 0, "two sounds still play");

    // A group: the sounds nested in it, nothing else.
    app.stop("G");
    assert_eq!(app.playing_instances(), strings(&[S0]));
    assert_eq!(app.audio.stopped_instances(), vec![id_a.0, id_b.0]);
    assert_eq!(app.stops_since(mark), strings(&[A, B]));
    assert_eq!(app.input.released(), 0);

    // Everything.
    app.stop_all();
    assert_eq!(app.playing_instances(), Vec::<String>::new());
    assert_eq!(app.audio.stop_all_calls(), 1);
    assert_eq!(app.stops_since(mark), strings(&[A, B, S0]));
    assert_eq!(app.input.released(), 1);
    assert!(!app.engine.is_ptt_held());

    // Stopping what does not play is not a call to the audio engine.
    app.stop_all();
    app.stop(A);
    assert_eq!(app.audio.stop_all_calls(), 1);
    assert_eq!(app.audio.stopped_instances().len(), 2);
}

#[test]
fn what_the_engine_does_not_know_is_not_found() {
    let random = ScriptedRandom::new();
    let mut app = start(vec![sound(S0)], &random, Options::default());
    let boards = app.boards.clone();

    assert!(matches!(
        app.engine.play(&boards, "no-such-playable", false),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        app.engine.stop(&boards, "no-such-playable"),
        Err(CoreError::NotFound(_))
    ));
    // Only a group has a progress to reset.
    assert!(matches!(
        app.engine.reset_progress(&boards, S0),
        Err(CoreError::NotFound(_))
    ));
    assert!(app.engine.progress_view("no-such-playable").is_none());
    assert!(app.events_since(0).is_empty(), "none of it reached the UI");
}

// =====================================================================================
// The playing events
// =====================================================================================

#[test]
fn playing_events_carry_the_ancestors_of_the_launched_playable() {
    let random = ScriptedRandom::new();
    let mut app = start(
        vec![group(
            "G-OUTER",
            GroupMode::Sequence,
            vec![
                group("G-INNER", GroupMode::Shuffle, sounds(&[A, B])),
                sound(C),
            ],
        )],
        &random,
        Options::default(),
    );
    random.queue([0.9]);

    app.play("G-OUTER"); // Outer -> inner -> A.
    assert_eq!(
        names(&app.events_since(0)),
        vec![
            "groupProgressChanged",
            "groupProgressChanged",
            "play",
            "playing"
        ]
    );
    // The launched playable with its own ancestors, then the sounds: as in the fork, the
    // groups the sounds were chosen through are not part of it.
    assert_eq!(
        app.events_named_since(0, "playing"),
        vec![AppEvent::Playing(strings(&[BOARD, "G-OUTER", A]))]
    );

    // When the sound ends, it is its whole place in the soundboard that stops playing.
    let instance = app.last_launch_ids()[0].clone();
    let mark = app.mark();
    app.ended(&instance);
    assert_eq!(names(&app.events_since(mark)), vec!["notPlaying", "stop"]);
    assert_eq!(
        app.events_named_since(mark, "notPlaying"),
        vec![AppEvent::NotPlaying(strings(&[
            BOARD, "G-OUTER", "G-INNER", A
        ]))]
    );
}

// =====================================================================================
// What the application may do with the engine
// =====================================================================================

/// The engine goes to the thread that owns the soundboards and receives the reports of the
/// audio engine, as the fork's `AudioManager` sits in the main process.
#[test]
fn the_engine_can_be_moved_to_the_thread_that_owns_it() {
    fn is_send<T: Send>() {}
    is_send::<crate::PlaybackEngine>();
}
