//! The global keyboard hook: what it sees of the keys, and the combination it keeps of them.
//!
//! The Win32 part is the low-level hook of `app-tts-v2` (`src-tauri/src/soundpanel/hook.rs`)
//! without its Intercept mode. A thread of its own runs the `WH_KEYBOARD_LL` hook on a
//! `GetMessageW` loop. Its procedure never blocks: it hands every key over with a `try_send`
//! into a bounded channel, which a dispatcher thread reads and passes on to the listener.
//! [`KeyboardHook::stop`] posts `WM_QUIT` to the hook thread and joins both threads. The hook
//! only listens — a key always goes on to the window that has the focus — and what it makes of
//! the keys is the port of the `keydown` and `keyup` listeners of
//! `src/main/managers/keybindManager.ts`.

use std::sync::{Mutex, MutexGuard, PoisonError};

use ms_core::keys;

/// Events that `SendInput` synthesized carry this flag (`LLKHF_INJECTED`, `WinUser.h`).
#[cfg(any(target_os = "windows", test))]
const LLKHF_INJECTED: u32 = 0x10;
/// Keys with an E0-prefixed scan code carry it (`LLKHF_EXTENDED`): it tells Numpad Enter from
/// Return, and the right Control and Alt from the left ones.
#[cfg(any(target_os = "windows", test))]
const LLKHF_EXTENDED: u32 = 0x01;

// =====================================================================================
// What the hook sees
// =====================================================================================

/// What the hook sees of a key event: the `KBDLLHOOKSTRUCT` the low-level hook hands its
/// procedure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawKey {
    /// The virtual-key code (`vkCode`).
    pub(super) vk: u32,
    /// The key has an E0-prefixed scan code (`LLKHF_EXTENDED`).
    pub(super) extended: bool,
    /// Whether the key went down (`WM_KEYDOWN`, `WM_SYSKEYDOWN`) or came up.
    pub(super) down: bool,
}

impl RawKey {
    /// The event a `KBDLLHOOKSTRUCT` describes, or `None` for one to leave alone — which is an
    /// event injected by our own virtual push-to-talk ([`crate::ptt`]), marked with
    /// [`PTT_EXTRA_INFO`]. Counted in, the push to talk would set the hotkeys off while it plays,
    /// and a hotkey would hold the push to talk down for good. Other injected events (e.g. from
    /// keyboard drivers, remappers, or remote desktop) are kept so user hotkeys still work.
    ///
    /// Only the Win32 hook procedure reads `KBDLLHOOKSTRUCT`s; elsewhere the tests do.
    #[cfg(any(target_os = "windows", test))]
    fn from_hook(vk: u32, flags: u32, extra_info: usize, down: bool) -> Option<Self> {
        if flags & LLKHF_INJECTED != 0 && extra_info == crate::ptt::PTT_EXTRA_INFO {
            return None;
        }
        Some(Self {
            vk,
            extended: flags & LLKHF_EXTENDED != 0,
            down,
        })
    }

    /// The keycode `uiohook` reports for the key, which is the keycode the fork saves
    /// ([`keys::by_vk`]); `None` for a key it has no code for.
    fn keycode(self) -> Option<u32> {
        keys::by_vk(self.vk, self.extended).map(|key| key.code)
    }

    /// The Escape key, which gives a recording session up as it goes down.
    pub(super) fn is_escape(self) -> bool {
        self.vk == keys::vk::VK_ESCAPE
    }

    /// One of the function keys F1–F24, which a text field takes no more claim on than the
    /// hotkeys do: it types nothing.
    pub(super) fn is_f_key(self) -> bool {
        keys::is_f_key_vk(self.vk)
    }
}

// =====================================================================================
// The combination
// =====================================================================================

/// What the tracker makes of a key event, for the dispatcher: what the event completes for
/// the hotkeys, whether the press belonged to a recording session or a text field, and what
/// a running recording session hears of the event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HandledKey {
    /// The combination to check the hotkeys against when the event completes one — every
    /// key that goes down, or the first that comes up in the release mode — and `None` for
    /// every other event: an auto-repeat, a key that was not down, a release after the
    /// first one, or a key the fork has no code for.
    pub(crate) pressed: Option<Vec<u32>>,
    /// Whether the press belonged to a recording session or a text field, so that its
    /// release is no hotkey once they have let go.
    pub(crate) owned_by_recording: bool,
    /// Whether the event changed the keys that are down: a new key went down, or a tracked
    /// key came up. The auto-repeat of a held key changes nothing, and neither does the
    /// release of a key that was never down.
    pub(crate) changed: bool,
    /// The keys that are down after the event, as a recording session reports them.
    pub(crate) held: Vec<u32>,
}

/// The keys that are down, and when a combination counts as pressed: the port of the `keydown`
/// and `keyup` listeners of `KeybindManager` (`src/main/managers/keybindManager.ts`).
#[derive(Debug)]
pub(crate) struct KeyTracker {
    /// The keys that are down, in the order they went down (`currentCombination`), as the
    /// keycodes `uiohook` reports them.
    combination: Vec<u32>,
    /// Whether a keybind was processed when a key was released, to avoid processing on the next
    /// key release (`processedKeybindOnRelease`).
    processed_keybind_on_release: bool,
    /// Hotkeys fire on the first key released instead of on the keys pressed
    /// (`processKeysOnRelease`).
    process_keys_on_release: bool,
    /// Whether a key went down while the keys were taken — a recording session ran, or text
    /// input was active. On release, such a press is no hotkey when it comes up after the
    /// recording, the typing or both have ended. A function key pressed into a text field is
    /// the hotkeys' again, so that Shift+F9 out of a field is Shift+F9 of the hotkeys.
    press_owned_by_recording: bool,
    /// Checks whether a tracked keycode is still pressed in the OS, to prune keys whose `KEYUP`
    /// was missed (e.g. due to UIPI or focus changes).
    is_key_down: fn(u32) -> bool,
}

impl KeyTracker {
    #[cfg(test)]
    pub(super) fn new(process_keys_on_release: bool) -> Self {
        Self::with_reconciler(process_keys_on_release, |_| true)
    }

    pub(super) fn with_reconciler(
        process_keys_on_release: bool,
        is_key_down: fn(u32) -> bool,
    ) -> Self {
        Self {
            combination: Vec::new(),
            processed_keybind_on_release: true,
            process_keys_on_release,
            press_owned_by_recording: false,
            is_key_down,
        }
    }

    /// The keys that are down, in the order they went down.
    #[cfg(test)]
    fn combination(&self) -> &[u32] {
        &self.combination
    }

    /// Whether hotkeys fire on the first key released (`processKeysOnRelease`). It is read at
    /// every key event, so it may change while keys are down.
    pub(super) fn set_process_keys_on_release(&mut self, process_keys_on_release: bool) {
        self.process_keys_on_release = process_keys_on_release;
    }

    /// Feeds a key event. Returns the combination to check the hotkeys against when the event
    /// completes one — every key that goes down, or the first that comes up — and `None` for
    /// every other event: an auto-repeat, a key that was not down, a release after the first
    /// one, or a key the fork has no code for.
    #[cfg(test)]
    pub(super) fn handle(&mut self, key: RawKey) -> Option<Vec<u32>> {
        self.handle_with_recording(key, false, false).pressed
    }

    /// [`Self::handle`] with the recording: `recorder_active` says whether a recording
    /// session runs as the key arrives, and `text_input_active` whether a text field of the
    /// window has the focus. What comes back is everything the dispatcher makes of the event:
    /// the combination it completes for the hotkeys, whether the press belonged to them so
    /// that its release is no hotkey once they have let go, and what a recording session hears
    /// of the event — whether it changed the keys that are down, and what is down after it.
    pub(super) fn handle_with_recording(
        &mut self,
        key: RawKey,
        recorder_active: bool,
        text_input_active: bool,
    ) -> HandledKey {
        let Some(keycode) = key.keycode() else {
            return HandledKey {
                pressed: None,
                owned_by_recording: false,
                changed: false,
                held: self.combination.clone(),
            };
        };
        let (pressed, owned_by_recording, changed) = if key.down {
            self.key_down(key, keycode, recorder_active, text_input_active)
        } else {
            self.key_up(keycode)
        };
        HandledKey {
            pressed,
            owned_by_recording,
            changed,
            held: self.combination.clone(),
        }
    }

    fn key_down(
        &mut self,
        key: RawKey,
        keycode: u32,
        recorder_active: bool,
        text_input_active: bool,
    ) -> (Option<Vec<u32>>, bool, bool) {
        // Drop any keys whose KEYUP was missed before checking auto-repeat or adding the new key.
        self.combination.retain(|&down| (self.is_key_down)(down));
        // With nothing held, the last press has ended, missed KEYUP or not: its being the
        // recorder's does not carry over to the key that goes down now.
        if self.combination.is_empty() {
            self.press_owned_by_recording = false;
        }
        // Windows repeats the keydown of a key that is held down: only the first one is a
        // press, and only the first one changes the keys that are down. The press it began
        // keeps its owner through the repeats.
        if self.combination.contains(&keycode) {
            return (None, self.press_owned_by_recording, false);
        }
        // A press that starts under a recording session is the session's, function keys
        // included. A press that starts in a text field is the field's — every key that
        // types, and the combinations of those. A function key types nothing, and the press
        // it goes into is the hotkeys' again, whatever keys the field is already holding:
        // Shift+F9 out of a text field is Shift+F9 of the hotkeys.
        if recorder_active || (text_input_active && !key.is_f_key()) {
            self.press_owned_by_recording = true;
        } else if text_input_active {
            self.press_owned_by_recording = false;
        }
        self.combination.push(keycode);
        let pressed = (!self.process_keys_on_release).then(|| self.combination.clone());
        self.processed_keybind_on_release = false;
        (pressed, self.press_owned_by_recording, true)
    }

    fn key_up(&mut self, keycode: u32) -> (Option<Vec<u32>>, bool, bool) {
        // A key of the numeric keypad comes up under its other self when Num Lock was toggled
        // while it was held (`keys::numpad_twin`): Numpad 1 went down as Numpad 1, and comes
        // up as End. It is the key that went down that comes up, all the same.
        let keycode = if !self.combination.contains(&keycode) {
            keys::numpad_twin(keycode)
                .filter(|&twin| self.combination.contains(&twin))
                .unwrap_or(keycode)
        } else {
            keycode
        };
        // A KEYUP can be lost (e.g. swallowed by UIPI while another window has the focus),
        // leaving a key in the combination that the OS no longer holds: the keys but the one
        // coming up are checked against the OS, and the ghosts are dropped before the release
        // completes the combination or clears the press it owns.
        self.combination
            .retain(|&down| down == keycode || (self.is_key_down)(down));
        let owned_by_recording = self.press_owned_by_recording;
        // The combination still has the key in it here: on release, the hotkeys are checked
        // against what was held right before the key came up.
        let pressed = (self.process_keys_on_release && !self.processed_keybind_on_release)
            .then(|| self.combination.clone());
        if pressed.is_some() {
            self.processed_keybind_on_release = true;
        }
        let changed = if let Some(index) = self.combination.iter().position(|&down| down == keycode)
        {
            self.combination.remove(index);
            true
        } else {
            false
        };
        if self.combination.is_empty() {
            self.press_owned_by_recording = false;
        }
        (pressed, owned_by_recording, changed)
    }
}

/// The tracker behind the lock it is shared through: the dispatcher thread feeds it and the
/// setting changes it from anywhere.
pub(crate) fn lock_tracker(tracker: &Mutex<KeyTracker>) -> MutexGuard<'_, KeyTracker> {
    tracker.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One hook at a time per process, as they share the channel they queue the keys into: the tests
/// take this before they start one.
#[cfg(test)]
pub(crate) fn one_hook_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the dispatcher thread does with every key the hook sees.
pub(crate) type KeyListener = Box<dyn FnMut(RawKey) + Send>;

/// The `WH_KEYBOARD_LL` hook, where there is one.
#[cfg(target_os = "windows")]
pub(crate) mod platform;
/// No hook where there is no Win32: the keys never arrive, so the logic around the hook builds
/// and is tested on any host.
#[cfg(not(target_os = "windows"))]
mod platform {
    use super::KeyListener;
    use ms_core::ports::CoreError;

    /// The keyboard hook, which does nothing here.
    pub(crate) struct KeyboardHook;

    impl KeyboardHook {
        pub(crate) fn start(_listener: KeyListener) -> Result<Self, CoreError> {
            Ok(Self)
        }

        pub(crate) fn stop(&mut self) {}
    }

    pub(crate) fn is_key_down(_keycode: u32) -> bool {
        true
    }
}

pub(crate) use platform::{is_key_down, KeyboardHook};

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use ms_core::keys::vk;

    fn key(vk: u32, extended: bool, down: bool) -> RawKey {
        RawKey { vk, extended, down }
    }

    fn pressed(vk: u32) -> RawKey {
        key(vk, false, true)
    }

    fn released(vk: u32) -> RawKey {
        key(vk, false, false)
    }

    #[test]
    fn every_key_that_goes_down_completes_a_combination() {
        let mut tracker = KeyTracker::new(false);
        assert!(tracker.combination().is_empty());
        assert_eq!(tracker.handle(pressed(vk::VK_CONTROL)), Some(vec![29]));
        assert_eq!(tracker.handle(pressed(vk::VK_SPACE)), Some(vec![29, 57]));
        // A key that comes up completes nothing, and leaves the combination.
        assert_eq!(tracker.handle(released(vk::VK_CONTROL)), None);
        assert_eq!(tracker.combination(), [57]);
        assert_eq!(tracker.handle(released(vk::VK_SPACE)), None);
        assert!(tracker.combination().is_empty());
    }

    #[test]
    fn the_auto_repeat_of_a_held_key_is_not_a_press() {
        let mut tracker = KeyTracker::new(false);
        assert_eq!(tracker.handle(pressed(b'A' as u32)), Some(vec![30]));
        // Held down, the key keeps sending keydowns: they change nothing.
        assert_eq!(tracker.handle(pressed(b'A' as u32)), None);
        assert_eq!(tracker.handle(pressed(b'A' as u32)), None);
        assert_eq!(tracker.combination(), [30]);
        // Released and pressed again, it is a press again.
        assert_eq!(tracker.handle(released(b'A' as u32)), None);
        assert_eq!(tracker.handle(pressed(b'A' as u32)), Some(vec![30]));
    }

    #[test]
    fn on_release_the_first_key_that_comes_up_completes_the_combination() {
        let mut tracker = KeyTracker::new(true);
        // The keys that go down say nothing.
        assert_eq!(tracker.handle(pressed(vk::VK_CONTROL)), None);
        assert_eq!(tracker.handle(pressed(vk::VK_SPACE)), None);
        assert_eq!(tracker.handle(pressed(b'A' as u32)), None);
        // The first key that comes up completes the combination as it was right before: the
        // key is still in it.
        assert_eq!(
            tracker.handle(released(vk::VK_SPACE)),
            Some(vec![29, 57, 30])
        );
        assert_eq!(tracker.combination(), [29, 30]);
        // The other keys come up without a word.
        assert_eq!(tracker.handle(released(vk::VK_CONTROL)), None);
        assert_eq!(tracker.handle(released(b'A' as u32)), None);
        assert!(tracker.combination().is_empty());
    }

    #[test]
    fn on_release_nothing_fires_until_a_key_has_gone_down() {
        // `processedKeybindOnRelease` starts out set: a key that was already down when the hook
        // started is no hotkey when it comes up.
        let mut tracker = KeyTracker::new(true);
        assert_eq!(tracker.handle(released(b'A' as u32)), None);
        assert_eq!(tracker.handle(released(vk::VK_CONTROL)), None);

        // A key that goes down arms the release again, and it stays armed through the repeats.
        assert_eq!(tracker.handle(pressed(b'A' as u32)), None);
        assert_eq!(tracker.handle(pressed(b'A' as u32)), None);
        assert_eq!(tracker.handle(released(b'A' as u32)), Some(vec![30]));
        // Which the release consumes: the next one says nothing.
        assert_eq!(tracker.handle(released(b'A' as u32)), None);
    }

    #[test]
    fn on_release_a_key_that_comes_up_without_being_down_still_completes_the_combination() {
        // As in the fork: the release of a key the tracker never saw go down is the first
        // release all the same. (B is keycode 48, C is 47.)
        let mut tracker = KeyTracker::new(true);
        assert_eq!(tracker.handle(pressed(b'B' as u32)), None);
        assert_eq!(tracker.handle(released(b'C' as u32)), Some(vec![48]));
        assert_eq!(tracker.combination(), [48]);
    }

    #[test]
    fn the_release_setting_is_read_at_every_key_event() {
        let mut tracker = KeyTracker::new(false);
        assert_eq!(tracker.handle(pressed(b'A' as u32)), Some(vec![30]));
        tracker.set_process_keys_on_release(true);
        assert_eq!(tracker.handle(pressed(b'B' as u32)), None);
        assert_eq!(tracker.handle(released(b'A' as u32)), Some(vec![30, 48]));
        tracker.set_process_keys_on_release(false);
        assert_eq!(tracker.handle(released(b'B' as u32)), None);
    }

    #[test]
    fn injected_events_never_leave_the_hook() {
        // LLKHF_INJECTED + PTT_EXTRA_INFO is what our VirtualPtt SendInput puts on its strokes.
        assert_eq!(
            RawKey::from_hook(
                vk::VK_SPACE,
                LLKHF_INJECTED,
                crate::ptt::PTT_EXTRA_INFO,
                true
            ),
            None
        );
        assert_eq!(
            RawKey::from_hook(
                vk::VK_HOME,
                LLKHF_INJECTED | LLKHF_EXTENDED,
                crate::ptt::PTT_EXTRA_INFO,
                false
            ),
            None
        );

        // External injected events (drivers, remappers, RDP) without PTT_EXTRA_INFO are kept.
        assert_eq!(
            RawKey::from_hook(vk::VK_SPACE, LLKHF_INJECTED, 0, true),
            Some(pressed(vk::VK_SPACE))
        );

        // A key of the user goes on, with its flags read: the extended one here, and the rest
        // (LLKHF_ALTDOWN is 0x20) left alone.
        assert_eq!(
            RawKey::from_hook(vk::VK_SPACE, 0, 0, true),
            Some(pressed(vk::VK_SPACE))
        );
        assert_eq!(
            RawKey::from_hook(vk::VK_HOME, LLKHF_EXTENDED, 0, true),
            Some(key(vk::VK_HOME, true, true))
        );
        assert_eq!(
            RawKey::from_hook(vk::VK_MENU, 0x20, 0, true),
            Some(pressed(vk::VK_MENU))
        );
    }

    #[test]
    fn the_hook_speaks_the_keycodes_of_the_fork() {
        // What the hook sees of a key, and the keycode it reports for it.
        let cases = [
            (pressed(b'A' as u32), Some(30)),
            (pressed(vk::VK_CONTROL), Some(29)),
            (key(vk::VK_CONTROL, true, true), Some(3613)), // Right Control
            (pressed(vk::VK_RETURN), Some(28)),
            (key(vk::VK_RETURN, true, true), Some(3612)), // Numpad Enter
            (key(vk::VK_HOME, true, true), Some(3655)),   // what libuiohook 1.1 reports for Home
            (key(vk::VK_HOME, false, true), Some(60999)), // numpad 7 with Num Lock off
            (key(vk::VK_MEDIA_PLAY_PAUSE, true, true), Some(57378)),
        ];
        for (seen, keycode) in cases {
            assert_eq!(seen.keycode(), keycode, "VK {:#04X}", seen.vk);
        }
    }

    #[test]
    fn a_key_the_fork_has_no_code_for_is_not_a_press() {
        let mut tracker = KeyTracker::new(false);
        assert_eq!(tracker.handle(pressed(0xFF)), None);
        assert!(tracker.combination().is_empty());
    }

    #[test]
    fn stuck_keys_whose_release_was_missed_are_pruned_on_next_press() {
        fn only_f12_is_down(code: u32) -> bool {
            code == 88
        }
        let mut tracker = KeyTracker::with_reconciler(false, only_f12_is_down);
        // F2 goes down, its release is missed, and later F12 is pressed while F2 is up.
        assert_eq!(tracker.handle(pressed(vk::VK_F2)), Some(vec![60]));
        assert_eq!(tracker.handle(pressed(vk::VK_F12)), Some(vec![88]));
        assert_eq!(tracker.combination(), [88]);
    }

    #[test]
    fn key_up_prunes_the_keys_whose_release_was_missed_and_lets_the_press_go() {
        // The reconciler says whether F1 is down.
        static F1_DOWN: AtomicBool = AtomicBool::new(false);
        fn f1_is_down(code: u32) -> bool {
            code == 59 && F1_DOWN.load(Ordering::SeqCst)
        }
        let mut tracker = KeyTracker::with_reconciler(false, f1_is_down);

        // F1 and Ctrl go down under the recorder, and the session ends with F1 still held.
        F1_DOWN.store(true, Ordering::SeqCst);
        tracker.handle_with_recording(pressed(vk::VK_F1), true, false);
        tracker.handle_with_recording(pressed(vk::VK_CONTROL), true, false);
        assert!(tracker.press_owned_by_recording);

        // F1 comes up unseen, and Ctrl is released: the ghost F1 is pruned, and the press
        // stops being the recorder's — Space pressed next is a hotkey of its own.
        F1_DOWN.store(false, Ordering::SeqCst);
        let handled = tracker.handle_with_recording(released(vk::VK_CONTROL), false, false);
        assert_eq!(handled.pressed, None);
        assert!(tracker.combination().is_empty());
        assert!(!tracker.press_owned_by_recording);

        let handled = tracker.handle_with_recording(pressed(vk::VK_SPACE), false, false);
        assert_eq!(handled.pressed, Some(vec![57]));
        assert!(!handled.owned_by_recording);
    }

    #[test]
    fn a_function_key_pressed_into_a_text_field_takes_the_press_back_from_the_field() {
        // Shift goes down in a text field, and F9 with it: the press is the hotkeys' from
        // the function key on, in either release setting, and whatever key comes up first.
        for process_keys_on_release in [false, true] {
            let how = format!("processKeysOnRelease = {process_keys_on_release}");
            let mut tracker = KeyTracker::new(process_keys_on_release);

            let handled =
                tracker.handle_with_recording(key(vk::VK_SHIFT, false, true), false, true);
            assert!(
                handled.owned_by_recording,
                "Shift goes down in the field: {how}"
            );

            let handled = tracker.handle_with_recording(pressed(vk::VK_F9), false, true);
            assert!(
                !handled.owned_by_recording,
                "F9 takes the press back from the field: {how}"
            );
            assert_eq!(handled.held, vec![42, 67]);

            for first_up in [vk::VK_F9, vk::VK_SHIFT] {
                let mut tracker = KeyTracker::new(process_keys_on_release);
                tracker.handle_with_recording(key(vk::VK_SHIFT, false, true), false, true);
                tracker.handle_with_recording(pressed(vk::VK_F9), false, true);
                let (first, second) = if first_up == vk::VK_F9 {
                    (vk::VK_F9, vk::VK_SHIFT)
                } else {
                    (vk::VK_SHIFT, vk::VK_F9)
                };
                let handled = tracker.handle_with_recording(key(first, false, false), false, true);
                assert_eq!(
                    handled.pressed,
                    process_keys_on_release.then_some(vec![42, 67]),
                    "the first release completes Shift+F9: {how}"
                );
                assert!(!handled.owned_by_recording, "{how}");
                let handled = tracker.handle_with_recording(key(second, false, false), false, true);
                assert_eq!(
                    handled.pressed, None,
                    "the second release completes nothing"
                );
            }
        }
    }

    #[test]
    fn the_tracker_says_what_a_recording_session_hears_of_a_key() {
        let mut tracker = KeyTracker::new(true);

        // A key that goes down changes the keys that are down, and what is down after it is
        // what the session reports; a press under a recording or a text field is its own.
        let handled = tracker.handle_with_recording(pressed(vk::VK_CONTROL), true, false);
        assert!(handled.changed);
        assert_eq!(handled.held, vec![29]);
        assert!(handled.owned_by_recording);
        assert_eq!(handled.pressed, None, "the hotkeys wait for the release");

        let handled = tracker.handle_with_recording(pressed(vk::VK_SPACE), true, false);
        assert!(handled.changed);
        assert_eq!(handled.held, vec![29, 57]);

        // The auto-repeat of a held key changes nothing: the session is not told again.
        let handled = tracker.handle_with_recording(pressed(vk::VK_SPACE), true, false);
        assert!(!handled.changed);
        assert_eq!(handled.held, vec![29, 57]);

        // A tracked key that comes up changes the keys that are down all the same, and what
        // is left is what the session reports of it. The hotkeys are checked against what
        // was held right before, the key still in it, as ever.
        let handled = tracker.handle_with_recording(released(vk::VK_SPACE), true, false);
        assert!(handled.changed);
        assert_eq!(handled.held, vec![29]);
        assert_eq!(handled.pressed, Some(vec![29, 57]));

        // The release of a key that was never down changes nothing, and neither does a key
        // the fork has no code for.
        let handled = tracker.handle_with_recording(released(b'B' as u32), true, false);
        assert!(!handled.changed);
        assert_eq!(handled.held, vec![29]);
        let handled = tracker.handle_with_recording(pressed(0xFF), true, false);
        assert!(!handled.changed);
        assert_eq!(handled.held, vec![29]);
        assert!(!handled.owned_by_recording);
    }

    #[test]
    fn on_release_the_combination_completed_leaves_out_the_keys_whose_release_was_missed() {
        // `processKeysOnRelease`: Ctrl comes up while the F1 whose release was missed is
        // already up, and what was really held is what the release completes.
        static F1_DOWN: AtomicBool = AtomicBool::new(false);
        fn f1_is_down(code: u32) -> bool {
            code == 59 && F1_DOWN.load(Ordering::SeqCst)
        }
        let mut tracker = KeyTracker::with_reconciler(true, f1_is_down);

        F1_DOWN.store(true, Ordering::SeqCst);
        tracker.handle(pressed(vk::VK_F1));
        tracker.handle(pressed(vk::VK_CONTROL));
        F1_DOWN.store(false, Ordering::SeqCst);

        assert_eq!(tracker.handle(released(vk::VK_CONTROL)), Some(vec![29]));
        assert!(tracker.combination().is_empty());
    }

    #[test]
    fn a_numpad_key_that_comes_up_under_its_other_self_comes_up() {
        // Numpad 1 is held while Num Lock is switched off, and comes up as End. The
        // reconciler says whether Numpad 1 is down: Windows may still say it is, the break
        // having come under another code.
        static NUMPAD1_DOWN: AtomicBool = AtomicBool::new(false);
        fn numpad1_is_down(code: u32) -> bool {
            code == 79 && NUMPAD1_DOWN.load(Ordering::SeqCst)
        }
        for process_keys_on_release in [false, true] {
            let mut tracker = KeyTracker::with_reconciler(process_keys_on_release, numpad1_is_down);

            // Numpad 1 goes down with Num Lock on, and Num Lock is tapped under it.
            NUMPAD1_DOWN.store(true, Ordering::SeqCst);
            let handled = tracker.handle_with_recording(pressed(vk::VK_NUMPAD1), true, false);
            assert!(handled.changed);
            assert_eq!(handled.held, vec![79]);
            tracker.handle_with_recording(pressed(vk::VK_NUMLOCK), true, false);
            let held = tracker
                .handle_with_recording(released(vk::VK_NUMLOCK), true, false)
                .held;
            assert_eq!(held, vec![79]);

            for still_down_in_windows in [false, true] {
                NUMPAD1_DOWN.store(still_down_in_windows, Ordering::SeqCst);
                tracker.handle_with_recording(pressed(vk::VK_NUMPAD1), true, false);
                let handled =
                    tracker.handle_with_recording(key(vk::VK_END, false, false), true, false);
                assert!(
                    handled.changed,
                    "processKeysOnRelease = {process_keys_on_release}, still down = {still_down_in_windows}"
                );
                assert!(handled.held.is_empty());
                assert!(tracker.combination().is_empty());
                // The release is the press that was the recording's, and it completes the key
                // that went down.
                assert!(
                    handled.owned_by_recording,
                    "processKeysOnRelease = {process_keys_on_release}, still down = {still_down_in_windows}"
                );
                assert_eq!(
                    handled.pressed,
                    process_keys_on_release.then_some(vec![79u32]),
                    "processKeysOnRelease = {process_keys_on_release}"
                );

                // The press that follows is a key of its own.
                let next = tracker.handle_with_recording(pressed(vk::VK_SPACE), false, false);
                assert!(!next.owned_by_recording);
                tracker.handle_with_recording(released(vk::VK_SPACE), false, false);
            }
        }
    }

    #[test]
    fn a_numpad_key_that_went_down_as_a_navigation_key_comes_up_as_itself() {
        // With Num Lock off, the key goes down as End; Num Lock is switched on under it, and
        // the key comes up as Numpad 1.
        let mut tracker = KeyTracker::new(false);
        assert_eq!(
            tracker.handle(key(vk::VK_END, false, true)),
            Some(vec![61007])
        );
        assert_eq!(tracker.handle(released(vk::VK_NUMPAD1)), None);
        assert!(tracker.combination().is_empty());
    }

    #[test]
    fn only_the_numpad_twin_of_a_key_takes_it_up() {
        let mut tracker = KeyTracker::new(false);
        assert!(
            tracker
                .handle_with_recording(pressed(vk::VK_NUMPAD1), true, false)
                .changed
        );

        // The release of a key that was never down changes nothing: neither the dedicated End
        // key, which is a key of its own, nor a letter takes Numpad 1 up.
        assert!(
            !tracker
                .handle_with_recording(key(vk::VK_END, true, false), true, false)
                .changed
        );
        assert!(
            !tracker
                .handle_with_recording(released(b'A' as u32), true, false)
                .changed
        );
        assert_eq!(tracker.combination(), [79]);

        // Its own self does.
        assert!(
            tracker
                .handle_with_recording(released(vk::VK_NUMPAD1), true, false)
                .changed
        );
        assert!(tracker.combination().is_empty());
    }
}
