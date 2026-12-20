//! Windows delivers only explicitly registered shortcuts. Recording stays in the webview.
use ms_core::{
    keys,
    models::{KeyRecordingSession, SettingsData, SoundboardData},
    ports::{CoreError, InputBackend},
};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
mod handler;
mod ptt;
pub use handler::{requested_bindings, HotkeyHandler, HotkeyTarget};

// =====================================================================================
// The chords, and the rules of the new assignments
// =====================================================================================

/// The chord of a hotkey as the profiles of every version save it: `Some((modifiers, key))` —
/// the modifier bits in their Win32 numbering (`1` Alt, `2` Ctrl, `4` Shift, `8` a Windows
/// key) and the virtual key of its one main key — or `None` when the codes do not name that:
/// no key at all, two main keys, a modifier twice, a number that is no keycode. This is the
/// reading of the saved profiles, not the judge of the new assignments: a hotkey the rules of
/// today would refuse ([`validate_new`]) still comes back from an old profile and stays
/// registered. The one exception the old profiles carry themselves: a bare F12, which the
/// debugger reserves.
pub fn chord(codes: &[u32]) -> Option<(u32, u32)> {
    parse_chord(codes).and_then(|chord| {
        // Bare F12 is reserved for the debugger.
        (chord.1 != keys::vk::VK_F12 || chord.0 != 0).then_some(chord)
    })
}

/// The shape of a chord, without the special cases of the versions: the modifier bits and the
/// virtual key of the one main key among the codes, or `None` when there is no such chord.
fn parse_chord(codes: &[u32]) -> Option<(u32, u32)> {
    let mut mods = 0;
    let mut vk = None;
    for &code in codes {
        let key = keys::by_code(code)?.vk;
        let bit = match key {
            keys::vk::VK_MENU => 1,
            keys::vk::VK_CONTROL => 2,
            keys::vk::VK_SHIFT => 4,
            keys::vk::VK_LWIN | keys::vk::VK_RWIN => 8,
            0 => return None,
            _ => {
                if vk.replace(key).is_some() {
                    return None;
                }
                continue;
            }
        };
        if mods & bit != 0 {
            return None;
        }
        mods |= bit;
    }
    Some((mods, vk?))
}

/// The rules of a new global assignment (ROADMAP-11): what the recording may hand back and
/// the registration takes in. The old profiles are not held to them — [`chord`] reads those
/// as they stand.
///
/// `Err`, as the UI names the reasons:
///
/// * `invalidHotkey` — the codes do not name one main key with its modifiers: empty, a number
///   that is no keycode, two main keys, a modifier twice;
/// * `numLock` — Num Lock is in the combination, forbidden even with modifiers;
/// * `functionModifier` — a bare F1–F12: they go globally only with a modifier at hand;
/// * `typingModifier` — a letter, a top digit, Space, Tab or Enter without Ctrl, Alt or a
///   Windows key: with only Shift, or alone, the combination is typing, not a command.
pub fn validate_new(codes: &[u32]) -> Result<(), &'static str> {
    // A number that is no keycode, or the `0` the hook reports when it cannot translate one.
    if codes
        .iter()
        .any(|&code| keys::by_code(code).is_none_or(|key| key.vk == 0))
    {
        return Err("invalidHotkey");
    }
    // Num Lock stays Windows': a global claim on it would lie about what a press does,
    // whatever the modifiers around it.
    if codes
        .iter()
        .any(|&code| keys::by_code(code).is_some_and(|key| key.vk == keys::vk::VK_NUMLOCK))
    {
        return Err("numLock");
    }
    let Some((mods, vk)) = parse_chord(codes) else {
        return Err("invalidHotkey"); // empty, or modifiers only, or a main key twice.
    };
    if (keys::vk::VK_F1..=keys::vk::VK_F12).contains(&vk) && mods == 0 {
        return Err("functionModifier");
    }
    // Shift alone does not keep a key from typing: the guard is Ctrl, Alt or a Windows key.
    if is_typing_key(vk) && mods & TYPING_GUARDS == 0 {
        return Err("typingModifier");
    }
    Ok(())
}

/// The Alt, Ctrl and Windows bits together: what keeps a typing key from typing.
const TYPING_GUARDS: u32 = 0b1011;

/// The keys that type a character into whatever has the focus: the letters, the top digits,
/// Space, Tab and Enter — `VK_RETURN` counts Numpad Enter in, one virtual key.
fn is_typing_key(vk: u32) -> bool {
    (0x30..=0x39).contains(&vk)
        || (0x41..=0x5a).contains(&vk)
        || matches!(
            vk,
            keys::vk::VK_SPACE | keys::vk::VK_TAB | keys::vk::VK_RETURN
        )
}

#[derive(Default)]
struct Focus {
    recording: Option<String>,
    editing: bool,
}
pub struct Win32Input {
    handler: Arc<HotkeyHandler>,
    focus: Mutex<Focus>,
    ptt: ptt::VirtualPtt,
    tx: mpsc::Sender<Command>,
    worker: Option<JoinHandle<()>>,
}
type Chord = (u32, u32);
type Bindings = std::collections::BTreeMap<Chord, Vec<u32>>;
enum Command {
    Bind {
        wanted: Bindings,
        release: bool,
        /// A recording holds the field: nothing may stay registered until it stops.
        recording: bool,
        done: mpsc::Sender<Vec<Vec<u32>>>,
    },
    Stop,
}
impl Win32Input {
    pub fn new(handler: Arc<HotkeyHandler>) -> Result<Self, CoreError> {
        let (tx, rx) = mpsc::channel();
        let target = handler.clone();
        let worker = thread::Builder::new()
            .name("registered-hotkeys".into())
            .spawn(move || run(rx, target))
            .map_err(|e| CoreError::Input(e.to_string()))?;
        let input = Self {
            handler,
            focus: Mutex::default(),
            ptt: ptt::VirtualPtt::new(),
            tx,
            worker: Some(worker),
        };
        input.refresh(false)?;
        Ok(input)
    }

    /// Probe a draft even during capture, but keep the field free until its session ends.
    pub fn update(&self, settings: &SettingsData, boards: &[SoundboardData]) -> Vec<Vec<u32>> {
        self.handler.set_settings(settings);
        self.handler.set_soundboards(boards);
        self.refresh(true)
            .unwrap_or_else(|_| self.handler.bindings().0)
    }

    /// Asks the worker to apply what the settings and the soundboards ask for now, and waits
    /// for it to have done so. The focus stays locked until then: a recording that starts
    /// next reads a state the worker has really reached, and the keys of a recording that
    /// just began are already free when the next update comes to be applied.
    fn refresh(&self, probe: bool) -> Result<Vec<Vec<u32>>, CoreError> {
        let focus = self.focus.lock().unwrap_or_else(PoisonError::into_inner);
        let recording = focus.recording.is_some();
        let (keys, release, ptt) = self.handler.bindings();
        let mut wanted = Bindings::new();
        let mut claimed = std::collections::BTreeSet::new();
        let mut unavailable = Vec::new();
        if !recording || probe {
            for codes in keys {
                if !probe && focus.editing && !codes.iter().any(|&code| keys::is_f_key(code)) {
                    continue;
                }
                if let Some(key) = chord(&codes) {
                    // Never let synthetic PTT or an ambiguous legacy chord run an action.
                    if Some(key) == ptt || !claimed.insert(key) {
                        wanted.remove(&key);
                        unavailable.push(codes);
                    } else {
                        wanted.insert(key, codes);
                    }
                } else {
                    unavailable.push(codes);
                }
            }
        }
        let (done, ack) = mpsc::channel();
        let stopped = || CoreError::Input("Hotkey service stopped".into());
        self.tx
            .send(Command::Bind {
                wanted,
                release,
                recording,
                done,
            })
            .map_err(|_| stopped())?;
        unavailable.extend(ack.recv().map_err(|_| stopped())?);
        if probe && focus.editing && !recording {
            // Keep normal typing available after testing a new registration.
            drop(focus);
            self.refresh(false)?;
        }
        Ok(unavailable)
    }

    pub fn stop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = self.tx.send(Command::Stop);
            let _ = worker.join();
        }
    }
}

impl Drop for Win32Input {
    fn drop(&mut self) {
        self.stop();
    }
}
impl InputBackend for Win32Input {
    fn hold_ptt(&self, keys: &[u32]) -> Result<String, CoreError> {
        self.ptt.hold(keys)
    }
    fn release_ptt(&self, handle: &str) {
        self.ptt.release(handle);
    }
    fn start_recording(&self) -> Result<KeyRecordingSession, CoreError> {
        let session = KeyRecordingSession::untracked();
        self.focus
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recording = Some(session.session_id.clone());
        self.refresh(false)?;
        Ok(session)
    }
    fn stop_recording(&self, id: &str) {
        let mut focus = self.focus.lock().unwrap_or_else(PoisonError::into_inner);
        if focus.recording.as_deref() != Some(id) {
            return;
        }
        focus.recording = None;
        drop(focus);
        let _ = self.refresh(false);
    }
    fn stop_all_recording(&self) {
        if self
            .focus
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recording
            .take()
            .is_some()
        {
            let _ = self.refresh(false);
        }
    }
    fn set_text_input_active(&self, active: bool) {
        self.focus
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .editing = active;
        let _ = self.refresh(false);
    }
}

#[cfg(not(windows))]
fn run(_: mpsc::Receiver<Command>, _: Arc<HotkeyHandler>) {}

#[cfg(windows)]
mod registrar {
    //! The registrations, kept in one place so the rules of applying them are testable on
    //! their own, against the real `RegisterHotKey`.
    use super::{keys, Bindings, Chord};
    use std::collections::BTreeMap;
    use std::sync::mpsc;

    /// What Windows holds for the hotkeys: the id of every registration and the codes it
    /// stands for, under the chord it was made for.
    pub struct Registrar {
        pub(super) active: BTreeMap<Chord, (i32, Vec<u32>)>,
        /// The chords pressed whose release is still awaited (`process_keys_on_release`).
        pub(super) pending: Vec<Chord>,
        pub(super) release: bool,
        id: i32,
    }

    impl Registrar {
        pub fn new() -> Self {
            Self {
                active: BTreeMap::new(),
                pending: Vec::new(),
                release: false,
                id: 0,
            }
        }

        /// Return actual registration failures. Temporary suspension is not a failure.
        pub fn apply(&mut self, wanted: &Bindings, recording: bool) -> Vec<Vec<u32>> {
            if recording {
                // A draft may be checked while recording. Probe with the same Win32 flags
                // and discard all temporary registrations before acknowledging the request.
                let unavailable = self.apply(wanted, false);
                self.apply(&Bindings::new(), false);
                return unavailable;
            }
            let mut dropped = Vec::new();
            self.active.retain(|key, (token, codes)| {
                if wanted.get(key) == Some(codes) {
                    return true;
                }
                // SAFETY: all registrations are owned by this thread.
                unsafe {
                    let _ = UnregisterHotKey(None, *token);
                }
                dropped.push(*key);
                false
            });
            self.pending.retain(|waiting| !dropped.contains(waiting));
            let mut unavailable = Vec::new();
            for (key, codes) in wanted {
                if self.active.contains_key(key) {
                    continue;
                }
                if self.active.len() >= 0xbfff {
                    // The ids of the registrations are spent: no chord after this one can go
                    // in, and it is as refused as one another program holds.
                    unavailable.push(codes.clone());
                    continue;
                }
                loop {
                    self.id = self.id % 0xbfff + 1;
                    if !self.active.values().any(|v| v.0 == self.id) {
                        break;
                    }
                }
                let mods = HOT_KEY_MODIFIERS(key.0 | MOD_NOREPEAT.0);
                // SAFETY: the registration is owned by this thread and removed on it again.
                match unsafe { RegisterHotKey(None, self.id, mods, key.1) } {
                    Ok(()) => {
                        self.active.insert(*key, (self.id, codes.clone()));
                    }
                    Err(e) => {
                        log::warn!("Windows refused a configured hotkey: {e}");
                        unavailable.push(codes.clone());
                    }
                }
            }
            unavailable
        }

        /// Serves the WM_HOTKEY messages of the registrations: the chord fires at once, or —
        /// when the settings play on release — waits for every key of it to come back up.
        pub fn pump(&mut self, send: &mpsc::Sender<Vec<u32>>) {
            use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
            use windows::Win32::UI::WindowsAndMessaging::{
                PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY,
            };
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, WM_HOTKEY, WM_HOTKEY, PM_REMOVE) }.as_bool()
            {
                let found = self
                    .active
                    .iter()
                    .find(|(_, (token, _))| *token == msg.wParam.0 as i32)
                    .map(|(key, (_, codes))| (*key, codes.clone()));
                if let Some((key, codes)) = found {
                    if self.release {
                        self.pending.push(key);
                    } else {
                        let _ = send.send(codes);
                    }
                }
            }
            // Only the release of the chords Windows just reported is checked.
            let mut waiting = Vec::new();
            for key in std::mem::take(&mut self.pending) {
                let Some((_, codes)) = self.active.get(&key) else {
                    continue;
                };
                let all_down = codes.iter().all(|&code| {
                    keys::by_code(code)
                        .is_some_and(|k| unsafe { GetAsyncKeyState(k.vk as i32) } < 0)
                });
                if all_down {
                    waiting.push(key);
                } else {
                    let _ = send.send(codes.clone());
                }
            }
            self.pending = waiting;
        }
    }

    impl Drop for Registrar {
        fn drop(&mut self) {
            for (_, (token, _)) in std::mem::take(&mut self.active) {
                // SAFETY: all registrations are owned by this thread.
                unsafe {
                    let _ = UnregisterHotKey(None, token);
                }
            }
        }
    }

    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT,
    };
}

#[cfg(windows)]
fn run(rx: mpsc::Receiver<Command>, handler: Arc<HotkeyHandler>) {
    use registrar::Registrar;
    use std::time::Duration;
    // Keep callbacks off the registration thread: actions can synchronously update bindings.
    let (send, events) = mpsc::channel::<Vec<u32>>();
    thread::spawn(move || {
        for codes in events {
            handler.handle_keybind_pressed(&codes);
        }
    });
    let mut registrar = Registrar::new();
    loop {
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Command::Bind {
                wanted,
                release,
                recording,
                done,
            }) => {
                registrar.release = release;
                let _ = done.send(registrar.apply(&wanted, recording));
            }
            Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        registrar.pump(&send);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms_core::models::ActionName;

    #[test]
    fn assigned_chords() {
        assert_eq!(chord(&[42, 67]), Some((4, 0x78)));
        assert_eq!(chord(&[42, 64]), Some((4, 0x75)));
        assert_eq!(chord(&[42, 88]), Some((4, 0x7b)));
        assert_eq!(chord(&[29, 42, 22]), Some((6, 0x55)));
        assert_eq!(chord(&[88]), None);
        assert_eq!(chord(&[42]), None);
        assert_eq!(chord(&[30, 31]), None);
        assert_eq!(chord(&[]), None);
    }

    #[test]
    fn old_profiles_keep_their_readings() {
        // The bare F keys of the old profiles stay.
        assert_eq!(chord(&[59]), Some((0, 0x70)));
        // 61007 keeps meaning End, whatever the rules of today prefer.
        assert_eq!(chord(&[29, 61007]), Some((2, 0x23)));
        // The old reader never judges: Num Lock parses, and stays for `validate_new` to
        // forbid.
        assert_eq!(chord(&[69]), Some((0, 0x90)));
    }

    #[test]
    fn the_new_rules_accept_the_roadmap_combinations() {
        // F keys go globally with any modifier at hand, Shift included.
        assert_eq!(validate_new(&[42, 63]), Ok(())); // Shift+F5
        assert_eq!(validate_new(&[29, 88]), Ok(())); // Ctrl+F12, with a warning
                                                     // The keys that type go with Ctrl, Alt or a Windows key.
        assert_eq!(validate_new(&[29, 37]), Ok(())); // Ctrl+K
        assert_eq!(validate_new(&[29, 2]), Ok(())); // Ctrl+1
        assert_eq!(validate_new(&[56, 30]), Ok(())); // Alt+A
        assert_eq!(validate_new(&[219, 57]), Ok(())); // Win+Space
        assert_eq!(validate_new(&[29, 15]), Ok(())); // Ctrl+Tab
        assert_eq!(validate_new(&[29, 28]), Ok(())); // Ctrl+Enter
                                                     // The numbers, the decimal key and the arithmetic of the numeric pad stand alone.
        assert_eq!(validate_new(&[79]), Ok(())); // Numpad 1
        assert_eq!(validate_new(&[83]), Ok(())); // Numpad .
        assert_eq!(validate_new(&[78]), Ok(())); // Numpad +
        assert_eq!(validate_new(&[29, 79]), Ok(())); // Ctrl+Numpad 1, and with a modifier
        assert_eq!(validate_new(&[42, 79]), Ok(())); // Shift+Numpad 1 is not forbidden either
                                                     // The keys that type nothing stand alone as the old single F keys did.
        assert_eq!(validate_new(&[91]), Ok(())); // F13
        assert_eq!(validate_new(&[61007]), Ok(())); // End
        assert_eq!(validate_new(&[57390]), Ok(())); // Volume Down
    }

    #[test]
    fn the_new_rules_reject_what_the_roadmap_lists() {
        assert_eq!(validate_new(&[63]), Err("functionModifier")); // F5
        assert_eq!(validate_new(&[88]), Err("functionModifier")); // F12
        assert_eq!(validate_new(&[42, 30]), Err("typingModifier")); // Shift+A
        assert_eq!(validate_new(&[42, 2]), Err("typingModifier")); // Shift+1
        assert_eq!(validate_new(&[42, 57]), Err("typingModifier")); // Shift+Space
        assert_eq!(validate_new(&[42, 15]), Err("typingModifier")); // Shift+Tab
        assert_eq!(validate_new(&[42, 28]), Err("typingModifier")); // Shift+Enter
        assert_eq!(validate_new(&[30]), Err("typingModifier")); // A alone
        assert_eq!(validate_new(&[29, 69]), Err("numLock")); // Ctrl+Num Lock
        assert_eq!(validate_new(&[42, 69]), Err("numLock")); // Shift+Num Lock, same
        assert_eq!(validate_new(&[69]), Err("numLock")); // Num Lock alone
                                                         // The combination must be one main key with its modifiers.
        assert_eq!(validate_new(&[]), Err("invalidHotkey"));
        assert_eq!(validate_new(&[29]), Err("invalidHotkey")); // modifiers only
        assert_eq!(validate_new(&[29, 29]), Err("invalidHotkey")); // a modifier twice
        assert_eq!(validate_new(&[30, 31]), Err("invalidHotkey")); // two main keys
        assert_eq!(validate_new(&[29, 30, 31]), Err("invalidHotkey")); // one main key, still
        assert_eq!(validate_new(&[0]), Err("invalidHotkey")); // the hook's `cannot translate`
        assert_eq!(validate_new(&[60000]), Err("invalidHotkey")); // no keycode
    }

    #[cfg(windows)]
    mod windows_only {
        use super::*;
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            HOT_KEY_MODIFIERS, MOD_NOREPEAT, MOD_SHIFT,
        };

        /// A target that does nothing: these tests are about the registrations, not the
        /// actions.
        struct Silent;

        impl HotkeyTarget for Silent {
            fn run_quick_action(&self, _: ActionName) {}
            fn set_current_soundboard(&self, _: &str) {}
            fn play(&self, _: &str) {}
        }

        /// Whether Windows would give the chord to another claimant: it is probed with a
        /// registration of its own, taken back at once again.
        fn free(id: i32, mods: HOT_KEY_MODIFIERS, vk: u32) -> bool {
            use windows::Win32::UI::Input::KeyboardAndMouse::*;
            // SAFETY: the probe is owned and removed on the same thread.
            unsafe {
                if RegisterHotKey(None, id, mods | MOD_NOREPEAT, vk).is_err() {
                    return false;
                }
                UnregisterHotKey(None, id).unwrap();
                true
            }
        }

        /// A chord another program holds: what makes Windows refuse ours.
        struct Foreign(i32);

        impl Foreign {
            fn hold(id: i32, mods: HOT_KEY_MODIFIERS, vk: u32) -> Self {
                use windows::Win32::UI::Input::KeyboardAndMouse::RegisterHotKey;
                // SAFETY: the hold is removed when the guard goes.
                unsafe {
                    RegisterHotKey(None, id, mods | MOD_NOREPEAT, vk)
                        .expect("the test chord is free");
                }
                Self(id)
            }
        }

        impl Drop for Foreign {
            fn drop(&mut self) {
                use windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey;
                // SAFETY: the hold was made on this thread.
                unsafe {
                    let _ = UnregisterHotKey(None, self.0);
                }
            }
        }

        #[test]
        fn update_names_the_codes_windows_cannot_register() {
            // Shift+F13: an F key with its modifier, and one nothing else in these tests
            // claims. Every chord here has its own virtual key, for the tests run in
            // parallel and Windows holds a chord for one owner at a time.
            let codes = vec![42, 91];
            let mut settings = SettingsData::default();
            settings.quick_action_keys.clear();
            settings
                .quick_action_keys
                .insert(ActionName::ToggleKeybinds, codes.clone());
            let handler = Arc::new(HotkeyHandler::new(Arc::new(Silent), &settings, &[]));
            let foreign = Foreign::hold(4000, MOD_SHIFT, 0x7c);
            let input = Win32Input::new(handler).unwrap();

            // Windows holds the chord for the other program: the update names the
            // assignment it could not register, and nothing more.
            assert_eq!(input.update(&settings, &[]), vec![codes.clone()]);

            // The chord freed, the next update brings the assignment in: nothing to name.
            drop(foreign);
            assert!(input.update(&settings, &[]).is_empty());
            assert!(!free(4000, MOD_SHIFT, 0x7c), "the chord is ours now");

            // And it goes away with the engine.
            drop(input);
            assert!(free(4000, MOD_SHIFT, 0x7c));
        }

        #[test]
        fn a_recording_takes_the_real_registrations_down_until_it_stops() {
            let mut registrar = registrar::Registrar::new();
            let mut wanted = Bindings::new();
            let codes = vec![42, 93]; // Shift+F15
            wanted.insert(chord(&codes).unwrap(), codes.clone());

            assert!(registrar.apply(&wanted, false).is_empty());
            assert!(!free(4001, MOD_SHIFT, 0x7e), "the chord is registered");

            // Suspending a valid binding is not a registration failure.
            assert!(registrar.apply(&wanted, true).is_empty());
            assert!(free(4001, MOD_SHIFT, 0x7e), "the keys are the field's now");

            // The recording goes on: nothing is registered anymore, nothing is named again.
            assert!(registrar.apply(&Bindings::new(), true).is_empty());

            // The recording stopped: the settings come back.
            assert!(registrar.apply(&wanted, false).is_empty());
            assert!(!free(4001, MOD_SHIFT, 0x7e));
        }

        #[test]
        fn the_registrar_names_the_chords_windows_refuses() {
            let foreign = Foreign::hold(4002, MOD_SHIFT, 0x7d);
            let mut registrar = registrar::Registrar::new();
            let mut wanted = Bindings::new();
            let codes = vec![42, 92]; // Shift+F14
            wanted.insert(chord(&codes).unwrap(), codes.clone());

            assert_eq!(registrar.apply(&wanted, false), vec![codes.clone()]);

            // The chord freed: the next apply brings the registration in, and a failed one
            // is retried as well.
            drop(foreign);
            assert!(registrar.apply(&wanted, false).is_empty());
            assert!(!free(4002, MOD_SHIFT, 0x7d));
            drop(registrar);
            assert!(free(4002, MOD_SHIFT, 0x7d));
        }
    }
}
