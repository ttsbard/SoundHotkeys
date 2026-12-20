use super::*;

struct RefuseNumPadOne;

impl InputControl for RefuseNumPadOne {
    fn update(&self, _: &SettingsData, _: &[SoundboardData]) -> Vec<Vec<u32>> {
        vec![vec![79]]
    }

    fn stop(&self) {}
}

#[test]
fn renaming_a_sound_preserves_an_old_binding_even_if_it_is_invalid_today() {
    for old in [63, 61007, 123456] {
        let mut item = sound("old");
        item.base_mut().keys = vec![old];
        let mut h = Harness::with(vec![board("board", vec![item.clone()])]);
        item.base_mut().name = "renamed".into();
        h.core.edit_playable(&item).unwrap();
        let saved = h.storage.load_soundboards().unwrap().soundboards;
        assert_eq!(saved[0].children[0].keys(), [old]);
        assert_eq!(saved[0].children[0].base().name, "renamed");
    }
}

#[test]
fn a_windows_refusal_leaves_the_entire_sound_and_the_file_intact() {
    let mut before = sound("before");
    before.base_mut().keys = vec![29, 37];
    let boards = vec![board("board", vec![before.clone()])];
    let mut h = Harness::with(boards.clone());
    h.storage.save_soundboards(&boards).unwrap();
    h.core.control = Arc::new(RefuseNumPadOne);
    let mut edited = before;
    edited.base_mut().keys = vec![79];
    edited.base_mut().name = "uncommitted".into();
    let error = h.core.edit_playable(&edited).unwrap_err();
    assert_eq!(error.code, "hotkeyUnavailable");
    assert_eq!(h.core.soundboards, boards);
    assert_eq!(h.storage.load_soundboards().unwrap().soundboards, boards);
}

#[test]
fn an_existing_end_alias_blocks_a_command_but_leaves_the_digit_free() {
    let mut child = sound("nested");
    child.base_mut().keys = vec![61007];
    let mut h = Harness::with(vec![board(
        "board",
        vec![group("group", GroupMode::Sequence, vec![child])],
    )]);
    let patch = |code: u32| {
        json!({"quickActionKeys": {"stopSounds": [code]}})
            .as_object()
            .unwrap()
            .clone()
    };
    let error = h.core.save_settings(patch(207)).unwrap_err();
    assert_eq!(error.code, "hotkeyConflict");
    assert!(error.message.contains("nested"));
    h.core.save_settings(patch(79)).unwrap();
    assert_eq!(
        h.storage.load_settings().unwrap().quick_action_keys[&ActionName::StopSounds],
        [79]
    );
}

#[test]
fn new_assignments_obey_the_global_policy_even_when_ipc_bypasses_the_editor() {
    let mut h = Harness::new();
    for keys in [
        vec![63],
        vec![88],
        vec![42, 30],
        vec![42, 2],
        vec![42, 57],
        vec![42, 15],
        vec![42, 28],
        vec![29, 69],
    ] {
        let draft = json!({"quickActionKeys": {"stopSounds": keys}});
        assert!(
            h.core
                .save_settings(draft.as_object().unwrap().clone())
                .is_err(),
            "{keys:?}"
        );
        assert!(h.core.settings().quick_action_keys.is_empty());
    }
}

#[test]
fn disabled_owners_do_not_reserve_and_reactivation_checks_again() {
    let mut item = sound("old");
    item.base_mut().keys = vec![79];
    let mut h = Harness::with(vec![board("board", vec![item])]);
    h.core
        .run_quick_action(ActionName::ToggleKeybinds, false)
        .unwrap();
    let patch = json!({"quickActionKeys": {"stopSounds": [79]}});
    h.core
        .save_settings(patch.as_object().unwrap().clone())
        .unwrap();
    let error = h
        .core
        .run_quick_action(ActionName::ToggleKeybinds, false)
        .unwrap_err();
    assert_eq!(error.code, "hotkeyConflict");
    assert!(!h.core.settings().action_is_on(ActionName::ToggleKeybinds));
}

#[cfg(windows)]
#[test]
fn failed_write_restores_old_and_independent_registrations() {
    #[derive(Default)]
    struct Observed(Mutex<Vec<Vec<Vec<u32>>>>);
    impl InputControl for Observed {
        fn update(&self, _: &SettingsData, boards: &[SoundboardData]) -> Vec<Vec<u32>> {
            self.0.lock().unwrap().push(
                boards[0]
                    .children
                    .iter()
                    .map(|node| node.keys().to_vec())
                    .collect(),
            );
            Vec::new()
        }

        fn stop(&self) {}
    }
    let mut first = sound("a");
    let mut second = sound("b");
    first.base_mut().keys = vec![79];
    second.base_mut().keys = vec![29, 32];
    let mut h = Harness::with(vec![board("board", vec![first.clone(), second])]);
    let _locked = hold_library(&h);
    let observed = Arc::new(Observed::default());
    h.core.control = observed.clone();
    first.base_mut().keys = vec![80];
    assert_eq!(
        h.core.edit_playable(&first).unwrap_err().code,
        "library.saveFailed"
    );
    assert_eq!(
        *observed.0.lock().unwrap(),
        vec![vec![vec![80], vec![29, 32]], vec![vec![79], vec![29, 32]],]
    );
    assert_eq!(
        h.storage.load_soundboards().unwrap().soundboards,
        h.core.soundboards
    );
}
