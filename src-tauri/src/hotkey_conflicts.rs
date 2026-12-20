//! The conflicts between the hotkeys: what a combination is taken by, and what Windows
//! refuses to register.
//!
//! A hotkey a form saves is an assignment of its own, and it is checked twice before it is
//! written. The rules of a global shortcut are [`ms_input::validate_new`]'s, and a
//! combination another assignment already holds refuses the save with its owner named —
//! refused, never moved: what the combination is taken by stays as it is. Both checks
//! compare at the chord the registration works with — the modifiers and the virtual-key
//! code — so a combination an older version saved under other keycodes is met all the same
//! (`ms_core::keys`), whatever numbers stand for it. What the checks read alone decides:
//! the push to talk keys are no trigger hotkey and take part in nothing, and the profiles
//! of old versions are loaded as they are, their combinations never asked of the new rules.

use ms_core::models::{ActionName, PlayableNode, SettingsData, SoundboardData};

use crate::ipc::{error_code, CommandError};

/// What a combination is taken by: the owner a conflict error names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HotkeyOwner {
    /// A quick action, by the keys of the settings.
    Action(ActionName),
    /// A soundboard, by its own keys.
    Soundboard { uuid: String, name: String },
    /// A sound or a group inside a soundboard.
    Playable {
        uuid: String,
        name: String,
        board: String,
    },
}

impl HotkeyOwner {
    /// What the owner is called, for the text of the error and the log.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Action(action) => format!("quick action \"{}\"", action.as_str()),
            Self::Soundboard { name, .. } => format!("soundboard \"{name}\""),
            Self::Playable { name, board, .. } => format!("\"{name}\" (soundboard \"{board}\")"),
        }
    }
}

/// The assignment a save is about to write, which never conflicts with itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HotkeyClaim {
    /// A playable being edited, by its uuid. What sits inside it is not part of the claim:
    /// a group is refused the combination its own sound holds.
    Playable(String),
    /// A soundboard being edited, by its uuid.
    Soundboard(String),
    /// A quick action a save of the settings writes, by its name.
    Action(ActionName),
}

/// The chord of `keys`, as the registration works with it; `None` for keys that stand for
/// no chord a registration could hold.
fn chord(keys: &[u32]) -> Option<(u32, u32)> {
    ms_input::chord(keys)
}

/// Whether `keys` hold the same chord as `target`: the same modifiers and the same key,
/// whatever numbers the versions saved them under.
fn holds(keys: &[u32], target: (u32, u32)) -> bool {
    chord(keys) == Some(target)
}

/// What `keys` are taken by: the first assignment that holds the same chord — the quick
/// actions first, then the soundboards and what sits inside them, in order and down the
/// tree, each node before its children. A combination no registration can hold (a key the
/// table does not know, a chord of two keys) is taken by nothing: two of those keep each
/// other company harmlessly.
pub(crate) fn find_conflict(
    settings: &SettingsData,
    soundboards: &[SoundboardData],
    claim: &HotkeyClaim,
    keys: &[u32],
) -> Option<HotkeyOwner> {
    let target = chord(keys)?;
    let enabled = settings.action_is_on(ActionName::ToggleKeybinds);
    for action in ActionName::ALL {
        if (!enabled && action != ActionName::ToggleKeybinds)
            || *claim == HotkeyClaim::Action(action)
        {
            continue;
        }
        if settings
            .quick_action_keys
            .get(&action)
            .is_some_and(|held| holds(held, target))
        {
            return Some(HotkeyOwner::Action(action));
        }
    }
    if !enabled {
        return None;
    }
    for board in soundboards {
        let excluded = matches!(claim, HotkeyClaim::Soundboard(uuid) if *uuid == board.base.uuid);
        if !excluded && holds(&board.base.keys, target) {
            return Some(HotkeyOwner::Soundboard {
                uuid: board.base.uuid.clone(),
                name: board.base.name.clone(),
            });
        }
        if let Some(owner) = playable_conflict(&board.children, target, claim, &board.base.name) {
            return Some(owner);
        }
    }
    None
}

/// The playables of a board that hold the chord, the groups inside them included. The
/// claimed playable itself is passed over; its children are not.
fn playable_conflict(
    children: &[PlayableNode],
    target: (u32, u32),
    claim: &HotkeyClaim,
    board: &str,
) -> Option<HotkeyOwner> {
    for child in children {
        let excluded = matches!(claim, HotkeyClaim::Playable(uuid) if *uuid == child.uuid());
        if !excluded && holds(child.keys(), target) {
            return Some(HotkeyOwner::Playable {
                uuid: child.uuid().to_owned(),
                name: child.base().name.clone(),
                board: board.to_owned(),
            });
        }
        if let PlayableNode::Group(group) = child {
            if let Some(owner) = playable_conflict(&group.children, target, claim, board) {
                return Some(owner);
            }
        }
    }
    None
}

/// Re-enabling checks all saved owners, without imposing new-key rules on old profiles.
pub(crate) fn check_activation(
    settings: &SettingsData,
    boards: &[SoundboardData],
) -> Result<(), CommandError> {
    let mut owners = std::collections::BTreeMap::new();
    let mut check = |keys: &[u32], owner: HotkeyOwner| -> Result<(), CommandError> {
        if let Some(key) = chord(keys) {
            if let Some(previous) = owners.insert(key, owner) {
                return Err(conflict_error(keys, &previous));
            }
        }
        Ok(())
    };
    for (&action, keys) in &settings.quick_action_keys {
        check(keys, HotkeyOwner::Action(action))?;
    }
    for board in boards {
        check(
            &board.base.keys,
            HotkeyOwner::Soundboard {
                uuid: board.base.uuid.clone(),
                name: board.base.name.clone(),
            },
        )?;
        let mut stack: Vec<_> = board.children.iter().collect();
        while let Some(node) = stack.pop() {
            if !node.keys().is_empty() {
                check(
                    node.keys(),
                    HotkeyOwner::Playable {
                        uuid: node.uuid().to_owned(),
                        name: node.base().name.clone(),
                        board: board.base.name.clone(),
                    },
                )?;
            }
            if let PlayableNode::Group(group) = node {
                stack.extend(&group.children);
            }
        }
    }
    Ok(())
}

/// The names of the keys of a combination, the way it is read ("Ctrl+K"). A code the table
/// does not know keeps its number.
pub(crate) fn key_names(keys: &[u32]) -> String {
    keys.iter()
        .map(|&code| ms_core::keys::key_name(code))
        .collect::<Vec<_>>()
        .join("+")
}

/// The rules of a new global assignment (`ms_input::validate_new`): what they refuse comes
/// back as the code of the error, which the window names in the language of the interface.
/// Old profiles are never asked of the rules: this is for what a form saves.
pub(crate) fn validate_new_hotkey(keys: &[u32]) -> Result<(), CommandError> {
    ms_input::validate_new(keys).map_err(|code| {
        CommandError::new(
            code,
            format!(
                "{} is not a combination the new global shortcuts take: {code}",
                key_names(keys)
            ),
            false,
        )
    })
}

/// The conflict of a save: a combination another assignment holds, the owner named.
pub(crate) fn conflict_error(keys: &[u32], owner: &HotkeyOwner) -> CommandError {
    CommandError::new(
        error_code::HOTKEY_CONFLICT,
        format!(
            "{} is already assigned to {}",
            key_names(keys),
            owner.describe()
        ),
        false,
    )
}

/// Windows refused the proposed registration. The previous assignment is retained.
/// Asking again — after the program that holds the key lets go of it — may make it.
pub(crate) fn unavailable_error(keys: &[u32]) -> CommandError {
    CommandError::new(
        error_code::HOTKEY_UNAVAILABLE,
        format!(
            "{} could not be registered: Windows refused it",
            key_names(keys)
        ),
        true,
    )
}

/// Whether the chord of `keys` is one Windows would not register, of the assignments the
/// last refresh of the registrations reported. The chord decides, not the numbers: a
/// combination reported under the keycodes of another version is still the same key.
pub(crate) fn is_unavailable(unavailable: &[Vec<u32>], keys: &[u32]) -> bool {
    let Some(target) = chord(keys) else {
        return false;
    };
    unavailable.iter().any(|held| holds(held, target))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ms_core::models::{BaseData, GroupBusyPolicy, GroupData, GroupMode, SoundData};

    use super::*;

    const CTRL: u32 = 29;
    const K: u32 = 37;
    const SPACE: u32 = 57;
    const END: u32 = 207;
    const NUMPAD_END: u32 = 61007;

    fn base(uuid: &str, keys: &[u32]) -> BaseData {
        BaseData {
            uuid: uuid.to_owned(),
            name: uuid.to_owned(),
            volume: 1.0,
            keys: keys.to_vec(),
        }
    }

    fn sound(uuid: &str, keys: &[u32]) -> PlayableNode {
        PlayableNode::Sound(SoundData {
            base: base(uuid, keys),
            path: PathBuf::from(format!("C:/audio/{uuid}.mp3")),
        })
    }

    fn group(uuid: &str, keys: &[u32], children: Vec<PlayableNode>) -> PlayableNode {
        PlayableNode::Group(GroupData {
            base: base(uuid, keys),
            children,
            mode: GroupMode::Sequence,
            busy_policy: GroupBusyPolicy::App,
            progress: None,
        })
    }

    fn board(uuid: &str, keys: &[u32], children: Vec<PlayableNode>) -> SoundboardData {
        SoundboardData {
            base: base(uuid, keys),
            linked_folder: None,
            children,
        }
    }

    fn settings(keys: impl IntoIterator<Item = (ActionName, Vec<u32>)>) -> SettingsData {
        SettingsData {
            quick_action_keys: keys.into_iter().collect(),
            ..SettingsData::default()
        }
    }

    fn taken_by(
        settings: &SettingsData,
        boards: &[SoundboardData],
        claim: &HotkeyClaim,
        keys: &[u32],
    ) -> Option<HotkeyOwner> {
        find_conflict(settings, boards, claim, keys)
    }

    #[test]
    fn a_combination_is_taken_by_the_sound_that_holds_it() {
        let boards = vec![board(
            "Board",
            &[],
            vec![sound("a", &[CTRL, K]), sound("b", &[])],
        )];
        let owner = taken_by(
            &settings([]),
            &boards,
            &HotkeyClaim::Playable("b".to_owned()),
            &[CTRL, K],
        )
        .unwrap();
        assert_eq!(
            owner,
            HotkeyOwner::Playable {
                uuid: "a".to_owned(),
                name: "a".to_owned(),
                board: "Board".to_owned()
            }
        );
        assert_eq!(owner.describe(), "\"a\" (soundboard \"Board\")");
    }

    #[test]
    fn the_chord_decides_whatever_codes_stood_for_it() {
        // Numpad End as an older version saved it (61007), and the dedicated End key
        // (207): one virtual-key code to the registration, so one assignment only.
        let boards = vec![board("Board", &[], vec![sound("end", &[NUMPAD_END])])];
        assert_eq!(
            taken_by(
                &settings([]),
                &boards,
                &HotkeyClaim::Playable("new".to_owned()),
                &[END],
            )
            .unwrap()
            .describe(),
            "\"end\" (soundboard \"Board\")"
        );
        let boards = vec![board("Board", &[], vec![sound("end", &[END])])];
        assert!(taken_by(
            &settings([]),
            &boards,
            &HotkeyClaim::Playable("new".to_owned()),
            &[NUMPAD_END],
        )
        .is_some());
    }

    #[test]
    fn the_claim_is_passed_over_and_its_children_are_not() {
        // A group bound to what its own sound is bound to is a conflict all the same:
        // the group's own claim is passed over, the sound's is not.
        let boards = vec![board(
            "Board",
            &[],
            vec![group(
                "g",
                &[SPACE],
                vec![sound("c", &[SPACE]), sound("d", &[])],
            )],
        )];
        let owner = taken_by(
            &settings([]),
            &boards,
            &HotkeyClaim::Playable("g".to_owned()),
            &[SPACE],
        )
        .unwrap();
        assert_eq!(
            owner,
            HotkeyOwner::Playable {
                uuid: "c".to_owned(),
                name: "c".to_owned(),
                board: "Board".to_owned()
            }
        );

        // What nobody holds conflicts with nothing, the claim included.
        assert!(taken_by(
            &settings([]),
            &boards,
            &HotkeyClaim::Playable("g".to_owned()),
            &[CTRL, K],
        )
        .is_none());
    }

    #[test]
    fn soundboards_and_quick_actions_hold_their_own() {
        let boards = vec![board("Board", &[K], vec![sound("a", &[])])];
        // The keys of the soundboard itself, and of a quick action.
        assert!(matches!(
            taken_by(
                &settings([]),
                &boards,
                &HotkeyClaim::Playable("new".to_owned()),
                &[K],
            ),
            Some(HotkeyOwner::Soundboard { name, .. }) if name == "Board"
        ));
        let owner = taken_by(
            &settings([(ActionName::StopSounds, vec![SPACE])]),
            &[],
            &HotkeyClaim::Playable("new".to_owned()),
            &[SPACE],
        )
        .unwrap();
        assert_eq!(
            owner,
            HotkeyOwner::Action(ActionName::StopSounds),
            "{}",
            owner.describe()
        );

        // The claimed action does not stand in its own way.
        assert!(taken_by(
            &settings([(ActionName::StopSounds, vec![SPACE])]),
            &[],
            &HotkeyClaim::Action(ActionName::StopSounds),
            &[SPACE],
        )
        .is_none());

        // The claimed soundboard does not either.
        assert!(taken_by(
            &settings([]),
            &boards,
            &HotkeyClaim::Soundboard("Board".to_owned()),
            &[K],
        )
        .is_none());
    }

    #[test]
    fn the_first_owner_in_order_is_named() {
        // Quick actions come first, then the boards, each node before its children.
        let boards = vec![
            board("First", &[], vec![sound("a", &[K])]),
            board("Second", &[], vec![sound("b", &[K])]),
        ];
        let owner = taken_by(
            &settings([(ActionName::ToggleKeybinds, vec![K])]),
            &boards,
            &HotkeyClaim::Playable("new".to_owned()),
            &[K],
        )
        .unwrap();
        assert_eq!(owner, HotkeyOwner::Action(ActionName::ToggleKeybinds));

        let owner = taken_by(
            &settings([]),
            &boards,
            &HotkeyClaim::Playable("new".to_owned()),
            &[K],
        )
        .unwrap();
        assert_eq!(
            owner,
            HotkeyOwner::Playable {
                uuid: "a".to_owned(),
                name: "a".to_owned(),
                board: "First".to_owned()
            }
        );
    }

    #[test]
    fn empty_and_unregistrable_keys_are_taken_by_nothing() {
        let boards = vec![board("Board", &[], vec![sound("a", &[CTRL, K])])];
        assert!(taken_by(
            &settings([]),
            &boards,
            &HotkeyClaim::Playable("new".to_owned()),
            &[],
        )
        .is_none());
        // A key the table does not know: no chord, so no conflict with another such.
        let boards = vec![board("Board", &[], vec![sound("a", &[60000])])];
        assert!(taken_by(
            &settings([]),
            &boards,
            &HotkeyClaim::Playable("new".to_owned()),
            &[60000],
        )
        .is_none());
    }

    #[test]
    fn the_errors_name_the_keys_and_the_owner() {
        let error = conflict_error(&[CTRL, K], &HotkeyOwner::Action(ActionName::StopSounds));
        assert_eq!(error.code, error_code::HOTKEY_CONFLICT);
        assert_eq!(
            error.message,
            "Ctrl+K is already assigned to quick action \"stopSounds\""
        );
        assert!(!error.retryable);

        let error = unavailable_error(&[CTRL, K]);
        assert_eq!(error.code, error_code::HOTKEY_UNAVAILABLE);
        assert_eq!(
            error.message,
            "Ctrl+K could not be registered: Windows refused it"
        );
        assert!(error.retryable, "asking again may make it");
    }

    #[test]
    fn what_was_reported_unavailable_is_recognized_by_its_chord() {
        let unavailable = vec![vec![NUMPAD_END]];
        assert!(is_unavailable(&unavailable, &[END]));
        assert!(is_unavailable(&unavailable, &[NUMPAD_END]));
        assert!(!is_unavailable(&unavailable, &[SPACE]));
        assert!(!is_unavailable(&[], &[END]));
        // Keys that stand for no chord are never among the refused ones.
        assert!(!is_unavailable(&unavailable, &[60000]));
    }
}
