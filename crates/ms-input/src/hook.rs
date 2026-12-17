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
}

// =====================================================================================
// The combination
// =====================================================================================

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
    /// Whether a key went down while a recording session ran. On release, the press that was
    /// the recorder's is no hotkey when it comes up after the session ended.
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
        self.handle_with_recording(key, false).0
    }

    /// [`Self::handle`] with the recording: `recording_active` says whether a recording session
    /// runs as the key arrives, and the flag that comes back says whether the press belonged to
    /// the recorder, so that its release is no hotkey once the session has ended.
    pub(super) fn handle_with_recording(
        &mut self,
        key: RawKey,
        recording_active: bool,
    ) -> (Option<Vec<u32>>, bool) {
        let Some(keycode) = key.keycode() else {
            return (None, false);
        };
        if key.down {
            self.key_down(keycode, recording_active)
        } else {
            self.key_up(keycode)
        }
    }

    fn key_down(&mut self, keycode: u32, recording_active: bool) -> (Option<Vec<u32>>, bool) {
        // Drop any keys whose KEYUP was missed before checking auto-repeat or adding the new key.
        self.combination.retain(|&down| (self.is_key_down)(down));
        // With nothing held, the last press has ended, missed KEYUP or not: its being the
        // recorder's does not carry over to the key that goes down now.
        if self.combination.is_empty() {
            self.press_owned_by_recording = false;
        }
        if recording_active {
            self.press_owned_by_recording = true;
        }
        // Windows repeats the keydown of a key that is held down: only the first one is a press.
        if self.combination.contains(&keycode) {
            return (None, self.press_owned_by_recording);
        }
        self.combination.push(keycode);
        let pressed = (!self.process_keys_on_release).then(|| self.combination.clone());
        self.processed_keybind_on_release = false;
        (pressed, self.press_owned_by_recording)
    }

    fn key_up(&mut self, keycode: u32) -> (Option<Vec<u32>>, bool) {
        let owned_by_recording = self.press_owned_by_recording;
        // The combination still has the key in it here: on release, the hotkeys are checked
        // against what was held right before the key came up.
        let pressed = (self.process_keys_on_release && !self.processed_keybind_on_release)
            .then(|| self.combination.clone());
        if pressed.is_some() {
            self.processed_keybind_on_release = true;
        }
        if let Some(index) = self.combination.iter().position(|&down| down == keycode) {
            self.combination.remove(index);
        }
        if self.combination.is_empty() {
            self.press_owned_by_recording = false;
        }
        (pressed, owned_by_recording)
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
mod platform;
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
}
