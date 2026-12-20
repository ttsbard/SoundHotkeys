//! The hotkey dispatcher: the port of `src/main/keybindHandler.ts`.
//!
//! Every time a combination counts as pressed via WM_HOTKEY the handler checks it, in the
//! order of the fork:
//!
//! 1. The quick actions (`processActions`): the hotkeys of the actions while the hotkeys are
//!    on, and `toggleKeybinds` after them whatever their state — it is the one that turns the
//!    others back on.
//! 2. The soundboards (`processSoundboards`): a soundboard whose hotkey is the combination
//!    becomes the current one.
//! 3. The sounds and the groups of the current soundboard (`processSounds`), nested groups
//!    included.
//!
//! The last two steps only run while the hotkeys are on, as they stand after the step before: a
//! `toggleKeybinds` that just turned them on lets them run, one that just turned them off
//! stops them.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ms_core::{
    keys,
    models::{ActionName, PlayableNode, SettingsData, SoundboardData},
};

// =====================================================================================
// The target
// =====================================================================================

/// What the application does for the hotkeys: the `actionBindings`
/// (`src/main/quickActionBindings.ts`), `MS.setCurrentSoundboard` and `AudioManager.play` of
/// the fork. The hotkey dispatcher runs it, one hotkey at a time: nothing of it
/// should take long.
pub trait HotkeyTarget: Send + Sync {
    /// `actionBindings[action](action, true)`: a failure is not brought to the user. For the
    /// toggles, the application flips the flag in its settings and hands them back with
    /// [`HotkeyHandler::set_settings`]: what runs after in the same press sees them as they
    /// are now.
    fn run_quick_action(&self, action: ActionName);

    /// `MS.instance.setCurrentSoundboard(soundboard)`.
    fn set_current_soundboard(&self, uuid: &str);

    /// `audioManager.play(uuid, true)`: the sound or the group with the uuid.
    fn play(&self, uuid: &str);
}

// =====================================================================================
// The checks of the fork
// =====================================================================================

/// Enabled shortcuts requested by the current profile, before Windows registration.
pub fn requested_bindings(
    settings: &SettingsData,
    soundboards: &[SoundboardData],
) -> Vec<Vec<u32>> {
    fn collect(children: &[PlayableNode], out: &mut Vec<Vec<u32>>) {
        for child in children {
            out.push(child.keys().to_vec());
            if let PlayableNode::Group(group) = child {
                collect(&group.children, out);
            }
        }
    }
    let enabled = settings.action_is_on(ActionName::ToggleKeybinds);
    let mut out = Vec::new();
    for (action, chord) in &settings.quick_action_keys {
        if enabled || *action == ActionName::ToggleKeybinds {
            out.push(chord.clone());
        }
    }
    if enabled {
        for board in soundboards {
            out.push(board.base.keys.clone());
        }
        if let Some(board) = current_soundboard(settings, soundboards) {
            collect(&board.children, &mut out);
        }
    }
    out.retain(|keys| !keys.is_empty());
    out
}

/// The Win32 keys of a hotkey: what each of its keycodes stands for. `None` when one of them is
/// not a keycode: such a hotkey is off, as it never matched in the fork either.
fn win_keys(hotkey: &[u32]) -> Option<Vec<(u32, bool)>> {
    hotkey
        .iter()
        .map(|&code| keys::by_code(code).map(|key| (key.vk, key.extended)))
        .collect()
}

/// `Keys.equals`: the same keys, whatever the order. Compared as the Win32 keys the keycodes
/// stand for and not as the numbers, so that a hotkey is set off by its keys whatever version
/// of the fork saved them and whatever keycode the hook reports today (`ms_core::keys`). The
/// extended flag keeps apart the keys that share a virtual-key code: Right Control from Ctrl,
/// Numpad Enter from Return.
fn keys_equal(pressed: &[u32], hotkey: &[u32]) -> bool {
    let (Some(pressed), Some(hotkey)) = (win_keys(pressed), win_keys(hotkey)) else {
        return false;
    };
    pressed.len() == hotkey.len() && pressed.iter().all(|key| hotkey.contains(key))
}

/// `processActions`: the quick actions the combination sets off.
fn quick_actions(pressed: &[u32], settings: &SettingsData) -> Vec<ActionName> {
    let mut actions = Vec::new();
    // The hotkeys are off: only the special case below runs.
    if settings.action_is_on(ActionName::ToggleKeybinds) {
        for (action, hotkey) in &settings.quick_action_keys {
            // toggleKeybinds is the special case below.
            if *action != ActionName::ToggleKeybinds && keys_equal(pressed, hotkey) {
                actions.push(*action);
            }
        }
    }

    // Special case. This action is toggled even when keybinds are disabled.
    if settings
        .quick_action_keys
        .get(&ActionName::ToggleKeybinds)
        .is_some_and(|hotkey| keys_equal(pressed, hotkey))
    {
        actions.push(ActionName::ToggleKeybinds);
    }
    actions
}

/// `MS.instance.getCurrentSoundboard()`: the soundboard the settings have selected.
fn current_soundboard<'a>(
    settings: &SettingsData,
    soundboards: &'a [SoundboardData],
) -> Option<&'a SoundboardData> {
    soundboards.get(settings.selected_soundboard_index(soundboards))
}

/// `findChildrenRecursive` with `Keys.equals(kb, p.getKeys())`: the uuids of the playables with
/// the hotkey, down the tree, each before the children it contains.
fn playables_with(children: &[PlayableNode], pressed: &[u32], found: &mut Vec<String>) {
    for child in children {
        if keys_equal(pressed, child.keys()) {
            found.push(child.uuid().to_owned());
        }
        if let PlayableNode::Group(group) = child {
            playables_with(&group.children, pressed, found);
        }
    }
}

// =====================================================================================
// The handler
// =====================================================================================

/// What the handler reads when a hotkey is pressed, as the caches stand in the fork
/// (`SettingsCache.settings`, `SoundboardsCache.soundboards`).
#[derive(Debug, Default)]
struct View {
    settings: SettingsData,
    soundboards: Vec<SoundboardData>,
}

/// Checks every combination that counts as pressed against the hotkeys and runs what it sets
/// off through a [`HotkeyTarget`].
pub struct HotkeyHandler {
    target: Arc<dyn HotkeyTarget>,
    view: Mutex<View>,
}

impl HotkeyHandler {
    /// The handler on the settings and the soundboards as they are when the app starts.
    pub fn new(
        target: Arc<dyn HotkeyTarget>,
        settings: &SettingsData,
        soundboards: &[SoundboardData],
    ) -> Self {
        let handler = Self {
            target,
            view: Mutex::new(View::default()),
        };
        handler.set_settings(settings);
        handler.set_soundboards(soundboards);
        handler
    }

    /// The settings changed: the quick action hotkeys and whether they are on are read from
    /// here at the next press.
    pub fn set_settings(&self, settings: &SettingsData) {
        self.lock().settings = settings.clone();
    }

    /// The soundboards changed, or the app loaded them: the hotkeys of the soundboards and of
    /// their playables are read from here at the next press.
    pub fn set_soundboards(&self, soundboards: &[SoundboardData]) {
        self.lock().soundboards = soundboards.to_vec();
    }

    /// `handleKeybindPressed`: checks the combination and runs what it sets off, in the order
    /// of the fork. Each step reads the settings as the step before left them, so a
    /// `toggleKeybinds` is seen by the soundboards and the sounds that follow it.
    pub fn handle_keybind_pressed(&self, pressed: &[u32]) {
        for action in self.quick_actions(pressed) {
            self.target.run_quick_action(action);
        }
        if let Some(uuid) = self.soundboard_to_switch(pressed) {
            self.target.set_current_soundboard(&uuid);
        }
        for uuid in self.sounds_to_play(pressed) {
            self.target.play(&uuid);
        }
    }

    pub(crate) fn bindings(&self) -> (Vec<Vec<u32>>, bool, Option<(u32, u32)>) {
        let view = self.lock();
        (
            requested_bindings(&view.settings, &view.soundboards),
            view.settings.process_keys_on_release,
            crate::chord(&view.settings.ptt_keys),
        )
    }

    /// The quick actions of the press, resolved from a view that is let go before the target
    /// runs: the target hands new settings back.
    fn quick_actions(&self, pressed: &[u32]) -> Vec<ActionName> {
        let view = self.lock();
        quick_actions(pressed, &view.settings)
    }

    /// `processSoundboards`: the first soundboard whose hotkey is the combination, while the
    /// hotkeys are on.
    fn soundboard_to_switch(&self, pressed: &[u32]) -> Option<String> {
        let view = self.lock();
        if !view.settings.action_is_on(ActionName::ToggleKeybinds) {
            return None;
        }
        view.soundboards
            .iter()
            .find(|soundboard| keys_equal(pressed, &soundboard.base.keys))
            .map(|soundboard| soundboard.base.uuid.clone())
    }

    /// `processSounds`: what there is to play in the current soundboard, while the hotkeys
    /// are on.
    fn sounds_to_play(&self, pressed: &[u32]) -> Vec<String> {
        let view = self.lock();
        if !view.settings.action_is_on(ActionName::ToggleKeybinds) {
            return Vec::new();
        }
        let mut found = Vec::new();
        if let Some(soundboard) = current_soundboard(&view.settings, &view.soundboards) {
            playables_with(&soundboard.children, pressed, &mut found);
        }
        found
    }

    fn lock(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Weak;

    use ms_core::models::{BaseData, GroupBusyPolicy, GroupData, GroupMode, SoundData};

    use super::*;

    // The keycodes of the tests.
    const A: u32 = 30;
    const B: u32 = 31;
    const CTRL: u32 = 29;
    const SPACE: u32 = 57;
    const F1: u32 = 59;
    const F12: u32 = 88;

    /// What the application was asked to do, in order.
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Call {
        Action(ActionName),
        Switch(String),
        Play(String),
    }

    /// `Call::Switch(uuid)`, for the expectations.
    fn switch(uuid: &str) -> Call {
        Call::Switch(uuid.to_owned())
    }

    /// `Call::Play(uuid)`, for the expectations.
    fn play(uuid: &str) -> Call {
        Call::Play(uuid.to_owned())
    }

    /// An application that only records what the hotkeys make it do.
    #[derive(Debug, Default)]
    struct RecordingTarget(Mutex<Vec<Call>>);

    #[cfg(windows)]
    #[test]
    fn windows_reserves_only_the_configured_shortcut_and_releases_it_for_recording() {
        use crate::Win32Input;
        use ms_core::ports::InputBackend;
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        fn available(vk: u32) -> bool {
            // SAFETY: the probe is owned and removed on the same test thread.
            unsafe {
                if RegisterHotKey(None, 400, MOD_CONTROL | MOD_SHIFT, vk).is_err() {
                    return false;
                }
                UnregisterHotKey(None, 400).unwrap();
                true
            }
        }
        let mut settings = SettingsData::default();
        settings.quick_action_keys.clear();
        settings
            .quick_action_keys
            .insert(ActionName::ToggleKeybinds, vec![29, 42, 107]);
        let handler = Arc::new(HotkeyHandler::new(
            Arc::new(RecordingTarget::default()),
            &settings,
            &[],
        ));
        assert!(available(0x87));
        let input = Win32Input::new(handler).unwrap();
        assert!(!available(0x87));
        assert!(available(0x86));
        let session = input.start_recording().unwrap();
        assert!(available(0x87));
        input.stop_recording(&session.session_id);
        assert!(!available(0x87));
        drop(input);
        assert!(available(0x87));
    }

    impl HotkeyTarget for RecordingTarget {
        fn run_quick_action(&self, action: ActionName) {
            self.0.lock().unwrap().push(Call::Action(action));
        }

        fn set_current_soundboard(&self, uuid: &str) {
            self.0.lock().unwrap().push(Call::Switch(uuid.to_owned()));
        }

        fn play(&self, uuid: &str) {
            self.0.lock().unwrap().push(Call::Play(uuid.to_owned()));
        }
    }

    impl RecordingTarget {
        /// What it was asked to do since the last look.
        fn calls(&self) -> Vec<Call> {
            std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
        }
    }

    /// An application like the fork's: what a hotkey changes — a toggle, a switch of
    /// soundboard — it saves, and the handler reads it from there.
    struct App {
        handler: std::sync::OnceLock<Weak<HotkeyHandler>>,
        settings: Mutex<SettingsData>,
        soundboards: Mutex<Vec<SoundboardData>>,
        calls: Mutex<Vec<Call>>,
    }

    impl App {
        /// Boots the application on the settings and the soundboards: the application, and the
        /// handler that drives it.
        fn start(
            settings: SettingsData,
            soundboards: Vec<SoundboardData>,
        ) -> (Arc<Self>, Arc<HotkeyHandler>) {
            let app = Arc::new(Self {
                handler: std::sync::OnceLock::new(),
                settings: Mutex::new(settings.clone()),
                soundboards: Mutex::new(soundboards.clone()),
                calls: Mutex::new(Vec::new()),
            });
            let handler = Arc::new(HotkeyHandler::new(app.clone(), &settings, &soundboards));
            let _ = app.handler.set(Arc::downgrade(&handler));
            (app, handler)
        }

        /// `settingsCache.save()`: the settings as they stand now are what the handler reads.
        fn save_settings(&self) {
            let settings = self.settings.lock().unwrap().clone();
            if let Some(handler) = self.handler.get().and_then(Weak::upgrade) {
                handler.set_settings(&settings);
            }
        }

        fn calls(&self) -> Vec<Call> {
            std::mem::take(&mut *self.calls.lock().unwrap_or_else(PoisonError::into_inner))
        }
    }

    impl HotkeyTarget for App {
        fn run_quick_action(&self, action: ActionName) {
            self.calls.lock().unwrap().push(Call::Action(action));
            // The toggles flip their flag (`actionBindings`); stopSounds and playRandomSound
            // act and change nothing.
            if matches!(
                action,
                ActionName::ToggleKeybinds
                    | ActionName::ToggleSoundOverlap
                    | ActionName::ToggleSoundLooping
            ) {
                let mut settings = self.settings.lock().unwrap();
                if let Some(state) = settings.quick_action_states.get_mut(&action) {
                    *state = !*state;
                }
            }
            self.save_settings();
        }

        fn set_current_soundboard(&self, uuid: &str) {
            self.calls
                .lock()
                .unwrap()
                .push(Call::Switch(uuid.to_owned()));
            // `MS.setCurrentSoundboard`: the soundboard becomes the selected one.
            let soundboards = self.soundboards.lock().unwrap().clone();
            if let Some(index) = soundboards
                .iter()
                .position(|soundboard| soundboard.base.uuid == uuid)
            {
                self.settings.lock().unwrap().selected_soundboard = index;
            }
            self.save_settings();
        }

        fn play(&self, uuid: &str) {
            self.calls.lock().unwrap().push(Call::Play(uuid.to_owned()));
        }
    }

    fn base(uuid: &str, hotkey: &[u32]) -> BaseData {
        BaseData {
            uuid: uuid.to_owned(),
            name: uuid.to_owned(),
            volume: 1.0,
            keys: hotkey.to_vec(),
        }
    }

    /// A sound whose name is its uuid.
    fn sound(uuid: &str, hotkey: &[u32]) -> PlayableNode {
        PlayableNode::Sound(SoundData {
            base: base(uuid, hotkey),
            path: PathBuf::from(format!("C:/audio/{uuid}.mp3")),
        })
    }

    /// A group in the sequence mode with the `app` busy policy.
    fn group(uuid: &str, hotkey: &[u32], children: Vec<PlayableNode>) -> PlayableNode {
        PlayableNode::Group(GroupData {
            base: base(uuid, hotkey),
            children,
            mode: GroupMode::Sequence,
            busy_policy: GroupBusyPolicy::App,
            progress: None,
        })
    }

    fn board(uuid: &str, hotkey: &[u32], children: Vec<PlayableNode>) -> SoundboardData {
        SoundboardData {
            base: base(uuid, hotkey),
            linked_folder: None,
            children,
        }
    }

    /// Settings with the given quick action hotkeys, and the hotkeys on or off.
    fn settings(
        hotkeys_on: bool,
        quick_action_keys: impl IntoIterator<Item = (ActionName, Vec<u32>)>,
    ) -> SettingsData {
        let mut states = SettingsData::default().quick_action_states;
        states.insert(ActionName::ToggleKeybinds, hotkeys_on);
        SettingsData {
            quick_action_keys: quick_action_keys.into_iter().collect(),
            quick_action_states: states,
            ..SettingsData::default()
        }
    }

    fn on_first_board(mut settings: SettingsData) -> SettingsData {
        settings.selected_soundboard = 0;
        settings
    }

    #[test]
    fn toggle_keybinds_fires_while_the_hotkeys_are_off_and_nothing_else_does() {
        // F1 is at once the hotkey of toggleKeybinds, of a soundboard and of a sound.
        let target = Arc::new(RecordingTarget::default());
        let soundboards = vec![board("Board", &[F1], vec![sound("Y", &[F1])])];
        let handler = HotkeyHandler::new(
            target.clone(),
            &on_first_board(settings(
                false,
                [
                    (ActionName::StopSounds, vec![SPACE]),
                    (ActionName::ToggleKeybinds, vec![F1]),
                ],
            )),
            &soundboards,
        );

        handler.handle_keybind_pressed(&[SPACE]);
        assert!(
            target.calls().is_empty(),
            "no quick action while the hotkeys are off"
        );

        handler.handle_keybind_pressed(&[F1]);
        // The action runs from the state it is in — the target flips it, not the handler, and
        // this one only records — and nothing else runs: the soundboard stays, the sound is
        // not played.
        assert_eq!(
            target.calls(),
            vec![Call::Action(ActionName::ToggleKeybinds)]
        );
    }

    #[test]
    fn while_the_hotkeys_are_on_the_quick_actions_come_first_toggle_keybinds_last_of_them() {
        // Every quick action on the same key, to see the order.
        let target = Arc::new(RecordingTarget::default());
        let settings = settings(true, ActionName::ALL.map(|action| (action, vec![SPACE])));
        let handler = HotkeyHandler::new(target.clone(), &settings, &[]);

        handler.handle_keybind_pressed(&[SPACE]);
        assert_eq!(
            target.calls(),
            vec![
                Call::Action(ActionName::StopSounds),
                Call::Action(ActionName::PlayRandomSound),
                Call::Action(ActionName::ToggleSoundOverlap),
                Call::Action(ActionName::ToggleSoundLooping),
                Call::Action(ActionName::ToggleKeybinds),
            ]
        );
    }

    #[test]
    fn one_press_runs_the_quick_action_then_the_switch_then_the_play() {
        // F12 is the hotkey of a toggle that does not gate the rest, of Board2 and of a sound
        // in Board2.
        let soundboards = vec![
            board("Board1", &[], Vec::new()),
            board("Board2", &[F12], vec![sound("Y", &[F12])]),
        ];
        let (app, handler) = App::start(
            on_first_board(settings(
                true,
                [(ActionName::ToggleSoundLooping, vec![F12])],
            )),
            soundboards,
        );

        // In the order of the fork: the quick action, the switch, then the play — from the
        // soundboard that was just switched to, as the switch comes first.
        handler.handle_keybind_pressed(&[F12]);
        assert_eq!(
            app.calls(),
            vec![
                Call::Action(ActionName::ToggleSoundLooping),
                switch("Board2"),
                play("Y"),
            ]
        );
    }

    #[test]
    fn then_the_soundboards_and_then_the_sounds_of_the_current_one() {
        let target = Arc::new(RecordingTarget::default());
        // Board1, the current one: A1 plays on A, and so does every sound nested in it; G is
        // a group with its own hotkey. Board2 plays on F12 and holds X, which plays on A too.
        let board1 = board(
            "Board1",
            &[],
            vec![
                sound("A1", &[A]),
                group(
                    "G",
                    &[B],
                    vec![sound("A2", &[A]), group("H", &[], vec![sound("A3", &[A])])],
                ),
            ],
        );
        let board2 = board("Board2", &[F12], vec![sound("X", &[A])]);
        let mut settings = on_first_board(settings(true, []));
        let handler = HotkeyHandler::new(target.clone(), &settings, &[board1, board2]);

        handler.handle_keybind_pressed(&[A]);
        // Down the tree, each before what it contains; a sound of another soundboard stays
        // quiet.
        assert_eq!(target.calls(), vec![play("A1"), play("A2"), play("A3")]);

        // The hotkey of a group launches the group.
        handler.handle_keybind_pressed(&[B]);
        assert_eq!(target.calls(), vec![play("G")]);

        // The hotkey of a soundboard makes it the current one.
        handler.handle_keybind_pressed(&[F12]);
        assert_eq!(target.calls(), vec![switch("Board2")]);

        // From now on the hotkeys of the new current soundboard are the ones that play.
        settings.selected_soundboard = 1;
        handler.set_settings(&settings);
        handler.handle_keybind_pressed(&[A]);
        assert_eq!(target.calls(), vec![play("X")]);
    }

    #[test]
    fn a_toggle_is_seen_by_what_follows_it_in_the_same_press() {
        // F1 is the hotkey of toggleKeybinds, of Board2 and of a sound in Board2; Z is another
        // sound of Board2, on A.
        let soundboards = vec![
            board("Board1", &[], vec![sound("A1", &[A])]),
            board("Board2", &[F1], vec![sound("Y", &[F1]), sound("Z", &[A])]),
        ];
        let (app, handler) = App::start(
            on_first_board(settings(false, [(ActionName::ToggleKeybinds, vec![F1])])),
            soundboards,
        );

        // Off as they are, the toggle turns the hotkeys on, and what follows runs in the light
        // of it: the soundboard is switched, and the sound plays from it.
        handler.handle_keybind_pressed(&[F1]);
        assert_eq!(
            app.calls(),
            vec![
                Call::Action(ActionName::ToggleKeybinds),
                switch("Board2"),
                play("Y"),
            ]
        );
        assert_eq!(
            app.settings.lock().unwrap().selected_soundboard,
            1,
            "Board2 is the current soundboard"
        );

        // On as they are now, the same press turns them off, and what follows is stopped.
        handler.handle_keybind_pressed(&[F1]);
        assert_eq!(app.calls(), vec![Call::Action(ActionName::ToggleKeybinds)]);

        // And they are really off: the hotkey of a sound plays nothing.
        handler.handle_keybind_pressed(&[A]);
        assert!(app.calls().is_empty());

        // Off as they are again, the next press turns them back on.
        handler.handle_keybind_pressed(&[F1]);
        assert_eq!(
            app.calls(),
            vec![
                Call::Action(ActionName::ToggleKeybinds),
                switch("Board2"),
                play("Y"),
            ]
        );
    }

    #[test]
    fn a_hotkey_matches_whatever_version_recorded_it() {
        let target = Arc::new(RecordingTarget::default());
        // Home and Ctrl as the first libuiohook versions on Windows saved them (199), and
        // numpad Home as the current one reports it (60999); Right Control; Ctrl; Return.
        let sounds = vec![
            sound("Home", &[199, CTRL]),
            sound("NumpadHome", &[60999, CTRL]),
            sound("RightCtrl", &[157]),
            sound("Ctrl", &[CTRL]),
            sound("Return", &[28]),
        ];
        let settings = on_first_board(settings(true, []));
        let handler = HotkeyHandler::new(target.clone(), &settings, &[board("Board", &[], sounds)]);

        // What the hook reports today for the same keys: Home is 3655, Right Control 3613.
        handler.handle_keybind_pressed(&[3655, CTRL]);
        assert_eq!(target.calls(), vec![play("Home")]);
        // Whatever the order they were pressed in.
        handler.handle_keybind_pressed(&[CTRL, 3655]);
        assert_eq!(target.calls(), vec![play("Home")]);

        handler.handle_keybind_pressed(&[3613]);
        assert_eq!(target.calls(), vec![play("RightCtrl")]);

        // The extended flag keeps apart the keys that share a virtual-key code.
        handler.handle_keybind_pressed(&[CTRL]);
        assert_eq!(target.calls(), vec![play("Ctrl")]);
        handler.handle_keybind_pressed(&[3612]); // Numpad Enter
        assert!(target.calls().is_empty(), "Return is not Numpad Enter");
        handler.handle_keybind_pressed(&[60999, CTRL]);
        assert_eq!(target.calls(), vec![play("NumpadHome")]);
    }

    #[test]
    fn a_hotkey_with_a_number_that_is_not_a_keycode_is_off() {
        let target = Arc::new(RecordingTarget::default());
        // A damaged hotkey never matched in the fork either: the pressed keys are all real
        // ones, so their number never agrees with the hotkey's.
        let sounds = vec![
            sound("Broken", &[60000, SPACE]),
            sound("Zero", &[0]),
            sound("None", &[]),
            sound("Whole", &[SPACE]),
        ];
        let settings = on_first_board(settings(true, []));
        let handler = HotkeyHandler::new(target.clone(), &settings, &[board("Board", &[], sounds)]);

        handler.handle_keybind_pressed(&[SPACE]);
        assert_eq!(target.calls(), vec![play("Whole")]);
    }

    #[test]
    fn the_handler_reads_the_settings_and_the_soundboards_as_they_are_now() {
        let target = Arc::new(RecordingTarget::default());
        let handler = HotkeyHandler::new(target.clone(), &SettingsData::default(), &[]);

        handler.handle_keybind_pressed(&[SPACE]);
        assert!(target.calls().is_empty(), "nothing is bound yet");

        handler.set_settings(&settings(true, [(ActionName::StopSounds, vec![SPACE])]));
        handler.set_soundboards(&[board("Board", &[], vec![sound("A", &[A])])]);
        handler.handle_keybind_pressed(&[SPACE]);
        handler.handle_keybind_pressed(&[A]);
        assert_eq!(
            target.calls(),
            vec![Call::Action(ActionName::StopSounds), play("A")]
        );

        // The hotkeys went off, and the sound left.
        handler.set_settings(&settings(false, [(ActionName::StopSounds, vec![SPACE])]));
        handler.set_soundboards(&[board("Board", &[], Vec::new())]);
        handler.handle_keybind_pressed(&[SPACE]);
        handler.handle_keybind_pressed(&[A]);
        assert!(target.calls().is_empty());
    }
}
